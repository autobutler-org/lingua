//! arm64 instruction selection and encoding table, after Go's `optab`: each row is keyed by
//! opcode and operand classes. Operand order is Go's: `ADD Rm, Rn, Rd` is `Rd = Rn + Rm`, and
//! `CMP Rm, Rn` sets the flags from `Rn - Rm`.
//!
//! Register 31 is `RSP` in the rows that take the stack pointer (immediate `ADD`/`SUB`,
//! memory bases) and the zero register in the rows that do not, so those rows reject it.
//! `X18` is never named, because darwin reserves it. Selection uses `X9`–`X12` and nothing
//! else; `X16` is the import-call register. The table itself computes an out-of-range memory
//! address in `X17` (`IP1`), inside one row, as Go's assembler does with its temp register.

use super::{Encoded, Reloc, map_line};
use crate::build::lir::{BinOp, ChkOp, CmpOp, Inst, LirFn, SiteId, Term, VReg, site_symbol};
use crate::build::prog::{self, Addr, As, CALL, JMP, LABEL, LabelId, Loc, Prog, RET, Reg, TEXT};

pub const X0: Reg = 0;
pub const X1: Reg = 1;
pub const X2: Reg = 2;
pub const X3: Reg = 3;
pub const X4: Reg = 4;
pub const X5: Reg = 5;
pub const X8: Reg = 8;
pub const X9: Reg = 9;
pub const X10: Reg = 10;
pub const X11: Reg = 11;
pub const X12: Reg = 12;
pub const X16: Reg = 16;
pub const X17: Reg = 17;
pub const X19: Reg = 19;
pub const X29: Reg = 29;
pub const X30: Reg = 30;
/// The stack pointer, register 31 where an instruction takes it.
pub const RSP: Reg = 31;

const REG_NAMES: [&str; 32] = [
    "X0", "X1", "X2", "X3", "X4", "X5", "X6", "X7", "X8", "X9", "X10", "X11", "X12", "X13", "X14",
    "X15", "X16", "X17", "X18", "X19", "X20", "X21", "X22", "X23", "X24", "X25", "X26", "X27",
    "X28", "X29", "X30", "RSP",
];

macro_rules! opcodes {
    ($($name:ident),* $(,)?) => {
        opcodes!(@each 0x200u16; $($name,)*);
        const OP_NAMES: &[&str] = &[$(stringify!($name)),*];
    };
    (@each $n:expr; $name:ident, $($rest:ident,)*) => {
        pub const $name: As = As($n);
        opcodes!(@each $n + 1; $($rest,)*);
    };
    (@each $n:expr;) => {};
}

opcodes!(
    MOVD, MOVWU, MOVBU, ADD, SUB, ADDS, SUBS, AND, ORR, LSL, LSR, ASR, MUL, SMULH, SDIV, UDIV,
    MSUB, NEGS, CMP, CMN, CSETEQ, CSETNE, CSETLT, CSETLE, CSETGT, CSETGE, CSETLO, STP, LDP, ADRP,
    SVC, BEQ, BNE, BLT, BVS, BLO, BHS, CBZ, CBNZ,
);

const INT_MIN: i64 = i64::MIN;

fn op_name(op: As) -> &'static str {
    prog::generic_name(op)
        .or_else(|| {
            OP_NAMES
                .get(usize::from(op.0.wrapping_sub(MOVD.0)))
                .copied()
        })
        .unwrap_or("?")
}

fn reg_name(reg: Reg) -> &'static str {
    REG_NAMES.get(usize::from(reg)).copied().unwrap_or("?")
}

/// The Go-syntax dump of a `Prog` list with arm64 names.
#[must_use]
pub fn dump(progs: &[Prog]) -> String {
    prog::dump(progs, op_name, reg_name)
}

// A general register, where 31 would mean the zero register
fn gp(reg: Reg) -> bool {
    reg < RSP
}

fn r(reg: Reg) -> u32 {
    u32::from(reg & 31)
}

fn emit(bytes: &mut Vec<u8>, word: u32) {
    bytes.extend(word.to_le_bytes());
}

// The low `bits` bits of `value`, two's complement
fn field(value: i64, bits: u32) -> u32 {
    u32::try_from(value & ((1 << bits) - 1)).unwrap_or(0)
}

// The A64 condition code of each branch and CSET
fn condition(op: As) -> Option<u32> {
    Some(match op {
        BEQ | CSETEQ => 0x0,
        BNE | CSETNE => 0x1,
        BHS => 0x2,
        BLO | CSETLO => 0x3,
        BVS => 0x6,
        CSETGE => 0xa,
        BLT | CSETLT => 0xb,
        CSETGT => 0xc,
        CSETLE => 0xd,
        _ => return None,
    })
}

// MOVZ for the lowest nonzero halfword (or #0), then MOVK for each other nonzero one
fn mov_wide(bytes: &mut Vec<u8>, value: i64, d: Reg) {
    if value == 0 {
        emit(bytes, 0xd280_0000 | r(d));
        return;
    }
    let value = value.cast_unsigned();
    let mut first = true;
    for hw in 0..4u32 {
        let half = u32::try_from((value >> (16 * hw)) & 0xffff).unwrap_or(0);
        if half == 0 {
            continue;
        }
        let opcode = if first { 0xd280_0000 } else { 0xf280_0000 };
        emit(bytes, opcode | (hw << 21) | (half << 5) | r(d));
        first = false;
    }
}

// ADD/SUB (immediate) of up to 24 bits, where register 31 is RSP: one instruction for an
// imm12 or an imm12 shifted by 12, else the high part then the low part. A negative value
// flips ADD and SUB. `None` when the value does not fit.
fn add_imm(bytes: &mut Vec<u8>, sub: bool, value: i64, n: Reg, d: Reg) -> Option<()> {
    let sub = sub != (value < 0);
    let value = u32::try_from(value.unsigned_abs())
        .ok()
        .filter(|v| *v < 1 << 24)?;
    let opcode = if sub { 0xd100_0000 } else { 0x9100_0000 };
    let (hi, lo) = (value >> 12, value & 0xfff);
    if hi == 0 {
        emit(bytes, opcode | (lo << 10) | (r(n) << 5) | r(d));
    } else {
        emit(bytes, opcode | (1 << 22) | (hi << 10) | (r(n) << 5) | r(d));
        if lo != 0 {
            emit(bytes, opcode | (lo << 10) | (r(d) << 5) | r(d));
        }
    }
    Some(())
}

// LDR/STR of a word (`size` 8) or a byte (`size` 1) at `off(base)`: the scaled unsigned
// imm12 form when the offset is a non-negative multiple of the size in range, else the
// unscaled simm9 form (LDUR/STUR), else the address computed in X17
fn mem_op(bytes: &mut Vec<u8>, size: i32, load: bool, t: Reg, base: Reg, off: i32) -> Option<()> {
    let (scaled, unscaled) = match (size, load) {
        (8, true) => (0xf940_0000, 0xf840_0000),
        (8, false) => (0xf900_0000, 0xf800_0000),
        (_, true) => (0x3940_0000, 0x3840_0000),
        (_, false) => (0x3900_0000, 0x3800_0000),
    };
    if off >= 0 && off % size == 0 && off / size < 4096 {
        let imm = u32::try_from(off / size).ok()?;
        emit(bytes, scaled | (imm << 10) | (r(base) << 5) | r(t));
    } else if (-256..256).contains(&off) {
        emit(
            bytes,
            unscaled | (field(off.into(), 9) << 12) | (r(base) << 5) | r(t),
        );
    } else {
        add_imm(bytes, false, off.into(), base, X17)?;
        emit(bytes, scaled | (r(X17) << 5) | r(t));
    }
    Some(())
}

// STP/LDP of two words: signed offset, pre-index, or post-index, imm7 scaled by 8
fn pair(bytes: &mut Vec<u8>, load: bool, mode: u32, t1: Reg, t2: Reg, base: Reg, off: i32) {
    let opcode = 0xa800_0000 | (mode << 23) | (u32::from(load) << 22);
    emit(
        bytes,
        opcode | (field((off / 8).into(), 7) << 15) | (r(t2) << 10) | (r(base) << 5) | r(t1),
    );
}

fn pair_mode(addr: &Addr) -> Option<(u32, Reg, i32)> {
    let (mode, base, off) = match addr {
        Addr::MemPost { base, off } => (1, *base, *off),
        Addr::Mem { base, off } => (2, *base, *off),
        Addr::MemPre { base, off } => (3, *base, *off),
        _ => return None,
    };
    (off % 8 == 0 && (-512..=504).contains(&off)).then_some((mode, base, off))
}

fn reloc_at(bytes: &[u8]) -> usize {
    bytes.len()
}

// The three-register data-processing rows: Rd = Rn op Rm
fn three_reg(op: As) -> Option<u32> {
    Some(match op {
        ADD => 0x8b00_0000,
        SUB => 0xcb00_0000,
        ADDS => 0xab00_0000,
        SUBS => 0xeb00_0000,
        AND => 0x8a00_0000,
        ORR => 0xaa00_0000,
        LSL => 0x9ac0_2000,
        LSR => 0x9ac0_2400,
        ASR => 0x9ac0_2800,
        MUL => 0x9b00_7c00,
        SMULH => 0x9b40_7c00,
        SDIV => 0x9ac0_0c00,
        UDIV => 0x9ac0_0800,
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum Branch {
    Imm26,
    Imm19,
}

/// Encodes one function: a `TEXT` followed by its body. Branches to labels are patched once
/// every label's offset is known; a conditional branch reaches ±1 MiB.
///
/// # Errors
/// An internal error naming the `Prog` when the list does not start with `TEXT`, an operand
/// combination has no table row, a label is undefined, or a branch does not reach its label.
#[allow(clippy::too_many_lines)]
pub fn encode(progs: &[Prog]) -> Result<Encoded, String> {
    let [
        Prog {
            as_: TEXT,
            from: Addr::Sym { name, .. },
            ..
        },
        body @ ..,
    ] = progs
    else {
        return Err(format!(
            "internal error: function does not start with TEXT: `{}`",
            dump(&progs[..progs.len().min(1)]).trim()
        ));
    };
    let mut bytes = Vec::new();
    let mut relocs = Vec::new();
    let mut line_map = Vec::new();
    let mut labels: Vec<(LabelId, usize)> = Vec::new();
    let mut fixups: Vec<(usize, LabelId, Branch)> = Vec::new();
    for prog in body {
        map_line(&mut line_map, bytes.len(), prog.loc);
        let row: Option<()> = match (prog.as_, &prog.from, prog.reg, &prog.to) {
            (LABEL, Addr::Label(label), None, Addr::None) => {
                labels.push((*label, bytes.len()));
                Some(())
            }
            (JMP, Addr::None, None, Addr::Label(label)) => {
                fixups.push((bytes.len(), *label, Branch::Imm26));
                emit(&mut bytes, 0x1400_0000);
                Some(())
            }
            (op, Addr::None, None, Addr::Label(label)) if op.0 >= BEQ.0 && op.0 <= BHS.0 => {
                fixups.push((bytes.len(), *label, Branch::Imm19));
                emit(&mut bytes, 0x5400_0000 | condition(op).unwrap_or(0));
                Some(())
            }
            (CBZ | CBNZ, Addr::Reg(t), None, Addr::Label(label)) if gp(*t) => {
                fixups.push((bytes.len(), *label, Branch::Imm19));
                let opcode = if prog.as_ == CBZ {
                    0xb400_0000
                } else {
                    0xb500_0000
                };
                emit(&mut bytes, opcode | r(*t));
                Some(())
            }
            (JMP | CALL, Addr::None, None, Addr::Sym { name, off: 0 }) => {
                relocs.push(Reloc::Call26 {
                    at: reloc_at(&bytes),
                    sym: name.clone(),
                });
                let opcode = if prog.as_ == JMP {
                    0x1400_0000
                } else {
                    0x9400_0000
                };
                emit(&mut bytes, opcode);
                Some(())
            }
            (CALL, Addr::None, None, Addr::Reg(n)) if gp(*n) => {
                emit(&mut bytes, 0xd63f_0000 | (r(*n) << 5));
                Some(())
            }
            (RET, Addr::None, None, Addr::None) => {
                emit(&mut bytes, 0xd65f_03c0);
                Some(())
            }
            (SVC, Addr::Imm(imm), None, Addr::None) => u32::try_from(*imm)
                .ok()
                .filter(|imm| *imm <= 0xffff)
                .map(|imm| emit(&mut bytes, 0xd400_0001 | (imm << 5))),
            (MOVD, Addr::Imm(value), None, Addr::Reg(d)) if gp(*d) => {
                mov_wide(&mut bytes, *value, *d);
                Some(())
            }
            (MOVD, Addr::Reg(m), None, Addr::Reg(d)) if *m == RSP || *d == RSP => {
                add_imm(&mut bytes, false, 0, *m, *d)
            }
            (MOVD, Addr::Reg(m), None, Addr::Reg(d)) => {
                // ORR Xd, XZR, Xm
                emit(&mut bytes, 0xaa00_03e0 | (r(*m) << 16) | r(*d));
                Some(())
            }
            (MOVWU, Addr::Reg(m), None, Addr::Reg(d)) if gp(*m) && gp(*d) => {
                // ORR Wd, WZR, Wm: zero-extends the low word
                emit(&mut bytes, 0x2a00_03e0 | (r(*m) << 16) | r(*d));
                Some(())
            }
            (MOVD | MOVBU, Addr::Mem { base, off }, None, Addr::Reg(t)) if gp(*t) => {
                let size = if prog.as_ == MOVD { 8 } else { 1 };
                mem_op(&mut bytes, size, true, *t, *base, *off)
            }
            (MOVD | MOVBU, Addr::Reg(t), None, Addr::Mem { base, off }) if gp(*t) => {
                let size = if prog.as_ == MOVD { 8 } else { 1 };
                mem_op(&mut bytes, size, false, *t, *base, *off)
            }
            (MOVD, Addr::Sym { name, off }, None, Addr::Reg(t)) if gp(*t) => {
                // LDR Xt, [Xt, #:lo12:sym], after `ADRP sym, Xt`
                relocs.push(Reloc::LdrLo12 {
                    at: reloc_at(&bytes),
                    sym: name.clone(),
                    off: *off,
                });
                emit(&mut bytes, 0xf940_0000 | (r(*t) << 5) | r(*t));
                Some(())
            }
            (ADRP, Addr::Sym { name, off }, None, Addr::Reg(d)) if gp(*d) => {
                relocs.push(Reloc::AdrpPage21 {
                    at: reloc_at(&bytes),
                    sym: name.clone(),
                    off: *off,
                });
                emit(&mut bytes, 0x9000_0000 | r(*d));
                Some(())
            }
            (ADD, Addr::Sym { name, off }, Some(n), Addr::Reg(d)) => {
                relocs.push(Reloc::AddLo12 {
                    at: reloc_at(&bytes),
                    sym: name.clone(),
                    off: *off,
                });
                emit(&mut bytes, 0x9100_0000 | (r(n) << 5) | r(*d));
                Some(())
            }
            (ADD | SUB, Addr::Imm(value), Some(n), Addr::Reg(d)) => {
                add_imm(&mut bytes, prog.as_ == SUB, *value, n, *d)
            }
            (op, Addr::Reg(m), Some(n), Addr::Reg(d))
                if three_reg(op).is_some() && gp(*m) && gp(n) && gp(*d) =>
            {
                let opcode = three_reg(op).unwrap_or(0);
                emit(&mut bytes, opcode | (r(*m) << 16) | (r(n) << 5) | r(*d));
                Some(())
            }
            (MSUB, Addr::Reg(m), Some(n), Addr::Reg(d)) if gp(*m) && gp(n) && gp(*d) => {
                // Xd = Xd - Xn * Xm: MSUB with Ra = Rd
                emit(
                    &mut bytes,
                    0x9b00_8000 | (r(*m) << 16) | (r(*d) << 10) | (r(n) << 5) | r(*d),
                );
                Some(())
            }
            (NEGS, Addr::Reg(m), None, Addr::Reg(d)) if gp(*m) && gp(*d) => {
                // SUBS Xd, XZR, Xm
                emit(&mut bytes, 0xeb00_03e0 | (r(*m) << 16) | r(*d));
                Some(())
            }
            (CMP, Addr::Reg(m), None, Addr::Reg(n)) if gp(*m) && gp(*n) => {
                // SUBS XZR, Xn, Xm
                emit(&mut bytes, 0xeb00_001f | (r(*m) << 16) | (r(*n) << 5));
                Some(())
            }
            (CMP, Addr::Shifted { reg: m, op, amount }, None, Addr::Reg(n))
                if gp(*m) && gp(*n) && *amount < 64 =>
            {
                let shift = match op {
                    prog::Shift::Lsl => 0,
                    prog::Shift::Lsr => 1,
                    prog::Shift::Asr => 2,
                };
                emit(
                    &mut bytes,
                    0xeb00_001f
                        | (shift << 22)
                        | (r(*m) << 16)
                        | (u32::from(*amount) << 10)
                        | (r(*n) << 5),
                );
                Some(())
            }
            (CMP | CMN, Addr::Imm(value), None, Addr::Reg(n)) if (0..4096).contains(value) => {
                // SUBS / ADDS XZR, Xn, #imm12
                let opcode = if prog.as_ == CMP {
                    0xf100_001f
                } else {
                    0xb100_001f
                };
                emit(
                    &mut bytes,
                    opcode | (field(*value, 12) << 10) | (r(*n) << 5),
                );
                Some(())
            }
            (op, Addr::None, None, Addr::Reg(d))
                if op.0 >= CSETEQ.0 && op.0 <= CSETLO.0 && gp(*d) =>
            {
                // CSINC Xd, XZR, XZR, invert(cc)
                let cc = condition(op).unwrap_or(0) ^ 1;
                emit(&mut bytes, 0x9a9f_07e0 | (cc << 12) | r(*d));
                Some(())
            }
            (STP, Addr::Reg(t1), Some(t2), to) if gp(*t1) && gp(t2) => {
                pair_mode(to).map(|(mode, base, off)| {
                    pair(&mut bytes, false, mode, *t1, t2, base, off);
                })
            }
            (LDP, from, Some(t1), Addr::Reg(t2)) if gp(t1) && gp(*t2) => {
                pair_mode(from).map(|(mode, base, off)| {
                    pair(&mut bytes, true, mode, t1, *t2, base, off);
                })
            }
            _ => None,
        };
        if row.is_none() {
            return Err(format!(
                "internal error: arm64 has no encoding for `{}` in {name}",
                dump(std::slice::from_ref(prog)).trim()
            ));
        }
    }
    for (at, label, kind) in fixups {
        let target = labels
            .iter()
            .find(|(id, _)| *id == label)
            .map(|(_, offset)| *offset)
            .ok_or_else(|| format!("internal error: undefined label L{label} in {name}"))?;
        let words = (i64::try_from(target).unwrap_or(0) - i64::try_from(at).unwrap_or(0)) / 4;
        let word = u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        let patched = match kind {
            Branch::Imm26 if (-(1 << 25)..1 << 25).contains(&words) => word | field(words, 26),
            Branch::Imm19 if (-(1 << 18)..1 << 18).contains(&words) => {
                word | (field(words, 19) << 5)
            }
            Branch::Imm26 => return Err(format!("internal error: {name} is too large")),
            Branch::Imm19 => {
                return Err(format!(
                    "internal error: {name} is too large: a conditional branch spans more than 1 MiB"
                ));
            }
        };
        bytes[at..at + 4].copy_from_slice(&patched.to_le_bytes());
    }
    Ok(Encoded {
        name: name.clone(),
        bytes,
        relocs,
        line_map,
    })
}

fn mov(from: Addr, to: Addr) -> Prog {
    Prog::new(MOVD, from, to)
}

fn reg(r: Reg) -> Addr {
    Addr::Reg(r)
}

fn mem_at(base: Reg, off: i64) -> Addr {
    Addr::Mem {
        base,
        off: i32::try_from(off).unwrap_or(i32::MIN),
    }
}

// The offset of word `i`
fn word(i: usize) -> i64 {
    i64::try_from(8 * i).unwrap_or(i64::MAX)
}

fn op(as_: As, from: Addr, to: Addr) -> Prog {
    Prog::new(as_, from, to)
}

// A three-operand Prog: `to = n op from`
fn op3(as_: As, from: Addr, n: Reg, to: Reg) -> Prog {
    Prog {
        as_,
        from,
        reg: Some(n),
        to: Addr::Reg(to),
        loc: None,
    }
}

fn jump(as_: As, label: LabelId) -> Prog {
    Prog::new(as_, Addr::None, Addr::Label(label))
}

/// `ADRP sym, r; ADD sym, r, r`: the address of `sym` in `r`.
#[must_use]
pub fn address(sym: &str, r: Reg) -> [Prog; 2] {
    [
        op(ADRP, Addr::sym(sym), reg(r)),
        op3(ADD, Addr::sym(sym), r, r),
    ]
}

/// `ADRP sym, r; MOVD sym, r`: the word at `sym` in `r`.
#[must_use]
pub fn load_word(sym: &str, r: Reg) -> [Prog; 2] {
    [
        op(ADRP, Addr::sym(sym), reg(r)),
        op(MOVD, Addr::sym(sym), reg(r)),
    ]
}

// The frame teardown: `RSP` back to `X29`, then the caller's `X29` and the link register
fn epilogue() -> [Prog; 2] {
    [
        mov(reg(X29), reg(RSP)),
        Prog {
            as_: LDP,
            from: Addr::MemPost { base: RSP, off: 16 },
            reg: Some(X29),
            to: reg(X30),
            loc: None,
        },
    ]
}

// Selection state for one function
struct Selector {
    params: u32,
    out: Vec<Prog>,
    next_label: LabelId,
    /// The position of the LIR being selected.
    loc: Option<Loc>,
    /// Out-of-line stubs: label, the report symbol to raise, and the position of the check.
    stubs: Vec<(LabelId, String, Option<Loc>)>,
}

impl Selector {
    fn slot(&self, v: VReg) -> Addr {
        if v < self.params {
            mem_at(X29, 16 + 8 * i64::from(v))
        } else {
            mem_at(X29, -8 * (i64::from(v - self.params) + 1))
        }
    }

    fn load(&mut self, v: VReg, r: Reg) {
        let slot = self.slot(v);
        self.out.push(mov(slot, reg(r)));
    }

    fn store(&mut self, r: Reg, v: VReg) {
        let slot = self.slot(v);
        self.out.push(mov(reg(r), slot));
    }

    fn label(&mut self) -> LabelId {
        self.next_label += 1;
        self.next_label - 1
    }

    // A label whose stub raises `symbol`
    fn stub(&mut self, symbol: String) -> LabelId {
        let label = self.label();
        self.stubs.push((label, symbol, self.loc));
        label
    }

    fn raise(&mut self, symbol: &str) {
        self.out.extend(address(symbol, X9));
        self.out.push(op(JMP, Addr::None, Addr::sym("rt.fault")));
    }

    fn checked(&mut self, chk: ChkOp, v: VReg, a: VReg, b: VReg, site: SiteId) {
        self.load(a, X9);
        self.load(b, X10);
        match (chk, chk.division()) {
            (ChkOp::Add | ChkOp::Sub, _) => {
                let as_ = if chk == ChkOp::Add { ADDS } else { SUBS };
                let overflow = self.stub(site_symbol(site, 0));
                self.out
                    .extend([op3(as_, reg(X10), X9, X11), jump(BVS, overflow)]);
                self.store(X11, v);
            }
            (_, None) => {
                // The product fits when its high word is the sign of its low word
                let overflow = self.stub(site_symbol(site, 0));
                self.out.extend([
                    op3(MUL, reg(X10), X9, X11),
                    op3(SMULH, reg(X10), X9, X12),
                    op(
                        CMP,
                        Addr::Shifted {
                            reg: X11,
                            op: prog::Shift::Asr,
                            amount: 63,
                        },
                        reg(X12),
                    ),
                    jump(BNE, overflow),
                ]);
                self.store(X11, v);
            }
            (_, Some(division)) => {
                // SDIV returns a value for both cases instead of trapping, so test first
                if division.zero {
                    let zero = self.stub(site_symbol(site, 0));
                    self.out.push(op(CBZ, reg(X10), Addr::Label(zero)));
                }
                if division.overflow {
                    let overflow = self.stub(site_symbol(site, 1));
                    let ok = self.label();
                    self.out.extend([
                        op(CMN, Addr::Imm(1), reg(X10)),
                        jump(BNE, ok),
                        mov(Addr::Imm(INT_MIN), reg(X12)),
                        op(CMP, reg(X12), reg(X9)),
                        jump(BEQ, overflow),
                        op(LABEL, Addr::Label(ok), Addr::None),
                    ]);
                }
                self.out.push(op3(SDIV, reg(X10), X9, X11));
                if division.rem {
                    self.out.push(op3(MSUB, reg(X10), X11, X9));
                    self.store(X9, v);
                } else {
                    self.store(X11, v);
                }
            }
        }
    }

    fn inst(&mut self, inst: &Inst) {
        match inst {
            Inst::Const(v, n) => {
                self.out.push(mov(Addr::Imm(*n), reg(X9)));
                self.store(X9, *v);
            }
            Inst::Addr(v, sym) => {
                self.out.extend(address(sym, X9));
                self.store(X9, *v);
            }
            Inst::Move(v, a) => {
                self.load(*a, X9);
                self.store(X9, *v);
            }
            Inst::Load(v, a, off) | Inst::Load8(v, a, off) => {
                self.load(*a, X9);
                let as_ = if matches!(inst, Inst::Load(..)) {
                    MOVD
                } else {
                    MOVBU
                };
                self.out.push(op(as_, mem_at(X9, (*off).into()), reg(X9)));
                self.store(X9, *v);
            }
            Inst::Store(a, off, b) | Inst::Store8(a, off, b) => {
                self.load(*a, X9);
                self.load(*b, X10);
                let as_ = if matches!(inst, Inst::Store(..)) {
                    MOVD
                } else {
                    MOVBU
                };
                self.out.push(op(as_, reg(X10), mem_at(X9, (*off).into())));
            }
            Inst::Bin(bin, v, a, b) => {
                self.load(*a, X9);
                self.load(*b, X10);
                let as_ = match bin {
                    BinOp::Add => ADD,
                    BinOp::Sub => SUB,
                    BinOp::Mul => MUL,
                    BinOp::And => AND,
                    BinOp::Or => ORR,
                    BinOp::Shl => LSL,
                    BinOp::Shr => LSR,
                    BinOp::UDiv | BinOp::URem => UDIV,
                    BinOp::SDiv | BinOp::SRem => SDIV,
                    BinOp::SMulH => SMULH,
                    BinOp::Sar => ASR,
                };
                self.out.push(op3(as_, reg(X10), X9, X11));
                if matches!(bin, BinOp::URem | BinOp::SRem) {
                    self.out.push(op3(MSUB, reg(X10), X11, X9));
                    self.store(X9, *v);
                } else {
                    self.store(X11, *v);
                }
            }
            Inst::Chk(chk, v, a, b, site) => self.checked(*chk, *v, *a, *b, *site),
            Inst::Neg(v, a, site) => {
                self.load(*a, X9);
                let overflow = self.stub(site_symbol(*site, 0));
                self.out
                    .extend([op(NEGS, reg(X9), reg(X11)), jump(BVS, overflow)]);
                self.store(X11, *v);
            }
            Inst::Cmp(cmp, v, a, b) => {
                self.load(*a, X9);
                self.load(*b, X10);
                let set = match cmp {
                    CmpOp::Eq => CSETEQ,
                    CmpOp::Ne => CSETNE,
                    CmpOp::Lt => CSETLT,
                    CmpOp::Le => CSETLE,
                    CmpOp::Gt => CSETGT,
                    CmpOp::Ge => CSETGE,
                    CmpOp::ULt => CSETLO,
                };
                self.out
                    .extend([op(CMP, reg(X10), reg(X9)), op(set, Addr::None, reg(X11))]);
                self.store(X11, *v);
            }
            Inst::Call(result, callee, args) => {
                for (i, arg) in args.iter().enumerate() {
                    self.load(*arg, X9);
                    self.out.push(mov(reg(X9), mem_at(RSP, word(i))));
                }
                self.out.push(op(CALL, Addr::None, Addr::sym(callee)));
                if let Some(v) = result {
                    self.out.push(mov(mem_at(RSP, word(args.len())), reg(X9)));
                    self.store(X9, *v);
                }
            }
        }
    }

    fn term(&mut self, term: &Term) {
        match term {
            Term::Jump(to) => self.out.push(jump(JMP, *to)),
            Term::Branch(cond, then, otherwise) => {
                self.load(*cond, X9);
                self.out
                    .extend([op(CBNZ, reg(X9), Addr::Label(*then)), jump(JMP, *otherwise)]);
            }
            Term::Ret(value) => {
                if let Some(v) = value {
                    self.load(*v, X9);
                    let result = mem_at(X29, 16 + 8 * i64::from(self.params));
                    self.out.push(mov(reg(X9), result));
                }
                self.out.extend(epilogue());
                self.out.push(op(RET, Addr::None, Addr::None));
            }
            Term::Raise(site, index) => self.raise(&site_symbol(*site, *index)),
            Term::TailCall(callee, _) => {
                self.out.extend(epilogue());
                self.out.push(op(JMP, Addr::None, Addr::sym(callee)));
            }
        }
    }
}

/// Instruction selection, docs/build.md's v1 rule: every vreg lives in a stack slot, and each
/// `Inst` loads its operands into `X9`/`X10`, computes into `X11` (and `X12`), and stores.
///
/// Frame (Lingua ABI): `BL` leaves the return address in `X30`, and the prologue pushes `X29`
/// and `X30`, so the frame matches amd64's: parameter `i` at `16+8i(X29)`, the result slot
/// after the parameters, vreg `k >= params` at `-8(k-params+1)(X29)`, and the outgoing
/// argument area at `0(RSP)`. A function with a stack site first checks that its frame fits
/// above `rt.stack_limit`; checks and the stack check branch to out-of-line stubs.
#[must_use]
pub fn select(function: &LirFn) -> Vec<Prog> {
    let params = function.params;
    let max_args = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .filter_map(|inst| match inst {
            Inst::Call(_, _, args) => Some(args.len()),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    let locals = usize::try_from(function.vregs - params).unwrap_or(0);
    let frame =
        i64::try_from((8 * locals + 8 * (max_args + 1)).next_multiple_of(16)).unwrap_or(i64::MAX);
    let mut s = Selector {
        params,
        out: vec![Prog::new(TEXT, Addr::sym(&function.name), Addr::None)],
        next_label: LabelId::try_from(function.blocks.len()).unwrap_or(LabelId::MAX),
        loc: function.lines.start,
        stubs: Vec::new(),
    };
    if let Some(site) = function.stack_site {
        let fault = s.stub(site_symbol(site, 0));
        s.out.extend(load_word("rt.stack_limit", X9));
        s.out.extend([
            op3(SUB, Addr::Imm(frame + 16), RSP, X10),
            op(CMP, reg(X9), reg(X10)),
            jump(BLO, fault),
        ]);
    }
    s.out.extend([
        Prog {
            as_: STP,
            from: reg(X29),
            reg: Some(X30),
            to: Addr::MemPre {
                base: RSP,
                off: -16,
            },
            loc: None,
        },
        mov(reg(RSP), reg(X29)),
        op3(SUB, Addr::Imm(frame), RSP, RSP),
    ]);
    prog::locate(&mut s.out, s.loc);
    // A self tail call jumps back to the entry block, after the prologue
    let entry_label = function.blocks.iter().any(|block| match &block.term {
        Term::Jump(to) => *to == 0,
        Term::Branch(_, then, otherwise) => *then == 0 || *otherwise == 0,
        Term::Ret(_) | Term::Raise(..) | Term::TailCall(..) => false,
    });
    for (id, block) in function.blocks.iter().enumerate() {
        if id > 0 || entry_label {
            let label = LabelId::try_from(id).unwrap_or(LabelId::MAX);
            s.out.push(op(LABEL, Addr::Label(label), Addr::None));
        }
        for (index, inst) in block.insts.iter().enumerate() {
            let from = s.out.len();
            s.loc = function.lines.get(id, index);
            s.inst(inst);
            prog::locate(&mut s.out[from..], s.loc);
        }
        let from = s.out.len();
        s.loc = function.lines.get(id, block.insts.len());
        s.term(&block.term);
        prog::locate(&mut s.out[from..], s.loc);
    }
    for (label, symbol, loc) in std::mem::take(&mut s.stubs) {
        let from = s.out.len();
        s.out.push(op(LABEL, Addr::Label(label), Addr::None));
        s.raise(&symbol);
        prog::locate(&mut s.out[from..], loc);
    }
    s.out
}

#[cfg(test)]
#[path = "arm64_tests.rs"]
mod tests;

//! Instruction selection for release builds. It works a block at a time: address arithmetic
//! that one instruction uses folds into that instruction, a comparison folds into the branch on
//! it, `opt::regalloc` places what is left, and each piece becomes a few `Prog`s.
//!
//! `AX`, `CX`, `DX`, and `R11` are scratch, for spilled operands, `IDIVQ`, shift counts, and the
//! stack check. No scratch register holds a value from one piece to the next.

use super::{
    ADDQ, ANDQ, AX, As, BP, BX, CMPQ, CQO, CX, DI, DIVQ, DX, IDIVQ, IMULQ, INT_MIN, JAE, JCS, JEQ,
    JGE, JGT, JLE, JLT, JNE, JOS, LEAQ, MOVB, MOVBQZX, MOVL, MOVQ, NEGQ, ORQ, POPQ, PUSHQ, R8, R9,
    R10, R11, R12, R13, R14, R15, SARQ, SHLQ, SHRQ, SI, SP, SUBQ, TESTQ, XORL, jump, max_args,
    mem_at, op, raise, reenters, reg, setcc, word,
};
use crate::build::lir::{
    BinOp, Block, BlockId, ChkOp, CmpOp, Inst, LirFn, SiteId, Term, VReg, site_symbol,
};
use crate::build::opt::regalloc::{Home, Step, Steps, allocate};
use crate::build::prog::{Addr, CALL, JMP, LABEL, LabelId, Prog, RET, Reg, TEXT};

const ALLOCATABLE: [Reg; 10] = [BX, SI, DI, R8, R9, R10, R12, R13, R14, R15];

/// `base + index * scale + off`.
#[derive(Clone, Copy, Debug)]
struct Address {
    base: VReg,
    index: Option<(VReg, u8)>,
    off: i32,
}

impl Address {
    fn reads(self) -> impl Iterator<Item = VReg> {
        [Some(self.base), self.index.map(|(index, _)| index)]
            .into_iter()
            .flatten()
    }

    fn plus(self, off: i32) -> Option<Address> {
        let off = self.off.checked_add(off)?;
        Some(Address { off, ..self })
    }
}

// What is selected as one: an instruction, or several folded together
enum Piece<'a> {
    Inst(&'a Inst),
    /// An `Add`, or a `Sub` of a constant.
    Lea(VReg, Address),
    Load {
        byte: bool,
        to: VReg,
        at: Address,
    },
    Store {
        byte: bool,
        at: Address,
        value: VReg,
    },
}

enum End<'a> {
    Term(&'a Term),
    /// A `Cmp` that only the branch reads.
    Compare(CmpOp, VReg, VReg, BlockId, BlockId),
}

// A value known at every use, which needs no register: its one definition is a constant or an
// address
#[derive(Clone, Copy)]
enum Known<'a> {
    Const(i64),
    Sym(&'a str),
}

// Facts about each virtual register over the whole function
struct Facts<'a> {
    known: Vec<Option<Known<'a>>>,
    /// Entry defines the parameters.
    defined: Vec<u32>,
    read: Vec<u32>,
}

impl<'a> Facts<'a> {
    fn of(function: &'a LirFn) -> Facts<'a> {
        let count = function.vregs as usize;
        let mut facts = Facts {
            known: vec![None; count],
            defined: (0..function.vregs)
                .map(|v| u32::from(v < function.params))
                .collect(),
            read: vec![0; count],
        };
        for block in &function.blocks {
            for inst in &block.insts {
                let (def, reads) = inst.operands();
                for v in reads {
                    facts.read[v as usize] += 1;
                }
                if let Some(v) = def {
                    facts.defined[v as usize] += 1;
                    facts.known[v as usize] = match inst {
                        Inst::Const(_, n) => Some(Known::Const(*n)),
                        Inst::Addr(_, sym) => Some(Known::Sym(sym)),
                        _ => None,
                    };
                }
            }
            if let Some(v) = block.term.operand() {
                facts.read[v as usize] += 1;
            }
        }
        for (known, defined) in facts.known.iter_mut().zip(&facts.defined) {
            if *defined != 1 {
                *known = None;
            }
        }
        facts
    }

    fn known(&self, v: VReg) -> Option<Known<'a>> {
        self.known[v as usize]
    }

    fn constant(&self, v: VReg) -> Option<i64> {
        match self.known(v) {
            Some(Known::Const(n)) => Some(n),
            _ => None,
        }
    }

    fn imm32(&self, v: VReg) -> Option<i32> {
        self.constant(v).and_then(|n| i32::try_from(n).ok())
    }
}

// Splits a block into pieces
struct Folder<'f, 'a> {
    facts: &'f Facts<'a>,
    /// `None` once folded into a later piece.
    pieces: Vec<Option<Piece<'a>>>,
    /// The piece that last defined each register, and whether that was in this block.
    last_def: &'f mut [(BlockId, usize)],
    block: BlockId,
}

impl<'a> Folder<'_, 'a> {
    fn defined_at(&self, v: VReg) -> Option<usize> {
        let (block, at) = self.last_def[v as usize];
        (block == self.block).then_some(at)
    }

    // The piece that computes `v`, if a later piece may take it over: nothing else defines or
    // reads `v`, and what it reads still has the same value
    fn foldable<T>(
        &self,
        v: VReg,
        of: impl Fn(&Piece<'a>) -> Option<(T, Address)>,
    ) -> Option<(usize, T, Address)> {
        let (defined, read) = (self.facts.defined[v as usize], self.facts.read[v as usize]);
        let at = self.defined_at(v).filter(|_| (defined, read) == (1, 1))?;
        let (value, address) = of(self.pieces[at].as_ref()?)?;
        address
            .reads()
            .all(|v| self.defined_at(v).is_none_or(|def| def < at))
            .then_some((at, value, address))
    }

    fn lea(&self, v: VReg) -> Option<(usize, Address)> {
        self.foldable(v, |piece| match piece {
            Piece::Lea(_, address) => Some(((), *address)),
            _ => None,
        })
        .map(|(at, (), address)| (at, address))
    }

    // `v = i << k` for a scale of 2, 4, or 8
    fn scaled(&self, v: VReg) -> Option<(usize, VReg, u8)> {
        self.foldable(v, |piece| match piece {
            Piece::Inst(Inst::Bin(BinOp::Shl, _, i, k)) => {
                let shift = self.facts.constant(*k).filter(|k| (1..=3).contains(k))?;
                let i = Address {
                    base: *i,
                    index: None,
                    off: 0,
                };
                Some((1u8 << shift, i))
            }
            _ => None,
        })
        .map(|(at, scale, i)| (at, i.base, scale))
    }

    // `base + off`, with the piece that computes `base` folded in when it can be
    fn based(&mut self, base: VReg, off: i32) -> Address {
        if let Some((at, inner)) = self.lea(base)
            && let Some(whole) = inner.plus(off)
        {
            self.pieces[at] = None;
            return whole;
        }
        Address {
            base,
            index: None,
            off,
        }
    }

    fn sum(&mut self, a: VReg, b: VReg) -> Address {
        for (base, off) in [(a, b), (b, a)] {
            if let Some(off) = self.facts.imm32(off) {
                return self.based(base, off);
            }
        }
        for (base, index) in [(a, b), (b, a)] {
            if let Some((at, index, scale)) = self.scaled(index) {
                self.pieces[at] = None;
                return self.indexed(base, index, scale);
            }
        }
        self.indexed(a, b, 1)
    }

    fn indexed(&mut self, base: VReg, index: VReg, scale: u8) -> Address {
        let whole = |base, off| Address {
            base,
            index: Some((index, scale)),
            off,
        };
        match self.lea(base) {
            Some((at, inner)) if inner.index.is_none() => {
                self.pieces[at] = None;
                whole(inner.base, inner.off)
            }
            _ => whole(base, 0),
        }
    }

    fn inst(&mut self, inst: &'a Inst) {
        let (def, _) = inst.operands();
        if def.is_some_and(|v| self.facts.known(v).is_some()) {
            return;
        }
        let piece = match *inst {
            Inst::Bin(BinOp::Add, v, a, b) => Piece::Lea(v, self.sum(a, b)),
            Inst::Bin(BinOp::Sub, v, a, b)
                if let Some(off) = self.facts.imm32(b).and_then(i32::checked_neg) =>
            {
                Piece::Lea(v, self.based(a, off))
            }
            Inst::Load(to, a, off) | Inst::Load8(to, a, off) => Piece::Load {
                byte: matches!(inst, Inst::Load8(..)),
                to,
                at: self.based(a, off),
            },
            Inst::Store(a, off, value) | Inst::Store8(a, off, value) => Piece::Store {
                byte: matches!(inst, Inst::Store8(..)),
                at: self.based(a, off),
                value,
            },
            _ => Piece::Inst(inst),
        };
        if let Some(v) = def {
            self.last_def[v as usize] = (self.block, self.pieces.len());
        }
        self.pieces.push(Some(piece));
    }

    fn finish(mut self, term: &'a Term, params: u32) -> (Vec<Piece<'a>>, End<'a>) {
        let end = match (term, self.pieces.last()) {
            (
                Term::Branch(c, then, otherwise),
                Some(Some(Piece::Inst(Inst::Cmp(cmp, v, a, b)))),
            ) if v == c && *c >= params && self.facts.read[*c as usize] == 1 => {
                self.pieces.pop();
                End::Compare(*cmp, *a, *b, *then, *otherwise)
            }
            _ => End::Term(term),
        };
        (self.pieces.into_iter().flatten().collect(), end)
    }
}

fn fold<'a>(function: &'a LirFn, facts: &Facts<'a>) -> Vec<(Vec<Piece<'a>>, End<'a>)> {
    let mut last_def = vec![(BlockId::MAX, 0); function.vregs as usize];
    (0..)
        .zip(&function.blocks)
        .map(|(id, Block { insts, term })| {
            let mut folder = Folder {
                facts,
                pieces: Vec::with_capacity(insts.len()),
                last_def: &mut last_def,
                block: id,
            };
            for inst in insts {
                folder.inst(inst);
            }
            folder.finish(term, function.params)
        })
        .collect()
}

// What the allocator sees of a block
fn steps(pieces: &[Piece], end: &End, params: u32, facts: &Facts) -> Steps {
    let step = |def, reads: &mut dyn Iterator<Item = VReg>, call| Step {
        reads: reads.filter(|v| facts.known(*v).is_none()).collect(),
        def,
        call,
    };
    let (mut last, targets): (Vec<VReg>, _) = match *end {
        End::Compare(_, a, b, then, otherwise) => (vec![a, b], vec![then, otherwise]),
        End::Term(term) => {
            let targets = match *term {
                Term::Jump(to) => vec![to],
                Term::Branch(_, then, otherwise) => vec![then, otherwise],
                Term::Ret(_) | Term::Raise(..) | Term::TailCall(_) => vec![],
            };
            (term.operand().into_iter().collect(), targets)
        }
    };
    if matches!(end, End::Term(Term::TailCall(_))) {
        last.extend(changed_params(params, facts));
    }
    Steps {
        steps: pieces
            .iter()
            .map(|piece| match piece {
                Piece::Inst(inst) => {
                    let (def, reads) = inst.operands();
                    step(def, &mut reads.into_iter(), matches!(inst, Inst::Call(..)))
                }
                Piece::Lea(v, at) => step(Some(*v), &mut at.reads(), false),
                Piece::Load { to, at, .. } => step(Some(*to), &mut at.reads(), false),
                Piece::Store { at, value, .. } => {
                    step(None, &mut at.reads().chain([*value]), false)
                }
            })
            .chain([step(None, &mut last.into_iter(), false)])
            .collect(),
        targets,
    }
}

// The parameters a tail call must write back; the rest still hold what the caller passed
fn changed_params(params: u32, facts: &Facts) -> impl Iterator<Item = VReg> {
    (0..params).filter(|v| facts.defined[*v as usize] > 1)
}

#[derive(Clone, Copy)]
enum Loc<'a> {
    Known(Known<'a>),
    Home(Home),
}

struct Selector<'a> {
    params: u32,
    /// No frame at all: `SP` still points at the return address, and `BP` is the caller's.
    leaf: bool,
    locs: Vec<Loc<'a>>,
    /// The parameters a tail call must write back.
    changed: Vec<VReg>,
    out: Vec<Prog>,
    next_label: LabelId,
    stubs: Vec<(LabelId, String)>,
}

impl Selector<'_> {
    // Word `i` of the incoming area: the parameters, then the result
    fn incoming(&self, i: u32) -> Addr {
        let (base, first) = if self.leaf { (SP, 8) } else { (BP, 16) };
        mem_at(base, first + 8 * i64::from(i))
    }

    fn emit(&mut self, as_: As, from: Addr, to: Addr) {
        self.out.push(op(as_, from, to));
    }

    // `Addr::None` for a known value
    fn home(&self, v: VReg) -> Addr {
        match self.locs[v as usize] {
            Loc::Home(Home::Reg(r)) => reg(r),
            Loc::Home(Home::Slot(slot)) => mem_at(BP, -8 * (i64::from(slot) + 1)),
            Loc::Home(Home::Param) => self.incoming(v),
            Loc::Known(_) => Addr::None,
        }
    }

    fn copy(&mut self, v: VReg, to: Reg) {
        match self.locs[v as usize] {
            Loc::Known(Known::Sym(sym)) => self.emit(LEAQ, Addr::sym(sym), reg(to)),
            Loc::Known(Known::Const(n)) => self.constant(n, to),
            Loc::Home(_) => {
                let from = self.home(v);
                if from != reg(to) {
                    self.emit(MOVQ, from, reg(to));
                }
            }
        }
    }

    // `XORL` changes the flags, so no constant is loaded between a comparison and its use
    fn constant(&mut self, n: i64, to: Reg) {
        match n {
            0 => self.emit(XORL, reg(to), reg(to)),
            _ if u32::try_from(n).is_ok() => self.emit(MOVL, Addr::Imm(n), reg(to)),
            _ => self.emit(MOVQ, Addr::Imm(n), reg(to)),
        }
    }

    // The register that holds `v`, which is `scratch` when it has none of its own
    fn reg(&mut self, v: VReg, scratch: Reg) -> Reg {
        if let Loc::Home(Home::Reg(r)) = self.locs[v as usize] {
            return r;
        }
        self.copy(v, scratch);
        scratch
    }

    fn imm(&self, v: VReg) -> Option<Addr> {
        match self.locs[v as usize] {
            Loc::Known(Known::Const(n)) if i32::try_from(n).is_ok() => Some(Addr::Imm(n)),
            _ => None,
        }
    }

    // `v` as an immediate if it fits, else in a register
    fn operand(&mut self, v: VReg, scratch: Reg) -> Addr {
        self.imm(v).unwrap_or_else(|| reg(self.reg(v, scratch)))
    }

    // Where to compute `v`: its own register, or AX and then `store`
    fn target(&self, v: VReg) -> Reg {
        match self.locs[v as usize] {
            Loc::Home(Home::Reg(r)) => r,
            _ => AX,
        }
    }

    fn store(&mut self, from: Reg, v: VReg) {
        let to = self.home(v);
        if to != reg(from) {
            self.emit(MOVQ, reg(from), to);
        }
    }

    fn label(&mut self) -> LabelId {
        self.next_label += 1;
        self.next_label - 1
    }

    // A label whose stub raises report `index` of `site`
    fn stub(&mut self, site: SiteId, index: usize) -> LabelId {
        let label = self.label();
        self.stubs.push((label, site_symbol(site, index)));
        label
    }

    // The operand to read or take the address of `at`: relative to a symbol when it can be
    fn source(&mut self, at: Address) -> Addr {
        match (self.locs[at.base as usize], at.index) {
            (Loc::Known(Known::Sym(sym)), None) => Addr::Sym {
                name: sym.to_owned(),
                off: at.off,
            },
            _ => self.address(at),
        }
    }

    // The operand for `at`, with whatever has no register loaded into AX and CX
    fn address(&mut self, at: Address) -> Addr {
        let base = self.reg(at.base, AX);
        match at.index {
            None => Addr::Mem { base, off: at.off },
            Some((index, scale)) => Addr::MemIndex {
                base,
                index: self.reg(index, CX),
                scale,
                off: at.off,
            },
        }
    }

    fn lea(&mut self, v: VReg, at: Address) {
        let to = self.target(v);
        match self.source(at) {
            Addr::Mem { base, off } if base == to || off == 0 => {
                if base != to {
                    self.emit(MOVQ, reg(base), reg(to));
                }
                if off != 0 {
                    self.emit(ADDQ, Addr::Imm(off.into()), reg(to));
                }
            }
            Addr::MemIndex {
                base,
                index,
                scale: 1,
                off: 0,
            } if base == to || index == to => {
                let other = if base == to { index } else { base };
                self.emit(ADDQ, reg(other), reg(to));
            }
            from => self.emit(LEAQ, from, reg(to)),
        }
        self.store(to, v);
    }

    fn load(&mut self, byte: bool, v: VReg, at: Address) {
        // MOVBQZX has no symbol form
        let from = if byte {
            self.address(at)
        } else {
            self.source(at)
        };
        let to = self.target(v);
        self.emit(if byte { MOVBQZX } else { MOVQ }, from, reg(to));
        self.store(to, v);
    }

    // `v = a as_ b` for a two-operand opcode, then a branch to `overflow` if there is one
    fn arith(&mut self, as_: As, v: VReg, a: VReg, b: VReg, overflow: Option<SiteId>) {
        let to = self.target(v);
        let swap = as_ != SUBQ
            && (self.imm(a).is_some() || self.home(b) == reg(to))
            && self.imm(b).is_none();
        let (a, b) = if swap { (b, a) } else { (a, b) };
        let from = self.operand(b, CX);
        let to = if from == reg(to) && self.home(a) != reg(to) {
            AX
        } else {
            to
        };
        if as_ == IMULQ && matches!(from, Addr::Imm(_)) {
            let a = self.reg(a, AX);
            self.out.push(Prog {
                reg: Some(a),
                ..op(IMULQ, from, reg(to))
            });
        } else {
            self.copy(a, to);
            self.emit(as_, from, reg(to));
        }
        if let Some(site) = overflow {
            let stub = self.stub(site, 0);
            self.out.push(jump(JOS, stub));
        }
        self.store(to, v);
    }

    fn shift(&mut self, as_: As, v: VReg, a: VReg, count: VReg) {
        let from = if let Loc::Known(Known::Const(n)) = self.locs[count as usize] {
            // CL counts modulo 64 too
            Addr::Imm(n & 63)
        } else {
            self.copy(count, CX);
            reg(CX)
        };
        let to = self.target(v);
        self.copy(a, to);
        self.emit(as_, from, reg(to));
        self.store(to, v);
    }

    // `v` = the quotient or remainder of `AX / by`
    fn divide(&mut self, signed: bool, rem: bool, v: VReg, by: Reg) {
        if signed {
            self.emit(CQO, Addr::None, Addr::None);
            self.emit(IDIVQ, reg(by), Addr::None);
        } else {
            self.constant(0, DX);
            self.emit(DIVQ, reg(by), Addr::None);
        }
        self.store(if rem { DX } else { AX }, v);
    }

    fn checked(&mut self, chk: ChkOp, v: VReg, a: VReg, b: VReg, site: SiteId) {
        let Some(division) = chk.division() else {
            let as_ = match chk {
                ChkOp::Add => ADDQ,
                ChkOp::Sub => SUBQ,
                _ => IMULQ,
            };
            return self.arith(as_, v, a, b, Some(site));
        };
        self.copy(a, AX);
        let by = self.reg(b, CX);
        if division.zero {
            let zero = self.stub(site, 0);
            self.emit(TESTQ, reg(by), reg(by));
            self.out.push(jump(JEQ, zero));
        }
        if division.overflow {
            let overflow = self.stub(site, 1);
            let ok = self.label();
            self.emit(CMPQ, reg(by), Addr::Imm(-1));
            self.out.push(jump(JNE, ok));
            self.emit(MOVQ, Addr::Imm(INT_MIN), reg(DX));
            self.emit(CMPQ, reg(AX), reg(DX));
            self.out.push(jump(JEQ, overflow));
            self.emit(LABEL, Addr::Label(ok), Addr::None);
        }
        self.divide(true, division.rem, v, by);
    }

    // Sets the flags for `a cmp b`, and returns the comparison they are for
    fn compare(&mut self, cmp: CmpOp, a: VReg, b: VReg) -> CmpOp {
        let (cmp, a, b) = match swapped(cmp) {
            Some(cmp) if self.imm(a).is_some() && self.imm(b).is_none() => (cmp, b, a),
            _ => (cmp, a, b),
        };
        let left = self.reg(a, AX);
        match self.operand(b, CX) {
            // The same flags as from `left - 0`
            Addr::Imm(0) => self.emit(TESTQ, reg(left), reg(left)),
            right => self.emit(CMPQ, reg(left), right),
        }
        cmp
    }

    fn inst(&mut self, inst: &Inst) {
        match *inst {
            Inst::Const(v, n) => {
                let to = self.target(v);
                self.constant(n, to);
                self.store(to, v);
            }
            Inst::Addr(v, ref sym) => {
                let to = self.target(v);
                self.emit(LEAQ, Addr::sym(sym), reg(to));
                self.store(to, v);
            }
            Inst::Move(v, a) => match self.home(v) {
                Addr::Reg(to) => self.copy(a, to),
                to if to != self.home(a) => {
                    let from = self.operand(a, AX);
                    self.emit(MOVQ, from, to);
                }
                _ => {}
            },
            Inst::Bin(bin, v, a, b) => match bin {
                BinOp::Add => self.arith(ADDQ, v, a, b, None),
                BinOp::Sub => self.arith(SUBQ, v, a, b, None),
                BinOp::Mul => self.arith(IMULQ, v, a, b, None),
                BinOp::And => self.arith(ANDQ, v, a, b, None),
                BinOp::Or => self.arith(ORQ, v, a, b, None),
                BinOp::Shl => self.shift(SHLQ, v, a, b),
                BinOp::Shr => self.shift(SHRQ, v, a, b),
                BinOp::Sar => self.shift(SARQ, v, a, b),
                BinOp::UDiv | BinOp::URem | BinOp::SDiv | BinOp::SRem => {
                    self.copy(a, AX);
                    let by = self.reg(b, CX);
                    let signed = matches!(bin, BinOp::SDiv | BinOp::SRem);
                    let rem = matches!(bin, BinOp::URem | BinOp::SRem);
                    self.divide(signed, rem, v, by);
                }
                BinOp::SMulH => {
                    self.copy(a, AX);
                    let by = self.reg(b, CX);
                    self.emit(IMULQ, reg(by), Addr::None);
                    self.store(DX, v);
                }
            },
            Inst::Chk(chk, v, a, b, site) => self.checked(chk, v, a, b, site),
            Inst::Neg(v, a, site) => {
                let to = self.target(v);
                self.copy(a, to);
                self.emit(NEGQ, Addr::None, reg(to));
                let overflow = self.stub(site, 0);
                self.out.push(jump(JOS, overflow));
                self.store(to, v);
            }
            Inst::Cmp(cmp, v, a, b) => {
                let cmp = self.compare(cmp, a, b);
                let to = self.target(v);
                self.emit(setcc(cmp), Addr::None, reg(AX));
                self.emit(MOVBQZX, reg(AX), reg(to));
                self.store(to, v);
            }
            Inst::Call(result, ref callee, ref args) => {
                for (i, arg) in args.iter().enumerate() {
                    let from = self.operand(*arg, AX);
                    self.emit(MOVQ, from, mem_at(SP, word(i)));
                }
                self.emit(CALL, Addr::None, Addr::sym(callee));
                if let Some(v) = result {
                    let to = self.target(v);
                    self.emit(MOVQ, mem_at(SP, word(args.len())), reg(to));
                    self.store(to, v);
                }
            }
            // Always `Piece::Load` and `Piece::Store`
            Inst::Load(..) | Inst::Load8(..) | Inst::Store(..) | Inst::Store8(..) => {}
        }
    }

    fn piece(&mut self, piece: &Piece) {
        match *piece {
            Piece::Inst(inst) => self.inst(inst),
            Piece::Lea(v, at) => self.lea(v, at),
            Piece::Load { byte, to, at } => self.load(byte, to, at),
            Piece::Store { byte, at, value } => {
                let to = self.address(at);
                if byte {
                    let from = self.reg(value, DX);
                    self.emit(MOVB, reg(from), to);
                } else {
                    let from = self.operand(value, DX);
                    self.emit(MOVQ, from, to);
                }
            }
        }
    }

    // To `then` when `cmp` holds, else to `otherwise`, falling through to `next` if it can
    fn branch(&mut self, cmp: CmpOp, then: BlockId, otherwise: BlockId, next: BlockId) {
        if then == next {
            self.out.push(jump(jcc(cmp).1, otherwise));
        } else {
            self.out.push(jump(jcc(cmp).0, then));
            self.go(otherwise, next);
        }
    }

    fn go(&mut self, to: BlockId, next: BlockId) {
        if to != next {
            self.out.push(jump(JMP, to));
        }
    }

    fn leave(&mut self) {
        if !self.leaf {
            self.emit(MOVQ, reg(BP), reg(SP));
            self.emit(POPQ, Addr::None, reg(BP));
        }
    }

    fn end(&mut self, end: &End, next: BlockId) {
        match *end {
            End::Compare(cmp, a, b, then, otherwise) => {
                let cmp = self.compare(cmp, a, b);
                self.branch(cmp, then, otherwise, next);
            }
            End::Term(Term::Branch(c, then, otherwise)) => {
                let c = self.reg(*c, AX);
                self.emit(TESTQ, reg(c), reg(c));
                self.branch(CmpOp::Ne, *then, *otherwise, next);
            }
            End::Term(Term::Jump(to)) => self.go(*to, next),
            End::Term(Term::Ret(value)) => {
                if let Some(v) = value {
                    let from = self.operand(*v, AX);
                    let result = self.incoming(self.params);
                    self.emit(MOVQ, from, result);
                }
                self.leave();
                self.emit(RET, Addr::None, Addr::None);
            }
            End::Term(Term::Raise(site, index)) => {
                self.out.extend(raise(&site_symbol(*site, *index)));
            }
            End::Term(Term::TailCall(callee)) => {
                for v in self.changed.clone() {
                    if let Loc::Home(Home::Reg(r)) = self.locs[v as usize] {
                        let slot = self.incoming(v);
                        self.emit(MOVQ, reg(r), slot);
                    }
                }
                self.leave();
                self.emit(JMP, Addr::None, Addr::sym(callee));
            }
        }
    }
}

// The comparison with its operands exchanged. There is no `ULt` the other way around
fn swapped(cmp: CmpOp) -> Option<CmpOp> {
    Some(match cmp {
        CmpOp::Eq => CmpOp::Eq,
        CmpOp::Ne => CmpOp::Ne,
        CmpOp::Lt => CmpOp::Gt,
        CmpOp::Le => CmpOp::Ge,
        CmpOp::Gt => CmpOp::Lt,
        CmpOp::Ge => CmpOp::Le,
        CmpOp::ULt => return None,
    })
}

// The jumps taken when the comparison holds and when it does not
fn jcc(cmp: CmpOp) -> (As, As) {
    match cmp {
        CmpOp::Eq => (JEQ, JNE),
        CmpOp::Ne => (JNE, JEQ),
        CmpOp::Lt => (JLT, JGE),
        CmpOp::Le => (JLE, JGT),
        CmpOp::Gt => (JGT, JLE),
        CmpOp::Ge => (JGE, JLT),
        CmpOp::ULt => (JCS, JAE),
    }
}

/// Instruction selection for [`Profile::Release`](crate::build::Profile::Release), with the same
/// ABI and frame layout as [`select`](super::select), which debug builds keep.
///
/// Values live in registers, and only those that are spilled or live across a call have a frame
/// slot. A function with no call and no such slot has no frame and makes no stack check: it
/// touches nothing below its return address, which the 64 KiB reserve covers.
#[must_use]
pub fn select_release(function: &LirFn) -> Vec<Prog> {
    let params = function.params;
    let facts = Facts::of(function);
    let blocks = fold(function, &facts);
    let steps: Vec<Steps> = blocks
        .iter()
        .map(|(pieces, end)| steps(pieces, end, params, &facts))
        .collect();
    let allocation = allocate(&steps, params, function.vregs, &ALLOCATABLE);
    let outgoing = max_args(function).map_or(0, |args| word(args + 1));
    let frame = (8 * i64::from(allocation.slots) + outgoing + 15) & !15;
    let mut s = Selector {
        params,
        leaf: frame == 0,
        locs: facts
            .known
            .iter()
            .zip(allocation.homes)
            .map(|(known, home)| known.map_or(Loc::Home(home.unwrap_or(Home::Param)), Loc::Known))
            .collect(),
        changed: changed_params(params, &facts).collect(),
        out: vec![Prog::new(TEXT, Addr::sym(&function.name), Addr::None)],
        next_label: LabelId::try_from(blocks.len()).unwrap_or(LabelId::MAX),
        stubs: Vec::new(),
    };
    if !s.leaf {
        if let Some(site) = function.stack_site {
            let fault = s.stub(site, 0);
            s.emit(LEAQ, mem_at(SP, -(frame + 16)), reg(R11));
            s.emit(CMPQ, reg(R11), Addr::sym("rt.stack_limit"));
            s.out.push(jump(JCS, fault));
        }
        s.emit(PUSHQ, reg(BP), Addr::None);
        s.emit(MOVQ, reg(SP), reg(BP));
        s.emit(SUBQ, Addr::Imm(frame), reg(SP));
    }
    for v in allocation.entry {
        let from = s.incoming(v);
        let to = s.home(v);
        s.emit(MOVQ, from, to);
    }
    let entry_label = reenters(function);
    for (id, (pieces, end)) in (0..).zip(&blocks) {
        if id > 0 || entry_label {
            s.emit(LABEL, Addr::Label(id), Addr::None);
        }
        for piece in pieces {
            s.piece(piece);
        }
        s.end(end, id + 1);
    }
    for (label, symbol) in std::mem::take(&mut s.stubs) {
        s.emit(LABEL, Addr::Label(label), Addr::None);
        s.out.extend(raise(&symbol));
    }
    s.out
}

#[cfg(test)]
#[path = "amd64_release_tests.rs"]
mod tests;

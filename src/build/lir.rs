//! LIR, the target-independent lowered IR (docs/build.md, LIR): types, a builder shared by
//! TIR lowering (`build::lower`) and the runtime (`build::runtime`), and the `lingua lir` dump.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::ast::Span;

use super::prog::{Loc, SymName};

/// A virtual register; `v0 .. v(params-1)` are the parameters.
pub type VReg = u32;
/// An index into `LirFn.blocks`.
pub type BlockId = u32;
/// An index into `LirProgram.sites`.
pub type SiteId = u32;
/// An index into `LirProgram.shapes`.
pub type ShapeId = u32;

/// How functions pass arguments (docs/build.md, Lingua ABI). Lowering needs to know only which
/// functions a tail call can reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Abi {
    /// Every argument and the result in the caller's outgoing area.
    Stack,
    /// The first [`REGISTER_ARGS`] arguments and the result in registers.
    Register,
}

/// The arguments [`Abi::Register`] passes in registers.
pub const REGISTER_ARGS: u32 = 6;

/// A read-only data symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoData {
    pub name: SymName,
    pub bytes: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub struct LirProgram {
    /// The user functions, in module order and then source order.
    pub functions: Vec<LirFn>,
    /// `rt.entry`: builds `Process` if `main` takes one, calls `main`, and exits with
    /// its integer, or 0.
    pub entry: LirFn,
    pub rodata: Vec<RoData>,
    pub sites: Vec<Site>,
    /// The types of heap blocks, for `opt::rc`. `Release` only.
    pub shapes: Vec<Shape>,
    /// The module index and span of the first operation of `stdio`, `fs`, or a user resource. `None`
    /// for a program that has none, which links nothing of [`runtime::host`](super::runtime::host).
    pub host: Option<(u32, Span)>,
    /// The functions that the host stubs call through import slots, which host adapters export.
    pub imports: Vec<SymName>,
}

/// What a heap block of one type points to.
#[derive(Debug, PartialEq)]
pub struct Shape {
    /// `Text`, `List<Text>`, or `<module>.<Type>`: its drop function is `rt.drop.<name>`.
    pub name: String,
    pub children: Children,
}

#[derive(Debug, PartialEq)]
pub enum Children {
    /// The offset and shape of each pointer word. None for a block that holds no pointers.
    Fields(Vec<(i32, ShapeId)>),
    /// Every element of a list.
    Elems(ShapeId),
    /// The payload at `+8` of the variants with these tags.
    Payload(Vec<(u32, ShapeId)>),
}

/// A place where the binary can stop: a checked op, an `assert` or `fail`, a stack check, a
/// runtime `split`. Each report is pre-rendered; its rodata block is [`site_symbol`].
#[derive(Debug, PartialEq)]
pub struct Site {
    /// `path:line:column`, for the dump.
    pub at: String,
    /// One, or two for `Div`/`Rem` (`L076` then `L040`).
    pub reports: Vec<Report>,
    /// The inclusive range each operand's type gives it, for checked arithmetic on integers;
    /// empty elsewhere. `opt::range` reads it. Not in the dump.
    pub operands: Vec<(i64, i64)>,
}

#[derive(Debug, PartialEq)]
pub struct Report {
    pub kind: ReportKind,
    /// Exactly what is written to stderr, trailing newline included.
    pub text: String,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum ReportKind {
    Exception,
    Fault(&'static str),
    /// Unreachable in a checked program, such as falling off the last match arm.
    Internal,
}

/// The rodata symbol of report `index` of `site`: `site.N`, then `site.N.1`.
#[must_use]
pub fn site_symbol(site: SiteId, index: usize) -> SymName {
    if index == 0 {
        format!("site.{site}")
    } else {
        format!("site.{site}.{index}")
    }
}

#[derive(Debug, Clone, PartialEq, Hash)]
pub struct LirFn {
    pub name: SymName,
    pub params: u32,
    /// Total, parameters included.
    pub vregs: u32,
    /// `blocks[0]` is the entry.
    pub blocks: Vec<Block>,
    /// The `L077` site of the prologue's stack check; `None` for nosplit runtime functions.
    pub stack_site: Option<SiteId>,
    /// The registers that hold heap pointers, and the shape of what each points to. Lowering
    /// sets it under `Release`, and `opt::rc` uses it up. Not in the dump.
    pub heap: BTreeMap<VReg, ShapeId>,
    /// The inclusive range each parameter's type gives it on entry, where it has one. Only TIR
    /// lowering sets it; `opt::range` reads it. Not in the dump.
    pub param_ranges: Vec<Option<(i64, i64)>>,
    /// Only TIR lowering for [`Profile::Debug`](super::Profile::Debug) sets it, and `opt` does
    /// not keep it up to date. Not in the dump.
    pub lines: Lines,
}

impl LirFn {
    /// How many registers, from `v0`, have a fixed number: the parameters, and the arguments of
    /// every `TailCall`.
    #[must_use]
    pub fn fixed(&self) -> u32 {
        let passed = self.blocks.iter().map(|block| block.term.passed());
        passed.fold(self.params, u32::max)
    }
}

/// Where a function's code came from; empty when that is not tracked.
#[derive(Debug, Clone, Default, PartialEq, Hash)]
pub struct Lines {
    /// The function's header, for the prologue.
    pub start: Option<Loc>,
    /// For each block, one entry per instruction and then the terminator's.
    pub blocks: Vec<Vec<Loc>>,
}

impl Lines {
    /// The position of instruction `index` of `block`, or of its terminator, one past the last.
    #[must_use]
    pub fn get(&self, block: usize, index: usize) -> Option<Loc> {
        self.blocks.get(block)?.get(index).copied()
    }
}

#[derive(Debug, Clone, PartialEq, Hash)]
pub struct Block {
    pub insts: Vec<Inst>,
    pub term: Term,
}

#[derive(Debug, Clone, PartialEq, Hash)]
pub enum Inst {
    Const(VReg, i64),
    /// The address of a function, rodata, or bss symbol.
    Addr(VReg, SymName),
    Move(VReg, VReg),
    /// 8-byte load from `a + off`.
    Load(VReg, VReg, i32),
    /// 8-byte store of `b` to `a + off`.
    Store(VReg, i32, VReg),
    /// Zero-extended byte load; runtime only.
    Load8(VReg, VReg, i32),
    /// Low-byte store; runtime only.
    Store8(VReg, i32, VReg),
    /// Unchecked. TIR lowering uses it for addresses and loop counters, and `opt::range` where
    /// no check can fail.
    Bin(BinOp, VReg, VReg, VReg),
    /// Checked Lingua arithmetic.
    Chk(ChkOp, VReg, VReg, VReg, SiteId),
    /// Checked unary minus.
    Neg(VReg, VReg, SiteId),
    /// `v = 1` or `0`.
    Cmp(CmpOp, VReg, VReg, VReg),
    Call(Option<VReg>, SymName, Vec<VReg>),
}

impl Inst {
    /// The register it defines, then the ones it reads.
    #[must_use]
    pub fn operands(&self) -> (Option<VReg>, Vec<VReg>) {
        match self {
            Inst::Const(d, _) | Inst::Addr(d, _) => (Some(*d), vec![]),
            Inst::Move(d, a) | Inst::Load(d, a, _) | Inst::Load8(d, a, _) | Inst::Neg(d, a, _) => {
                (Some(*d), vec![*a])
            }
            Inst::Store(a, _, b) | Inst::Store8(a, _, b) => (None, vec![*a, *b]),
            Inst::Bin(_, d, a, b) | Inst::Chk(_, d, a, b, _) | Inst::Cmp(_, d, a, b) => {
                (Some(*d), vec![*a, *b])
            }
            Inst::Call(d, _, args) => (*d, args.clone()),
        }
    }

    /// As [`Inst::operands`], as places to rewrite.
    pub fn operands_mut(&mut self) -> (Option<&mut VReg>, Vec<&mut VReg>) {
        match self {
            Inst::Const(d, _) | Inst::Addr(d, _) => (Some(d), vec![]),
            Inst::Move(d, a) | Inst::Load(d, a, _) | Inst::Load8(d, a, _) | Inst::Neg(d, a, _) => {
                (Some(d), vec![a])
            }
            Inst::Store(a, _, b) | Inst::Store8(a, _, b) => (None, vec![a, b]),
            Inst::Bin(_, d, a, b) | Inst::Chk(_, d, a, b, _) | Inst::Cmp(_, d, a, b) => {
                (Some(d), vec![a, b])
            }
            Inst::Call(d, _, args) => (d.as_mut(), args.iter_mut().collect()),
        }
    }
}

#[derive(Debug, PartialEq, Clone, Copy, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    And,
    Or,
    Shl,
    Shr,
    UDiv,
    URem,
    /// Signed and truncating. The divisor is never 0, and `INT_MIN / -1` never happens.
    SDiv,
    /// As `SDiv`; the remainder has the sign of the dividend.
    SRem,
    /// The high word of the signed 128-bit product.
    SMulH,
    /// Arithmetic right shift.
    Sar,
}

#[derive(Debug, PartialEq, Clone, Copy, Hash)]
pub enum ChkOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    /// `Div` and `Rem` that only check for a zero divisor: `INT_MIN / -1` cannot happen.
    DivZero,
    RemZero,
    /// `Div` and `Rem` that only check for `INT_MIN / -1`: the divisor cannot be 0.
    DivOver,
    RemOver,
}

/// A division: what it returns and which checks it makes.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Division {
    /// The remainder, not the quotient.
    pub rem: bool,
    /// Report 0 of the site when the divisor is 0.
    pub zero: bool,
    /// Report 1 of the site on `INT_MIN / -1`.
    pub overflow: bool,
}

impl ChkOp {
    #[must_use]
    pub fn division(self) -> Option<Division> {
        let (rem, zero, overflow) = match self {
            ChkOp::Add | ChkOp::Sub | ChkOp::Mul => return None,
            ChkOp::Div => (false, true, true),
            ChkOp::Rem => (true, true, true),
            ChkOp::DivZero => (false, true, false),
            ChkOp::RemZero => (true, true, false),
            ChkOp::DivOver => (false, false, true),
            ChkOp::RemOver => (true, false, true),
        };
        Some(Division {
            rem,
            zero,
            overflow,
        })
    }
}

impl Division {
    /// The checked op, or `None` when no check is left.
    #[must_use]
    pub fn op(self) -> Option<ChkOp> {
        Some(match (self.rem, self.zero, self.overflow) {
            (_, false, false) => return None,
            (false, true, true) => ChkOp::Div,
            (true, true, true) => ChkOp::Rem,
            (false, true, false) => ChkOp::DivZero,
            (true, true, false) => ChkOp::RemZero,
            (false, false, true) => ChkOp::DivOver,
            (true, false, true) => ChkOp::RemOver,
        })
    }
}

/// Signed, except `ULt`.
#[derive(Debug, PartialEq, Clone, Copy, Hash)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    ULt,
}

#[derive(Debug, Clone, PartialEq, Hash)]
pub enum Term {
    Jump(BlockId),
    /// To `then` when `a != 0`.
    Branch(VReg, BlockId, BlockId),
    Ret(Option<VReg>),
    /// Stops with report `index` of the site ([`site_symbol`]). Never returns.
    Raise(SiteId, usize),
    /// Tears down this frame and jumps to the callee's entry, prologue included. The first `n`
    /// registers already hold its arguments, and it returns straight to this function's caller.
    /// `n` is this function's parameter count, except that it is any number up to
    /// [`REGISTER_ARGS`] where both functions have no more parameters than that and the program
    /// is lowered for [`Abi::Register`].
    TailCall(SymName, u32),
}

impl Term {
    /// The register it reads. A `TailCall` reads its arguments besides.
    #[must_use]
    pub fn operand(&self) -> Option<VReg> {
        match self {
            Term::Branch(v, _, _) | Term::Ret(Some(v)) => Some(*v),
            Term::Jump(_) | Term::Ret(None) | Term::Raise(..) | Term::TailCall(..) => None,
        }
    }

    /// How many registers, from `v0`, a `TailCall` passes on. 0 for the rest.
    #[must_use]
    pub fn passed(&self) -> u32 {
        match self {
            Term::TailCall(_, args) => *args,
            _ => 0,
        }
    }

    /// As [`Term::operand`], as a place to rewrite.
    pub fn operand_mut(&mut self) -> Option<&mut VReg> {
        match self {
            Term::Branch(v, _, _) | Term::Ret(Some(v)) => Some(v),
            Term::Jump(_) | Term::Ret(None) | Term::Raise(..) | Term::TailCall(..) => None,
        }
    }

    pub fn targets_mut(&mut self) -> Vec<&mut BlockId> {
        match self {
            Term::Jump(to) => vec![to],
            Term::Branch(_, then, otherwise) => vec![then, otherwise],
            Term::Ret(_) | Term::Raise(..) | Term::TailCall(..) => vec![],
        }
    }
}

/// A Text block: `+0 len: i64`, `+8 bytes`, zero-padded to a multiple of 8.
#[must_use]
pub fn text_block(name: &str, text: &str) -> RoData {
    let mut bytes = (text.len() as u64).to_le_bytes().to_vec();
    bytes.extend(text.as_bytes());
    bytes.resize(bytes.len().next_multiple_of(8), 0);
    RoData {
        name: name.to_owned(),
        bytes,
    }
}

/// A zero-payload variant's singleton, `{tag, 0}`.
#[must_use]
pub fn singleton_block(name: &str, tag: u32) -> RoData {
    let mut bytes = u64::from(tag).to_le_bytes().to_vec();
    bytes.extend([0; 8]);
    RoData {
        name: name.to_owned(),
        bytes,
    }
}

/// Builds one `LirFn` block by block. Instructions go to the current block; once it has a
/// terminator, [`FnBuilder::is_open`] is false until another block is selected.
pub struct FnBuilder {
    name: SymName,
    params: u32,
    vregs: u32,
    blocks: Vec<(Vec<Inst>, Option<Term>)>,
    current: BlockId,
    stack_site: Option<SiteId>,
    /// The position of what is built next.
    loc: Option<Loc>,
    lines: Lines,
}

impl FnBuilder {
    #[must_use]
    pub fn new(name: &str, params: u32, stack_site: Option<SiteId>) -> FnBuilder {
        FnBuilder {
            name: name.to_owned(),
            params,
            vregs: params,
            blocks: vec![(Vec::new(), None)],
            current: 0,
            stack_site,
            loc: None,
            lines: Lines::default(),
        }
    }

    /// Tracks positions, starting from the function's header at `start`. Call it first, or not
    /// at all.
    pub fn track(&mut self, start: Loc) {
        self.loc = Some(start);
        self.lines.start = self.loc;
    }

    /// Moves to `loc` and returns the previous position, if positions are tracked.
    pub fn at(&mut self, loc: Loc) -> Option<Loc> {
        self.loc.as_mut().map(|old| std::mem::replace(old, loc))
    }

    // The position of the instruction or terminator just added to the current block
    fn mark(&mut self) {
        if let Some(loc) = self.loc {
            let block = self.current as usize;
            if self.lines.blocks.len() <= block {
                self.lines.blocks.resize_with(block + 1, Vec::new);
            }
            self.lines.blocks[block].push(loc);
        }
    }

    /// Keeps `v0 .. v(count - 1)` for the arguments of a `TailCall`.
    pub fn reserve(&mut self, count: u32) {
        self.vregs = self.vregs.max(count);
    }

    pub fn fresh(&mut self) -> VReg {
        self.vregs += 1;
        self.vregs - 1
    }

    pub fn push(&mut self, inst: Inst) {
        self.blocks[self.current as usize].0.push(inst);
        self.mark();
    }

    fn def(&mut self, inst: impl FnOnce(VReg) -> Inst) -> VReg {
        let v = self.fresh();
        self.push(inst(v));
        v
    }

    pub fn konst(&mut self, n: i64) -> VReg {
        self.def(|v| Inst::Const(v, n))
    }

    pub fn addr(&mut self, sym: &str) -> VReg {
        self.def(|v| Inst::Addr(v, sym.to_owned()))
    }

    pub fn mov(&mut self, dst: VReg, src: VReg) {
        self.push(Inst::Move(dst, src));
    }

    pub fn load(&mut self, a: VReg, off: i32) -> VReg {
        self.def(|v| Inst::Load(v, a, off))
    }

    pub fn load8(&mut self, a: VReg, off: i32) -> VReg {
        self.def(|v| Inst::Load8(v, a, off))
    }

    pub fn store(&mut self, a: VReg, off: i32, b: VReg) {
        self.push(Inst::Store(a, off, b));
    }

    pub fn store8(&mut self, a: VReg, off: i32, b: VReg) {
        self.push(Inst::Store8(a, off, b));
    }

    pub fn bin(&mut self, op: BinOp, a: VReg, b: VReg) -> VReg {
        self.def(|v| Inst::Bin(op, v, a, b))
    }

    /// `dst = a op b`, for a variable updated in place.
    pub fn bin_into(&mut self, dst: VReg, op: BinOp, a: VReg, b: VReg) {
        self.push(Inst::Bin(op, dst, a, b));
    }

    /// `dst = dst + n`.
    pub fn add_imm(&mut self, dst: VReg, n: i64) {
        let k = self.konst(n);
        self.bin_into(dst, BinOp::Add, dst, k);
    }

    pub fn chk(&mut self, op: ChkOp, a: VReg, b: VReg, site: SiteId) -> VReg {
        self.def(|v| Inst::Chk(op, v, a, b, site))
    }

    pub fn neg(&mut self, a: VReg, site: SiteId) -> VReg {
        self.def(|v| Inst::Neg(v, a, site))
    }

    pub fn cmp(&mut self, op: CmpOp, a: VReg, b: VReg) -> VReg {
        self.def(|v| Inst::Cmp(op, v, a, b))
    }

    /// `a op n` against a constant.
    pub fn cmp_imm(&mut self, op: CmpOp, a: VReg, n: i64) -> VReg {
        let k = self.konst(n);
        self.cmp(op, a, k)
    }

    pub fn call(&mut self, f: &str, args: &[VReg]) -> VReg {
        self.def(|v| Inst::Call(Some(v), f.to_owned(), args.to_vec()))
    }

    pub fn call_void(&mut self, f: &str, args: &[VReg]) {
        self.push(Inst::Call(None, f.to_owned(), args.to_vec()));
    }

    /// A new, empty block; the current block does not change.
    pub fn block(&mut self) -> BlockId {
        self.blocks.push((Vec::new(), None));
        BlockId::try_from(self.blocks.len() - 1).unwrap_or(BlockId::MAX)
    }

    pub fn switch(&mut self, block: BlockId) {
        self.current = block;
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.blocks[self.current as usize].1.is_none()
    }

    fn terminate(&mut self, term: Term) {
        let slot = &mut self.blocks[self.current as usize].1;
        if slot.is_none() {
            *slot = Some(term);
            self.mark();
        }
    }

    pub fn jump(&mut self, to: BlockId) {
        self.terminate(Term::Jump(to));
    }

    pub fn branch(&mut self, cond: VReg, then: BlockId, otherwise: BlockId) {
        self.terminate(Term::Branch(cond, then, otherwise));
    }

    pub fn ret(&mut self, value: Option<VReg>) {
        self.terminate(Term::Ret(value));
    }

    pub fn raise(&mut self, site: SiteId) {
        self.terminate(Term::Raise(site, 0));
    }

    pub fn tail_call(&mut self, f: &str, args: u32) {
        self.terminate(Term::TailCall(f.to_owned(), args));
    }

    /// Runs `then` when `cond != 0`, then continues after it.
    pub fn if_(&mut self, cond: VReg, then: impl FnOnce(&mut Self)) {
        self.if_else(cond, then, |_| {});
    }

    pub fn if_else(
        &mut self,
        cond: VReg,
        then: impl FnOnce(&mut Self),
        otherwise: impl FnOnce(&mut Self),
    ) {
        let (then_block, else_block, join) = (self.block(), self.block(), self.block());
        self.branch(cond, then_block, else_block);
        self.switch(then_block);
        then(self);
        self.jump(join);
        self.switch(else_block);
        otherwise(self);
        self.jump(join);
        self.switch(join);
    }

    /// `while cond { body }`; `cond` is re-evaluated at the loop head.
    pub fn while_(&mut self, cond: impl FnOnce(&mut Self) -> VReg, body: impl FnOnce(&mut Self)) {
        let (head, body_block, exit) = (self.block(), self.block(), self.block());
        self.jump(head);
        self.switch(head);
        let c = cond(self);
        self.branch(c, body_block, exit);
        self.switch(body_block);
        body(self);
        self.jump(head);
        self.switch(exit);
    }

    /// The function; a block left open (dead code after a diverging statement) returns.
    #[must_use]
    pub fn finish(self) -> LirFn {
        LirFn {
            name: self.name,
            params: self.params,
            vregs: self.vregs,
            blocks: self
                .blocks
                .into_iter()
                .map(|(insts, term)| Block {
                    insts,
                    term: term.unwrap_or(Term::Ret(None)),
                })
                .collect(),
            stack_site: self.stack_site,
            heap: BTreeMap::new(),
            param_ranges: Vec::new(),
            lines: self.lines,
        }
    }
}

fn args(vregs: &[VReg]) -> String {
    vregs
        .iter()
        .map(|v| format!("v{v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn bin_name(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::And => "and",
        BinOp::Or => "or",
        BinOp::Shl => "shl",
        BinOp::Shr => "shr",
        BinOp::UDiv => "udiv",
        BinOp::URem => "urem",
        BinOp::SDiv => "sdiv",
        BinOp::SRem => "srem",
        BinOp::SMulH => "smulh",
        BinOp::Sar => "sar",
    }
}

fn chk_name(op: ChkOp) -> &'static str {
    match op {
        ChkOp::Add => "add",
        ChkOp::Sub => "sub",
        ChkOp::Mul => "mul",
        ChkOp::Div => "div",
        ChkOp::Rem => "rem",
        ChkOp::DivZero => "div.zero",
        ChkOp::RemZero => "rem.zero",
        ChkOp::DivOver => "div.over",
        ChkOp::RemOver => "rem.over",
    }
}

fn cmp_name(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Eq => "eq",
        CmpOp::Ne => "ne",
        CmpOp::Lt => "lt",
        CmpOp::Le => "le",
        CmpOp::Gt => "gt",
        CmpOp::Ge => "ge",
        CmpOp::ULt => "ult",
    }
}

fn dump_fn(out: &mut String, function: &LirFn) {
    let _ = write!(
        out,
        "fn {} params={} vregs={}",
        function.name, function.params, function.vregs
    );
    if let Some(site) = function.stack_site {
        let _ = write!(out, " stack=site.{site}");
    }
    out.push('\n');
    for (id, block) in function.blocks.iter().enumerate() {
        let _ = writeln!(out, "b{id}:");
        for inst in &block.insts {
            let _ = match inst {
                Inst::Const(v, n) => writeln!(out, "  v{v} = const {n}"),
                Inst::Addr(v, sym) => writeln!(out, "  v{v} = addr {sym}"),
                Inst::Move(v, a) => writeln!(out, "  v{v} = move v{a}"),
                Inst::Load(v, a, off) => writeln!(out, "  v{v} = load v{a}, {off}"),
                Inst::Load8(v, a, off) => writeln!(out, "  v{v} = load8 v{a}, {off}"),
                Inst::Store(a, off, b) => writeln!(out, "  store v{a}, {off}, v{b}"),
                Inst::Store8(a, off, b) => writeln!(out, "  store8 v{a}, {off}, v{b}"),
                Inst::Bin(op, v, a, b) => writeln!(out, "  v{v} = {} v{a}, v{b}", bin_name(*op)),
                Inst::Chk(op, v, a, b, site) => {
                    writeln!(
                        out,
                        "  v{v} = {}.chk v{a}, v{b} @site.{site}",
                        chk_name(*op)
                    )
                }
                Inst::Neg(v, a, site) => writeln!(out, "  v{v} = neg.chk v{a} @site.{site}"),
                Inst::Cmp(op, v, a, b) => writeln!(out, "  v{v} = {} v{a}, v{b}", cmp_name(*op)),
                Inst::Call(Some(v), f, a) => writeln!(out, "  v{v} = call {f}({})", args(a)),
                Inst::Call(None, f, a) => writeln!(out, "  call {f}({})", args(a)),
            };
        }
        let _ = match &block.term {
            Term::Jump(to) => writeln!(out, "  jump b{to}"),
            Term::Branch(c, then, otherwise) => {
                writeln!(out, "  branch v{c}, b{then}, b{otherwise}")
            }
            Term::Ret(Some(v)) => writeln!(out, "  ret v{v}"),
            Term::Ret(None) => writeln!(out, "  ret"),
            Term::Raise(site, index) => writeln!(out, "  raise {}", site_symbol(*site, *index)),
            Term::TailCall(f, args) if *args == function.params => {
                writeln!(out, "  tailcall {f}")
            }
            Term::TailCall(f, args) => writeln!(out, "  tailcall {f} args={args}"),
        };
    }
}

/// The `lingua lir` dump: one function per paragraph, then one line per site.
#[must_use]
pub fn dump(functions: &[LirFn], sites: &[Site]) -> String {
    let mut out = String::new();
    for (index, function) in functions.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        dump_fn(&mut out, function);
    }
    if !sites.is_empty() {
        out.push('\n');
    }
    for (id, site) in sites.iter().enumerate() {
        let kinds: Vec<String> = site
            .reports
            .iter()
            .map(|report| match report.kind {
                ReportKind::Exception => "exception".to_owned(),
                ReportKind::Fault(code) => format!("fault {code}"),
                ReportKind::Internal => "internal".to_owned(),
            })
            .collect();
        let _ = writeln!(out, "site.{id} {} {}", kinds.join(" "), site.at);
    }
    out
}

/// What `lingua lir` prints after [`dump`]: the words of each `const.<n>` block, one per line.
/// Only [`Profile::Release`](super::Profile::Release) has any.
#[must_use]
pub fn dump_consts(rodata: &[RoData]) -> String {
    let mut out = String::new();
    for block in rodata.iter().filter(|b| b.name.starts_with("const.")) {
        out.push_str(&block.name);
        for word in block.bytes.as_chunks().0 {
            let _ = write!(out, " {}", i64::from_le_bytes(*word));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_block_is_length_then_bytes_padded_to_eight() {
        assert_eq!(
            text_block("s", "hi").bytes,
            [2, 0, 0, 0, 0, 0, 0, 0, b'h', b'i', 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(text_block("s", "").bytes, [0; 8]);
        assert_eq!(text_block("s", "12345678").bytes.len(), 16);
        assert_eq!(
            singleton_block("v", 1).bytes,
            [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn dump_consts_prints_the_words_of_the_promoted_blocks_only() {
        let block = RoData {
            name: "const.0".to_owned(),
            bytes: [2i64, 3, -1].map(i64::to_le_bytes).concat(),
        };
        assert_eq!(
            dump_consts(&[text_block("str.0", "hi"), block]),
            "const.0 2 3 -1\n"
        );
        assert_eq!(dump_consts(&[text_block("str.0", "hi")]), "");
    }

    #[test]
    fn the_builder_numbers_vregs_after_the_params_and_closes_blocks() {
        let mut b = FnBuilder::new("rt.f", 1, None);
        let one = b.konst(1);
        let c = b.cmp(CmpOp::Lt, 0, one);
        b.if_(c, |b| b.ret(Some(one)));
        b.ret(Some(0));
        assert!(!b.is_open());
        b.ret(None); // ignored: the block already has a terminator
        let function = b.finish();
        assert_eq!(function.vregs, 3);
        assert_eq!(
            dump(&[function], &[]),
            "fn rt.f params=1 vregs=3
b0:
  v1 = const 1
  v2 = lt v0, v1
  branch v2, b1, b2
b1:
  ret v1
b2:
  jump b3
b3:
  ret v0
"
        );
    }

    #[test]
    fn dump_counts_tail_arguments_that_differ_from_the_parameters() {
        let mut b = FnBuilder::new("m.f", 2, None);
        b.tail_call("m.h", 1);
        assert_eq!(
            dump(&[b.finish()], &[]),
            "fn m.f params=2 vregs=2\nb0:\n  tailcall m.h args=1\n"
        );
    }

    #[test]
    fn dump_prints_every_form_and_the_sites() {
        let function = LirFn {
            name: "m.f".to_owned(),
            params: 2,
            vregs: 9,
            blocks: vec![
                Block {
                    insts: vec![
                        Inst::Const(2, -8),
                        Inst::Addr(3, "str.0".to_owned()),
                        Inst::Move(4, 3),
                        Inst::Load(5, 0, 8),
                        Inst::Store(0, 16, 5),
                        Inst::Load8(5, 0, 8),
                        Inst::Store8(0, 9, 5),
                        Inst::Bin(BinOp::Shl, 6, 1, 2),
                        Inst::Chk(ChkOp::Div, 7, 0, 1, 1),
                        Inst::Neg(7, 7, 0),
                        Inst::Cmp(CmpOp::ULt, 8, 0, 1),
                        Inst::Call(None, "rt.g".to_owned(), vec![0, 3]),
                        Inst::Call(Some(8), "rt.h".to_owned(), vec![]),
                    ],
                    term: Term::Branch(8, 1, 2),
                },
                Block {
                    insts: vec![],
                    term: Term::Jump(2),
                },
                Block {
                    insts: vec![],
                    term: Term::Raise(1, 1),
                },
                Block {
                    insts: vec![],
                    term: Term::TailCall("m.g".to_owned(), 2),
                },
            ],
            stack_site: Some(0),
            heap: std::collections::BTreeMap::new(),
            param_ranges: vec![],
            lines: Lines::default(),
        };
        let report = |kind| Report {
            kind,
            text: String::new(),
        };
        let sites = [
            Site {
                at: "m.lf:1:1".to_owned(),
                reports: vec![report(ReportKind::Fault("L077"))],
                operands: vec![],
            },
            Site {
                at: "m.lf:3:10".to_owned(),
                reports: vec![
                    report(ReportKind::Fault("L076")),
                    report(ReportKind::Fault("L040")),
                ],
                operands: vec![],
            },
            Site {
                at: "m.lf:4:3".to_owned(),
                reports: vec![report(ReportKind::Exception)],
                operands: vec![],
            },
        ];
        assert_eq!(
            dump(&[function], &sites),
            "fn m.f params=2 vregs=9 stack=site.0
b0:
  v2 = const -8
  v3 = addr str.0
  v4 = move v3
  v5 = load v0, 8
  store v0, 16, v5
  v5 = load8 v0, 8
  store8 v0, 9, v5
  v6 = shl v1, v2
  v7 = div.chk v0, v1 @site.1
  v7 = neg.chk v7 @site.0
  v8 = ult v0, v1
  call rt.g(v0, v3)
  v8 = call rt.h()
  branch v8, b1, b2
b1:
  jump b2
b2:
  raise site.1.1
b3:
  tailcall m.g

site.0 fault L077 m.lf:1:1
site.1 fault L076 fault L040 m.lf:3:10
site.2 exception m.lf:4:3
"
        );
        assert_eq!(site_symbol(1, 0), "site.1");
        assert_eq!(site_symbol(1, 1), "site.1.1");
    }
}

//! Compiles TIR to the flat bytecode `vm.rs` runs. Every function, comptime root, and
//! example expression a run reaches is appended to one [`Code`], a function when it is first
//! called. Each local has a slot in its frame, so running looks no name up.
//!
//! Fuel is one step per expression entered, statement entered, and loop back-edge, charged
//! before the node does anything. Steps with nothing observable between them share one
//! [`Op::Fuel`], and `Code.ticks` keeps where each of them is for `L042`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;

use super::coverage::{BranchId, BranchKind, CoverageTracker};
use super::{Ast, Functions, NOWHERE, Value};
use crate::ast::{QuoteBody, Span};
use crate::tir::{
    CmpOp, HostOp, SymbolId, TirArm, TirArmBody, TirBody, TirExpr, TirFn, TirKind, TirPat, TirStmt,
    prelude, self_update,
};

/// No index: a function not compiled yet, or a fuel group that enters no expression.
pub(super) const NONE: u32 = u32::MAX;

/// One instruction. Operands come off the value stack, the last one on top, and the result
/// goes back on it. A `u32` named `to` is an index into `Code.ops`, and `slot` counts from
/// the frame's base.
#[derive(Debug, Clone, Copy)]
pub(super) enum Op {
    /// Charges `n` steps, `ticks[start..start + n]`. `last` is the last expression entered.
    Fuel {
        n: u32,
        start: u32,
        last: u32,
    },
    Int(i64),
    Bool(bool),
    Nothing,
    /// `pool[i]`: a text or a comptime literal.
    Const(u32),
    Load(u32),
    Store(u32),
    /// Moves the list in `slot` to where a self-update left a hole for it, the first of the
    /// top `n` operands, so that nothing else holds the buffer the call may write to.
    Take {
        slot: u32,
        n: u32,
    },
    Pop,
    List(u32),
    Record(SymbolId, u32),
    /// Whether it has a payload.
    Variant(SymbolId, bool),
    Field(u32),
    /// Whether the index is checked.
    Index(bool),
    Neg,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Cmp(CmpOp),
    Concat(u32),
    /// `ranges[i]`
    IntIn(u32),
    Jump(u32),
    JumpUnless(u32),
    /// Jumps unless the local is this variant.
    JumpUnlessVariant {
        slot: u32,
        id: SymbolId,
        to: u32,
    },
    /// Copies the payload of the variant in `slot` to `into`.
    Payload {
        slot: u32,
        into: u32,
    },
    /// Binds `pats[pat]` against the local, or jumps.
    Match {
        slot: u32,
        pat: u32,
        to: u32,
    },
    /// `state` is the next integer and `state + 1` the bound: binds `slot`, or jumps.
    RangeNext {
        state: u32,
        slot: u32,
        to: u32,
    },
    /// `state` is the next index and `state + 1` the list: binds `slot`, or jumps.
    ListNext {
        state: u32,
        slot: u32,
        to: u32,
    },
    /// `fns[i]` with as many arguments as it has parameters.
    Call(u32),
    /// `Call` that replaces the running frame.
    TailCall(u32),
    Prelude(SymbolId, u32),
    /// The body of `fns[i]`, `money.percent`.
    Primitive(u32),
    Resource(SymbolId, u32),
    /// The operand of `write_stdout`, if that is the operation, is on the stack.
    Host(HostOp),
    /// A call of a function this run was not given.
    Missing(SymbolId),
    ClockNow,
    FsRead,
    CatalogColumns,
    Log,
    /// Raises `messages[i]` unless the operand is true.
    Assert(u32),
    /// Raises `messages[i]`.
    Fail(u32),
    /// Charges the heap for copying a `TypeExpr` operand, which stays on the stack.
    TypeOperand,
    TypeList,
    TypeResult,
    /// `quotes[i]` with this many holes.
    Quote(u32, u32),
    Return,
    /// The branch starts. Only with a [`CoverageTracker`].
    Cover(BranchId),
    /// TIR the checker never produces: `messages[i]`.
    Bug(u32),
}

/// A pattern with its binders as slots.
#[derive(Debug)]
pub(super) enum Pat<'a> {
    Wild,
    Bind(u32),
    Variant(SymbolId, Option<Box<Pat<'a>>>),
    Int(i64),
    Text(&'a str),
    List(Vec<Pat<'a>>),
}

#[derive(Debug)]
pub(super) struct FnCode<'a> {
    pub f: &'a TirFn,
    /// The index of its module's `File`.
    pub module: usize,
    /// Its first op, or [`NONE`] until it is compiled.
    pub entry: u32,
    /// Slots in its frame, the parameters first.
    pub locals: u32,
}

/// A run's bytecode and the tables its operands index.
pub(super) struct Code<'a> {
    functions: Functions<'a>,
    fn_index: HashMap<SymbolId, u32>,
    pub ops: Vec<Op>,
    /// What each op reports at.
    pub spans: Vec<Span>,
    /// The span of each step; `None` for a statement or a back-edge, which has the last
    /// expression's. `ticks[0]` is before any expression.
    pub ticks: Vec<Option<Span>>,
    pub fns: Vec<FnCode<'a>>,
    pub pool: Vec<Value>,
    pub ranges: Vec<(i64, i64)>,
    pub pats: Vec<Pat<'a>>,
    pub quotes: Vec<&'a QuoteBody>,
    pub messages: Vec<Cow<'a, str>>,
    /// Set before anything is compiled, for `check --coverage`.
    pub coverage: Option<CoverageTracker<'a>>,
}

fn index(n: usize) -> u32 {
    u32::try_from(n).expect("a program has fewer than 2^32 nodes")
}

// Adds `item` to a table and returns its index
pub(super) fn push<T>(table: &mut Vec<T>, item: T) -> u32 {
    table.push(item);
    index(table.len() - 1)
}

impl<'a> Code<'a> {
    pub fn new(functions: Functions<'a>) -> Self {
        Code {
            functions,
            fn_index: HashMap::new(),
            ops: Vec::new(),
            spans: Vec::new(),
            ticks: vec![Some(NOWHERE)],
            fns: Vec::new(),
            pool: Vec::new(),
            ranges: Vec::new(),
            pats: Vec::new(),
            quotes: Vec::new(),
            messages: Vec::new(),
            coverage: None,
        }
    }

    /// Runs `f` in place of the function with its id. Call it before anything compiles.
    pub fn replace(&mut self, f: &'a TirFn) {
        if let Some((_, old)) = self.functions.get_mut(&f.id) {
            *old = f;
        }
    }

    /// The index in `fns` of `id`, or `None` when this run was not given it.
    pub fn function(&mut self, id: SymbolId) -> Option<u32> {
        if let Some(&i) = self.fn_index.get(&id) {
            return Some(i);
        }
        let &(module, f) = self.functions.get(&id)?;
        let code = FnCode {
            f,
            module,
            entry: NONE,
            locals: 0,
        };
        let i = push(&mut self.fns, code);
        self.fn_index.insert(id, i);
        Some(i)
    }

    /// Compiles `fns[i]`.
    pub fn compile_fn(&mut self, i: u32) {
        let f = self.fns[i as usize].f;
        let entry = index(self.ops.len());
        let mut c = Compiler::new(self);
        c.function = Some(i);
        for &param in &f.params {
            c.slot(param);
        }
        match &f.body {
            TirBody::Stmts(body) => {
                c.block(body);
                c.bug("a function fell off its end".into(), f.span);
            }
            TirBody::Primitive => {
                for slot in 0..c.locals {
                    c.op(Op::Load(slot), f.span);
                }
                c.op(Op::Primitive(i), f.span);
                c.op(Op::Return, f.span);
            }
        }
        let locals = c.locals;
        let code = &mut self.fns[i as usize];
        (code.entry, code.locals) = (entry, locals);
    }

    /// Compiles a root: `stmts`, then the value of `value`, or `nothing`. Returns its first
    /// op and its slot count.
    pub fn compile_root(&mut self, stmts: &'a [TirStmt], value: Option<&'a TirExpr>) -> (u32, u32) {
        let entry = index(self.ops.len());
        let mut c = Compiler::new(self);
        c.block(stmts);
        match value {
            Some(e) => c.expr(e),
            None => c.op(Op::Nothing, NOWHERE),
        }
        c.op(Op::Return, NOWHERE);
        (entry, c.locals)
    }
}

/// Compiles one frame's code.
struct Compiler<'c, 'a> {
    code: &'c mut Code<'a>,
    slots: HashMap<SymbolId, u32>,
    locals: u32,
    /// The `Op::Fuel` later steps can still join: nothing since it can fault, have an effect,
    /// or be jumped to.
    fuel: Option<usize>,
    /// The index in `Code.fns` of the function, whose branches count; `None` in a root.
    function: Option<u32>,
    /// The read of the list in the self-update being compiled, and the list's slot.
    updated: Option<(&'a TirExpr, u32)>,
}

impl<'c, 'a> Compiler<'c, 'a> {
    fn new(code: &'c mut Code<'a>) -> Self {
        Compiler {
            code,
            slots: HashMap::new(),
            locals: 0,
            fuel: None,
            function: None,
            updated: None,
        }
    }

    // The slot of `id`, a new one when this is its first binder
    fn slot(&mut self, id: SymbolId) -> u32 {
        if let Some(&slot) = self.slots.get(&id) {
            return slot;
        }
        let slot = self.temps(1);
        self.slots.insert(id, slot);
        slot
    }

    // `n` slots in a row that no name has
    fn temps(&mut self, n: u32) -> u32 {
        self.locals += n;
        self.locals - n
    }

    fn op(&mut self, op: Op, span: Span) {
        let quiet = matches!(
            op,
            Op::Fuel { .. }
                | Op::Int(_)
                | Op::Bool(_)
                | Op::Nothing
                | Op::Const(_)
                | Op::Load(_)
                | Op::Store(_)
                | Op::Pop
                | Op::Field(_)
                | Op::Cmp(_)
        );
        if !quiet {
            self.fuel = None;
        }
        self.code.ops.push(op);
        self.code.spans.push(span);
    }

    // One step of fuel: `span` for an expression, `None` for a statement or a back-edge
    fn tick(&mut self, span: Option<Span>) {
        let at = push(&mut self.code.ticks, span);
        let group = self.fuel.unwrap_or_else(|| {
            let fuel = Op::Fuel {
                n: 0,
                start: at,
                last: NONE,
            };
            self.op(fuel, NOWHERE);
            self.code.ops.len() - 1
        });
        self.fuel = Some(group);
        if let Op::Fuel { n, last, .. } = &mut self.code.ops[group] {
            *n += 1;
            if span.is_some() {
                *last = at;
            }
        }
    }

    // The next op's index, as a jump target
    fn label(&mut self) -> u32 {
        self.fuel = None;
        index(self.code.ops.len())
    }

    // Adds a jump for `land`
    fn jump(&mut self, op: Op) -> usize {
        self.op(op, NOWHERE);
        self.code.ops.len() - 1
    }

    // Makes the jump at `from` land on the next op
    fn land(&mut self, from: usize) {
        let here = self.label();
        match &mut self.code.ops[from] {
            Op::Jump(to)
            | Op::JumpUnless(to)
            | Op::JumpUnlessVariant { to, .. }
            | Op::Match { to, .. }
            | Op::RangeNext { to, .. }
            | Op::ListNext { to, .. } => *to = here,
            _ => {}
        }
    }

    // Marks the start of a branch
    fn cover(&mut self, kind: BranchKind<'a>, span: Span) {
        if let (Some(function), Some(coverage)) = (self.function, &mut self.code.coverage) {
            let id = coverage.add(function, kind, span);
            self.op(Op::Cover(id), NOWHERE);
        }
    }

    // Whether `cover` emits anything
    fn covers(&self) -> bool {
        self.function.is_some() && self.code.coverage.is_some()
    }

    fn bug(&mut self, what: Cow<'a, str>, span: Span) {
        let message = push(&mut self.code.messages, what);
        self.op(Op::Bug(message), span);
    }

    fn message(&mut self, message: &'a str) -> u32 {
        push(&mut self.code.messages, message.into())
    }

    fn constant(&mut self, v: Value, span: Span) {
        let i = push(&mut self.code.pool, v);
        self.op(Op::Const(i), span);
    }

    fn exprs(&mut self, items: &'a [TirExpr]) -> u32 {
        for e in items {
            self.expr(e);
        }
        index(items.len())
    }

    fn pair(&mut self, a: &'a TirExpr, b: &'a TirExpr, op: Op, span: Span) {
        self.expr(a);
        self.expr(b);
        self.op(op, span);
    }

    fn unary(&mut self, a: &'a TirExpr, op: Op, span: Span) {
        self.expr(a);
        self.op(op, span);
    }

    // Leaves the value of `e` on the stack
    fn expr(&mut self, e: &'a TirExpr) {
        let span = e.span;
        self.tick(Some(span));
        match &e.kind {
            TirKind::Int(n) => self.op(Op::Int(*n), span),
            TirKind::Text(t) => self.constant(Value::Text(t.as_str().into()), span),
            TirKind::Bool(b) => self.op(Op::Bool(*b), span),
            TirKind::Nothing => self.op(Op::Nothing, span),
            TirKind::Local(_) if self.takes(e).is_some() => self.op(Op::Nothing, span),
            TirKind::Local(id) => match self.slots.get(id) {
                Some(&slot) => self.op(Op::Load(slot), span),
                None => self.bug(format!("unbound local {id}").into(), span),
            },
            TirKind::List(items) => {
                let n = self.exprs(items);
                self.op(Op::List(n), span);
            }
            TirKind::Record(id, fields) => {
                let n = self.exprs(fields);
                self.op(Op::Record(*id, n), span);
            }
            TirKind::Variant(id, payload) => {
                if let Some(p) = payload {
                    self.expr(p);
                }
                self.op(Op::Variant(*id, payload.is_some()), span);
            }
            TirKind::Call(id, args) => self.call(*id, args, span, false),
            TirKind::Field(record, i) => self.unary(record, Op::Field(*i), span),
            TirKind::Index {
                list,
                index,
                checked,
            } => self.pair(list, index, Op::Index(*checked), span),
            TirKind::Neg(a) => self.unary(a, Op::Neg, span),
            TirKind::Add(a, b) => self.pair(a, b, Op::Add, span),
            TirKind::Sub(a, b) => self.pair(a, b, Op::Sub, span),
            TirKind::Mul(a, b) => self.pair(a, b, Op::Mul, span),
            TirKind::Div(a, b) => self.pair(a, b, Op::Div, span),
            TirKind::Rem(a, b) => self.pair(a, b, Op::Rem, span),
            TirKind::Cmp(op, a, b) => self.pair(a, b, Op::Cmp(*op), span),
            TirKind::Match(scrutinee, arms) => self.matching(scrutinee, arms, true),
            TirKind::Concat(parts) => {
                let n = self.exprs(parts);
                self.op(Op::Concat(n), span);
            }
            TirKind::IntIn(a, lo, hi) => self.int_in(a, *lo, *hi, span),
            TirKind::IntAtLeast(a, lo) => self.int_in(a, *lo, i64::MAX, span),
            TirKind::ClockNow => self.op(Op::ClockNow, span),
            TirKind::HostCall(op, args) => {
                self.exprs(args);
                self.op(Op::Host(*op), span);
            }
            TirKind::ResourceCall(op, args) => {
                let n = self.exprs(args);
                self.op(Op::Resource(*op, n), span);
            }
            TirKind::Log(message) => self.unary(message, Op::Log, span),
            TirKind::Let(binds, body) => {
                self.binds(binds);
                self.expr(body);
            }
            TirKind::FsRead(path) => self.unary(path, Op::FsRead, span),
            TirKind::TypeValue(record) => {
                self.constant(Value::Type(Rc::new(record.clone())), span);
            }
            TirKind::TypeExpr(ty) => self.constant(Value::TypeExpr(Rc::new(ty.clone())), span),
            TirKind::TypeList(elem) => {
                self.unary(elem, Op::TypeOperand, elem.span);
                self.op(Op::TypeList, span);
            }
            TirKind::TypeResult(ok, err) => {
                self.unary(ok, Op::TypeOperand, ok.span);
                self.unary(err, Op::TypeOperand, err.span);
                self.op(Op::TypeResult, span);
            }
            TirKind::Quote(template, holes) if holes.is_empty() => {
                self.constant(Value::Expr(Ast(Rc::new(template.as_ref().clone()))), span);
            }
            TirKind::Quote(template, holes) => {
                let n = self.exprs(holes);
                let i = push(&mut self.code.quotes, template);
                self.op(Op::Quote(i, n), span);
            }
            TirKind::CatalogColumns(table) => self.unary(table, Op::CatalogColumns, span),
        }
    }

    fn int_in(&mut self, a: &'a TirExpr, lo: i64, hi: i64, span: Span) {
        let range = push(&mut self.code.ranges, (lo, hi));
        self.unary(a, Op::IntIn(range), span);
    }

    fn binds(&mut self, binds: &'a [(SymbolId, TirExpr)]) {
        for (id, value) in binds {
            self.expr(value);
            let slot = self.slot(*id);
            self.op(Op::Store(slot), value.span);
        }
    }

    // `tail` returns the result, in place of this frame when the callee is a user function
    fn call(&mut self, id: SymbolId, args: &'a [TirExpr], span: Span, tail: bool) {
        let n = self.exprs(args);
        if let Some(slot) = args.first().and_then(|list| self.takes(list)) {
            self.op(Op::Take { slot, n }, span);
        }
        let op = if id < prelude::END {
            Op::Prelude(id, n)
        } else if let Some(i) = self.code.function(id) {
            if self.code.fns[i as usize].f.params.len() != args.len() {
                return self.bug("a call with the wrong number of arguments".into(), span);
            }
            if tail {
                return self.op(Op::TailCall(i), span);
            }
            Op::Call(i)
        } else {
            Op::Missing(id)
        };
        self.op(op, span);
        if tail {
            self.op(Op::Return, span);
        }
    }

    // Returns the value of `e`. A call under the checker's argument temporaries is a tail
    // call too.
    fn ret(&mut self, e: &'a TirExpr) {
        match &e.kind {
            TirKind::Let(binds, body) => {
                self.tick(Some(e.span));
                self.binds(binds);
                self.ret(body);
            }
            TirKind::Call(id, args) => {
                self.tick(Some(e.span));
                self.call(*id, args, e.span, true);
            }
            _ => self.unary(e, Op::Return, e.span),
        }
    }

    fn block(&mut self, stmts: &'a [TirStmt]) {
        for stmt in stmts {
            self.tick(None);
            self.stmt(stmt);
        }
    }

    // The end of a loop body: its back-edge, and where the loop ends
    fn back(&mut self, head: u32, exit: usize) {
        self.tick(None);
        self.op(Op::Jump(head), NOWHERE);
        self.land(exit);
    }

    // The slot of the list that `e` reads for its own update
    fn takes(&self, e: &TirExpr) -> Option<u32> {
        let (list, slot) = self.updated?;
        std::ptr::eq(list, e).then_some(slot)
    }

    // `set id = e`, a self-update whose read of the list is `list`
    fn update(&mut self, id: SymbolId, e: &'a TirExpr, list: &'a TirExpr) {
        let slot = self.slot(id);
        let temporaries = self.locals;
        self.updated = Some((list, slot));
        self.expr(e);
        self.updated = None;
        self.op(Op::Store(slot), e.span);
        // They hold the list too
        for temporary in temporaries..self.locals {
            self.op(Op::Nothing, e.span);
            self.op(Op::Store(temporary), e.span);
        }
    }

    fn stmt(&mut self, stmt: &'a TirStmt) {
        match stmt {
            TirStmt::Set(id, e) if let Some(update) = self_update(*id, e) => {
                self.update(*id, e, update.list);
            }
            TirStmt::Let(id, e) | TirStmt::Set(id, e) => {
                self.expr(e);
                let slot = self.slot(*id);
                self.op(Op::Store(slot), e.span);
            }
            TirStmt::Return(e) => self.ret(e),
            TirStmt::Assert {
                cond,
                message,
                span,
            } => {
                let message = self.message(message);
                self.unary(cond, Op::Assert(message), *span);
            }
            TirStmt::Fail { message, span } => {
                let message = self.message(message);
                self.op(Op::Fail(message), *span);
            }
            TirStmt::If(cond, then, otherwise, span) => {
                self.expr(cond);
                let unless = self.jump(Op::JumpUnless(NONE));
                self.cover(BranchKind::Then, *span);
                self.block(then);
                if otherwise.is_empty() && !self.covers() {
                    return self.land(unless);
                }
                let end = self.jump(Op::Jump(NONE));
                self.land(unless);
                let kind = if otherwise.is_empty() {
                    BranchKind::NoElse
                } else {
                    BranchKind::Else
                };
                self.cover(kind, *span);
                self.block(otherwise);
                self.land(end);
            }
            TirStmt::ForList(id, list, body) => {
                let (state, to) = (self.temps(2), NONE);
                self.expr(list);
                self.op(Op::Store(state + 1), list.span);
                self.op(Op::Int(0), list.span);
                self.op(Op::Store(state), list.span);
                let slot = self.slot(*id);
                let head = self.label();
                let exit = self.jump(Op::ListNext { state, slot, to });
                self.block(body);
                self.back(head, exit);
            }
            TirStmt::ForRange(id, low, high, body) => {
                let (state, to) = (self.temps(2), NONE);
                self.unary(low, Op::Store(state), low.span);
                self.unary(high, Op::Store(state + 1), high.span);
                let slot = self.slot(*id);
                let head = self.label();
                let exit = self.jump(Op::RangeNext { state, slot, to });
                self.block(body);
                self.back(head, exit);
            }
            TirStmt::WhileIs {
                scrutinee,
                variant,
                payload,
                body,
                span,
            } => {
                let Some(&slot) = self.slots.get(scrutinee) else {
                    return self.bug("unbound `while` scrutinee".into(), NOWHERE);
                };
                let (id, to) = (*variant, NONE);
                if self.covers() {
                    // One more test before the loop: a later exit is not a skipped body
                    let skips = self.jump(Op::JumpUnlessVariant { slot, id, to });
                    let enters = self.jump(Op::Jump(NONE));
                    self.land(skips);
                    self.cover(BranchKind::WhileSkipped, *span);
                    self.land(enters);
                }
                let head = self.label();
                let exit = self.jump(Op::JumpUnlessVariant { slot, id, to });
                self.cover(BranchKind::WhileEntered, *span);
                if let Some(id) = payload {
                    let into = self.slot(*id);
                    self.op(Op::Payload { slot, into }, NOWHERE);
                }
                self.block(body);
                self.back(head, exit);
            }
            TirStmt::Match(scrutinee, arms) => self.matching(scrutinee, arms, false),
            TirStmt::Expr(e) => self.unary(e, Op::Pop, e.span),
        }
    }

    // The first arm whose pattern matches. `value` leaves the arm's value on the stack; a
    // statement arm's is `nothing`.
    fn matching(&mut self, scrutinee: &'a TirExpr, arms: &'a [TirArm], value: bool) {
        let local = match &scrutinee.kind {
            TirKind::Local(id) => self.slots.get(id).copied(),
            _ => None,
        };
        // A local is tested where it is: no arm runs before the last test
        let slot = if let Some(slot) = local {
            self.tick(Some(scrutinee.span));
            slot
        } else {
            let slot = self.temps(1);
            self.unary(scrutinee, Op::Store(slot), scrutinee.span);
            slot
        };
        let mut ends = Vec::new();
        for arm in arms {
            let fails = self.pattern(&arm.pat, slot, arm.span);
            self.cover(BranchKind::Arm(&arm.pat), arm.span);
            match &arm.body {
                TirArmBody::Expr(e) => {
                    self.expr(e);
                    if !value {
                        self.op(Op::Pop, e.span);
                    }
                }
                TirArmBody::Stmts(stmts) => {
                    self.block(stmts);
                    if value {
                        self.op(Op::Nothing, arm.span);
                    }
                }
            }
            ends.push(self.jump(Op::Jump(NONE)));
            if let Some(fails) = fails {
                self.land(fails);
            }
        }
        self.bug("no match arm matched".into(), scrutinee.span);
        for end in ends {
            self.land(end);
        }
    }

    // Tests the local against `pat` and binds it; returns the jump a failed test takes
    fn pattern(&mut self, pat: &'a TirPat, slot: u32, span: Span) -> Option<usize> {
        let to = NONE;
        match pat {
            TirPat::Wild => None,
            TirPat::Bind(id) => {
                self.op(Op::Load(slot), span);
                let into = self.slot(*id);
                self.op(Op::Store(into), span);
                None
            }
            TirPat::Variant(id, None) => {
                Some(self.jump(Op::JumpUnlessVariant { slot, id: *id, to }))
            }
            TirPat::Variant(id, Some(inner)) if let TirPat::Bind(payload) = **inner => {
                let fails = self.jump(Op::JumpUnlessVariant { slot, id: *id, to });
                let into = self.slot(payload);
                self.op(Op::Payload { slot, into }, span);
                Some(fails)
            }
            _ => {
                let pat = self.pat(pat);
                let pat = push(&mut self.code.pats, pat);
                Some(self.jump(Op::Match { slot, pat, to }))
            }
        }
    }

    fn pat(&mut self, pat: &'a TirPat) -> Pat<'a> {
        match pat {
            TirPat::Wild => Pat::Wild,
            TirPat::Bind(id) => Pat::Bind(self.slot(*id)),
            TirPat::Variant(id, inner) => {
                Pat::Variant(*id, inner.as_ref().map(|p| Box::new(self.pat(p))))
            }
            TirPat::LitInt(n) => Pat::Int(*n),
            TirPat::LitText(t) => Pat::Text(t),
            TirPat::List(pats) => Pat::List(pats.iter().map(|p| self.pat(p)).collect()),
        }
    }
}

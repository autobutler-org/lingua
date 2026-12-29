//! Function bodies and examples: bidirectional `check` / `synth` into TIR (docs/lingua1.md,
//! Types, Effects, Value errors and exceptions). Patterns and exhaustiveness are
//! `pattern.rs`.

use super::decl::{Binding, Checker, Sig, alternatives, find_word, word_at};
use super::query::Refers;
use super::types::{self, Fault, comptime_only, contains};
use crate::ast::print::{self, op_text};
use crate::ast::quote::{self, VisitMut};
use crate::ast::{
    Arg, Arm, ArmBody, ArmKind, AssignOp, BinOp, Decl, Effect, Example, Expect, Expr, FnBody,
    HostFsOp, Pattern, Span, Stmt, TextPart, TypeExpr,
};
use crate::lex::Location;
use crate::tir::{
    CmpOp, ExampleKind, HostOp, Range, SymbolId, SymbolKind, TirArm, TirArmBody, TirBody,
    TirExample, TirExpect, TirExpr, TirFn, TirKind, TirPat, TirStmt, Type, TypeKind, prelude,
};

/// The enclosing function, and the local scopes from outermost to innermost.
#[allow(clippy::struct_excessive_bools)]
pub(super) struct FnCx {
    pub m: usize,
    /// One, except in `main`.
    pub effects: Vec<Effect>,
    pub ret: Type,
    pub scopes: Vec<Vec<(String, SymbolId)>>,
    /// Inside a function example's inputs or expected value.
    pub example: bool,
    /// A comptime context: a `const` initializer, a bound, a `comptime` operand, or a package
    /// example. A runtime local here is `L060`, and `let` or `var` is `L062`.
    pub comptime: bool,
    /// Inside a function, where `reads fs` grants `fs.read_text` and not `fs.read`.
    pub function: bool,
    /// The body of a function that returns a comptime-only type, whose parameters are the
    /// call's comptime values. Not an inner `const` there, which folds at check time.
    pub macro_body: bool,
    /// Inside a macro's spliced statement, which serves calls with different ranges: no `L082`.
    pub spliced: bool,
}

impl FnCx {
    /// A comptime root at file level in module `m`.
    pub(super) fn root(m: usize, effect: Effect) -> Self {
        FnCx {
            m,
            effects: vec![effect],
            ret: Type::Nothing,
            scopes: vec![Vec::new()],
            example: false,
            comptime: true,
            function: false,
            macro_body: false,
            spliced: false,
        }
    }

    /// A comptime context inside this one, seeing the same locals.
    pub(super) fn comptime(&self) -> Self {
        FnCx {
            m: self.m,
            effects: self.effects.clone(),
            ret: self.ret.clone(),
            scopes: self.scopes.clone(),
            example: self.example,
            comptime: true,
            function: self.function,
            macro_body: false,
            spliced: self.spliced,
        }
    }
}

pub(super) fn tx(ty: Type, span: Span, kind: TirKind) -> TirExpr {
    TirExpr {
        ty,
        range: None,
        span,
        kind,
    }
}

#[allow(clippy::unnecessary_box_returns)]
fn bx(e: TirExpr) -> Box<TirExpr> {
    Box::new(e)
}

fn stmt_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::Let { span, .. }
        | Stmt::Var { span, .. }
        | Stmt::Const { span, .. }
        | Stmt::Set { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Assert { span, .. }
        | Stmt::Fail { span, .. }
        | Stmt::If { span, .. }
        | Stmt::ForList { span, .. }
        | Stmt::ForRange { span, .. }
        | Stmt::WhileIs { span, .. }
        | Stmt::Provide { span, .. }
        | Stmt::ExprStmt { span, .. } => *span,
    }
}

// `word` where it ends `span`: the field of `base.field`
fn last_word(span: Span, word: &str) -> Span {
    let column = span.end.column.saturating_sub(word.chars().count());
    Span {
        start: Location { column, ..span.end },
        end: span.end,
    }
}

/// The value of an integer literal or unary `-` of one.
pub(super) fn literal_int(e: &Expr) -> Option<i64> {
    match e {
        Expr::IntLit(_, v) => Some(*v),
        Expr::UnaryNeg(_, inner) => match inner.as_ref() {
            Expr::IntLit(_, v) => Some(-*v),
            _ => None,
        },
        _ => None,
    }
}

fn is_arithmetic(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem
    )
}

// Flexible literals wait in arm joins and adopt across `==`
fn flexible(e: &Expr) -> bool {
    literal_int(e).is_some() || (matches!(e, Expr::Text(..)) && hole_free(e).is_some())
}

fn hole_free(e: &Expr) -> Option<String> {
    match e {
        Expr::Text(_, parts) => parts
            .iter()
            .map(|p| match p {
                TextPart::Literal(s) => Some(s.as_str()),
                TextPart::Hole(_) => None,
            })
            .collect(),
        _ => None,
    }
}

pub(super) fn effect_text(effect: &Effect) -> String {
    match effect {
        Effect::Pure => "pure".into(),
        Effect::ReadsClock => "reads clock".into(),
        Effect::ReadsNet => "reads net".into(),
        Effect::ReadsFs => "reads fs".into(),
        Effect::ReadsCatalog => "reads catalog".into(),
        Effect::WritesFs => "writes fs".into(),
        Effect::Reads(r) => format!("reads {r}"),
        Effect::Writes(r) => format!("writes {r}"),
    }
}

// Several effects inside one pair of backticks: "reads db` and `reads clock"
fn effects_text(effects: &[Effect]) -> String {
    let all: Vec<String> = effects.iter().map(effect_text).collect();
    all.join("` and `")
}

/// The prelude resource, which is one resource in every module.
pub(super) const STDIO: &str = "stdio";

// The effect lattice: pure < reads R < writes R, `fs` included; pure < reads clock. A user's
// resources are per module.
pub(super) fn may_call(from: &Effect, from_module: usize, to: &Effect, to_module: usize) -> bool {
    match (to, from) {
        (Effect::Pure, _)
        | (Effect::ReadsClock, Effect::ReadsClock)
        | (Effect::ReadsFs, Effect::ReadsFs | Effect::WritesFs)
        | (Effect::WritesFs, Effect::WritesFs) => true,
        (Effect::Reads(r), Effect::Reads(c) | Effect::Writes(c))
        | (Effect::Writes(r), Effect::Writes(c)) => {
            r == c && (from_module == to_module || r == STDIO)
        }
        _ => false,
    }
}

// What the paths from the top of a `while` body to one point have done to its variable
#[derive(Clone, Copy)]
struct Assigned {
    /// Every path has set it. An inner loop may run zero times, so its `set`s do not count.
    all: bool,
    /// Some path has set it.
    any: bool,
}

impl Assigned {
    const NO: Assigned = Assigned {
        all: false,
        any: false,
    };

    fn join(self, other: Assigned) -> Assigned {
        Assigned {
            all: self.all && other.all,
            any: self.any || other.any,
        }
    }
}

// Walks a `while` body for the `set`s of `var` (docs/lingua1.md, `while` definite assignment).
// The result is the state at the end, `None` if every path leaves the function. `first`
// collects the span and value of each plain `set` that no other `set` can come before, where
// `var` still holds what the `while` matched
fn assigned_at_end<'s>(
    stmts: &'s [Stmt],
    var: &str,
    start: Assigned,
    first: &mut Vec<(Span, &'s Expr)>,
) -> Option<Assigned> {
    let mut now = start;
    for stmt in stmts {
        match stmt {
            Stmt::Set {
                span,
                name,
                op,
                value,
            } if name == var => {
                if !now.any && *op == AssignOp::Assign {
                    first.push((*span, value));
                }
                now = Assigned {
                    all: true,
                    any: true,
                };
            }
            Stmt::Return { .. } | Stmt::Fail { .. } => return None,
            Stmt::ExprStmt {
                expr: Expr::Match(_, _, arms, ArmKind::StmtArms),
                ..
            } => {
                let mut out: Option<Assigned> = None;
                for arm in arms {
                    if let ArmBody::StmtArm(body) = &arm.body
                        && let Some(a) = assigned_at_end(body, var, now, first)
                    {
                        out = Some(out.map_or(a, |o| o.join(a)));
                    }
                }
                now = out?;
            }
            Stmt::If {
                then, otherwise, ..
            } => {
                let t = assigned_at_end(then, var, now, first);
                let e = assigned_at_end(otherwise.as_deref().unwrap_or(&[]), var, now, first);
                now = match (t, e) {
                    (Some(a), Some(b)) => a.join(b),
                    (a, b) => a.or(b)?,
                };
            }
            Stmt::ForList { body, .. }
            | Stmt::ForRange { body, .. }
            | Stmt::WhileIs { body, .. } => {
                let before = first.len();
                let end = assigned_at_end(body, var, now, first);
                let repeats = end.is_some_and(|end| end.any);
                // A `set` in an earlier iteration comes before every one in the body, and an
                // inner `while` over `var` checks its own
                if repeats || matches!(stmt, Stmt::WhileIs { name, .. } if name == var) {
                    first.truncate(before);
                }
                now.any |= repeats;
            }
            _ => {}
        }
    }
    Some(now)
}

/// What a decided `if` never runs, and what to remove.
type Dead = (&'static str, &'static str);

/// Arguments in parameter order, by the positional-call rule.
pub(super) struct Matched<'e> {
    pub args: Vec<Option<&'e Expr>>,
    /// The parameter index of each argument, in source order.
    order: Vec<usize>,
}

impl Checker<'_> {
    fn sym_ty(&self, id: SymbolId) -> Type {
        self.symbols[id as usize].ty.clone()
    }

    fn int_range(&self, ty: &Type) -> Option<Range> {
        types::range(&self.symbols, ty)
    }

    // The range an operand contributes to the type of a result: a literal's singleton, else its
    // type's. Not its exact range, which never changes a type
    fn expr_range(&self, e: &TirExpr) -> Option<Range> {
        match e.kind {
            TirKind::Int(v) => Some(Range { lo: v, hi: v }),
            _ => self.int_range(&e.ty),
        }
    }

    fn exact_range(&self, e: &TirExpr) -> Option<Range> {
        types::exact_range(&self.symbols, e)
    }

    fn local(cx: &FnCx, name: &str) -> Option<SymbolId> {
        cx.scopes
            .iter()
            .rev()
            .flat_map(|s| s.iter().rev())
            .find(|(n, _)| n == name)
            .map(|(_, id)| *id)
    }

    pub(super) fn resolve_name(&self, cx: &FnCx, name: &str) -> Option<Binding> {
        Self::local(cx, name)
            .map(Binding::Local)
            .or_else(|| self.lookup(cx.m, name))
    }

    fn visible_in(&self, cx: &FnCx) -> Vec<String> {
        let mut names: Vec<String> = cx
            .scopes
            .iter()
            .rev()
            .flat_map(|s| s.iter().rev().map(|(n, _)| n.clone()))
            .collect();
        names.extend(self.visible(cx.m));
        names
    }

    pub(super) fn unknown(&mut self, cx: &FnCx, span: Span, name: &str) {
        let help = alternatives(&self.visible_in(cx));
        self.report_help(cx.m, "L011", span, format!("unknown name `{name}`"), help);
    }

    /// Binds a local, `L013` if the name is already visible anywhere.
    pub(super) fn bind_local(
        &mut self,
        cx: &mut FnCx,
        name: &str,
        span: Span,
        ty: Type,
        mutable: bool,
    ) -> SymbolId {
        if self.resolve_name(cx, name).is_some() {
            self.report(
                cx.m,
                "L013",
                span,
                format!("`{name}` is already bound; lingua1 has no shadowing"),
            );
        }
        let id = self.push_symbol(name, SymbolKind::Local, ty, cx.m, span);
        self.symbols[id as usize].mutable = mutable;
        if let Some(scope) = cx.scopes.last_mut() {
            scope.push((name.to_owned(), id));
        }
        let ty = self.sym_ty(id);
        self.note(cx.m, span, &ty, Some(Refers::Symbol(id)));
        id
    }

    fn fresh(&mut self, cx: &FnCx, name: &str, ty: Type, span: Span) -> SymbolId {
        self.push_symbol(name, SymbolKind::Local, ty, cx.m, span)
    }

    fn mismatch(&mut self, cx: &FnCx, span: Span, want: &Type, got: &Type) {
        let summary = format!("expected `{}`, found `{}`", self.show(want), self.show(got));
        if types::is_nominal_text(&self.symbols, want) && types::is_textual(&self.symbols, got) {
            let help = format!("wrap it: `{}(...)`", self.show(want));
            self.report_help(cx.m, "L020", span, summary, help);
        } else {
            self.report(cx.m, "L020", span, summary);
        }
    }

    // ---- functions and examples

    pub(super) fn function(&mut self, m: usize, decl: &Decl) -> Option<TirFn> {
        let Decl::Function {
            span,
            name,
            ret,
            effects,
            examples,
            body,
            ..
        } = decl
        else {
            return None;
        };
        let Some(Binding::Function(id)) = self.mods[m].names.get(name).copied() else {
            return None;
        };
        let sig = self.sigs.get(&id)?.clone();
        let header = Span {
            start: span.start,
            end: ret.span().end,
        };
        let tir_examples: Vec<TirExample> = examples
            .iter()
            .filter_map(|ex| self.example(m, &sig, ex))
            .collect();
        // A function that returns a comptime-only type has a comptime body
        let comptime_body = comptime_only(&sig.ret);
        let mut cx = FnCx {
            m,
            effects: effects.clone(),
            ret: sig.ret.clone(),
            scopes: vec![
                sig.params
                    .iter()
                    .map(|(n, _)| n.clone())
                    .zip(sig.ids.iter().copied())
                    .collect(),
            ],
            example: false,
            comptime: comptime_body,
            function: true,
            macro_body: comptime_body,
            spliced: false,
        };
        let body = match body {
            FnBody::Primitive => TirBody::Primitive,
            FnBody::Statements(stmts) => {
                let (out, diverges) = self.block(&mut cx, stmts);
                if !diverges {
                    self.report(
                        m,
                        "L012",
                        header,
                        format!("`{name}` can reach `end fn` without returning"),
                    );
                }
                TirBody::Stmts(out)
            }
        };
        if self.poisoned.contains(&id) {
            return None;
        }
        Some(TirFn {
            id,
            span: header,
            effects: effects.clone(),
            params: sig.ids.clone(),
            ret: sig.ret,
            body,
            examples: tir_examples,
        })
    }

    // A function example: each parameter bound once by name, the effect's script, and the
    // expected value, all checked against the signature. `crate::eval` runs it.
    fn example(&mut self, m: usize, sig: &Sig, ex: &Example) -> Option<TirExample> {
        let mut cx = FnCx {
            m,
            effects: sig.effects.clone(),
            ret: sig.ret.clone(),
            scopes: vec![Vec::new()],
            example: true,
            comptime: false,
            function: true,
            macro_body: false,
            spliced: false,
        };
        let mut resources: Vec<(&str, &Effect)> = Vec::new();
        for effect in &sig.effects {
            let name = match effect {
                Effect::Reads(r) | Effect::Writes(r) => r,
                Effect::ReadsClock => "clock",
                Effect::ReadsFs | Effect::WritesFs => "fs",
                _ => continue,
            };
            // A redundant line, `L025`, names a resource again
            if resources.iter().all(|(n, _)| *n != name) {
                resources.push((name, effect));
            }
        }
        let mut inputs = Vec::new();
        let mut scripts = Vec::new();
        let mut seen: Vec<&str> = Vec::new();
        let mut ok = true;
        for bind in &ex.bindings {
            let span = word_at(bind.span, bind.name.chars().count());
            if seen.contains(&bind.name.as_str()) {
                self.report(
                    m,
                    "L017",
                    span,
                    format!("`{}` is bound twice in this example", bind.name),
                );
                continue;
            }
            seen.push(&bind.name);
            if let Some(i) = sig.params.iter().position(|(n, _)| *n == bind.name) {
                self.note(m, span, &sig.params[i].1, Some(Refers::Symbol(sig.ids[i])));
                match self.check(&mut cx, &bind.value, &sig.params[i].1) {
                    Some(e) => inputs.push((sig.ids[i], e)),
                    None => ok = false,
                }
            } else if let Some((_, effect)) = resources.iter().find(|(n, _)| *n == bind.name) {
                match self.script(&mut cx, effect, &bind.value) {
                    Some(e) => scripts.push(((*effect).clone(), e)),
                    None => ok = false,
                }
            } else {
                let mut names: Vec<String> = sig.params.iter().map(|(n, _)| n.clone()).collect();
                names.extend(resources.iter().map(|(n, _)| (*n).to_owned()));
                let summary = format!(
                    "`{}` is not a parameter or the effect's resource",
                    bind.name
                );
                self.report_help(m, "L045", span, summary, alternatives(&names));
            }
        }
        let label_span = word_at(ex.span, "example".len());
        for (name, _) in &sig.params {
            if !seen.contains(&name.as_str()) {
                let summary = format!("example \"{}\" does not bind `{name}`", ex.label);
                self.report(m, "L044", label_span, summary);
                ok = false;
            }
        }
        for (r, _) in &resources {
            if !seen.contains(r) {
                let summary = format!(
                    "example \"{}\" does not bind the script for `{r}`",
                    ex.label
                );
                self.report(m, "L044", label_span, summary);
                ok = false;
            }
        }
        let expect = match &ex.expect {
            Expect::Value(e) => TirExpect::Value(self.check(&mut cx, e, &sig.ret)?),
            Expect::Exception { message } => TirExpect::Exception {
                message: message.clone(),
            },
        };
        ok.then(|| TirExample {
            label: ex.label.clone(),
            span: ex.span,
            kind: ExampleKind::Function,
            inputs,
            scripts,
            body: Vec::new(),
            expect,
        })
    }

    // `stdio`'s script is a model of the host: `Text`, or a `StdioScript` when it may write. So is
    // `fs`'s: `List<TextFile>`, or an `FsScript`. Any other is `List<Return>`; an element that
    // checks as `S` of `Result<S, E>` is wrapped in `Ok`
    fn script(&mut self, cx: &mut FnCx, effect: &Effect, value: &Expr) -> Option<TirExpr> {
        let ret = match effect {
            Effect::ReadsClock => Type::Int,
            Effect::ReadsFs => {
                let files = Type::List(Box::new(Type::Nominal(prelude::TEXT_FILE)));
                return self.check(cx, value, &files);
            }
            Effect::WritesFs => {
                return self.check(cx, value, &Type::Nominal(prelude::FS_SCRIPT));
            }
            Effect::Reads(r) if r == STDIO => return self.check(cx, value, &Type::Text),
            Effect::Writes(r) if r == STDIO => {
                return self.check(cx, value, &Type::Nominal(prelude::STDIO_SCRIPT));
            }
            _ => self
                .resource_ops
                .values()
                .find(|op| {
                    self.sigs.get(op).is_some_and(|s| {
                        s.module == cx.m && matches!((s.effects.as_slice(), effect), ([Effect::Reads(a) | Effect::Writes(a)], Effect::Reads(b) | Effect::Writes(b)) if a == b)
                    })
                })
                .map(|op| self.sigs[op].ret.clone())?,
        };
        let list = Type::List(Box::new(ret.clone()));
        let Expr::ListLit(span, items, _) = value else {
            return self.check(cx, value, &list);
        };
        let mut out = Vec::new();
        for item in items {
            if let Type::Result(ok, _) = &ret {
                let mark = self.diags.len();
                if let Some(e) = self.check(cx, item, ok) {
                    let span = e.span;
                    out.push(tx(
                        ret.clone(),
                        span,
                        TirKind::Variant(prelude::OK, Some(bx(e))),
                    ));
                    continue;
                }
                self.diags.truncate(mark);
            }
            out.push(self.check(cx, item, &ret)?);
        }
        Some(tx(list, *span, TirKind::List(out)))
    }

    // ---- statements

    pub(super) fn block(&mut self, cx: &mut FnCx, stmts: &[Stmt]) -> (Vec<TirStmt>, bool) {
        cx.scopes.push(Vec::new());
        let mut out = Vec::new();
        let mut dead = false;
        let mut reported = false;
        for (i, stmt) in stmts.iter().enumerate() {
            if dead && !reported {
                self.report(
                    cx.m,
                    "L018",
                    stmt_span(stmt),
                    "unreachable statement".into(),
                );
                reported = true;
            }
            let (lowered, diverges) = self.stmt(cx, stmt, i + 1 < stmts.len());
            out.extend(lowered);
            dead |= diverges;
        }
        cx.scopes.pop();
        (out, dead)
    }

    fn message(&mut self, cx: &FnCx, e: &Expr, what: &str) -> Option<String> {
        let text = hole_free(e);
        if text.is_none() {
            self.report(
                cx.m,
                "L068",
                e.span(),
                format!("{what} must be a string literal without holes"),
            );
        }
        text
    }

    fn bool_cond(
        &mut self,
        cx: &mut FnCx,
        e: &Expr,
        code: &'static str,
        what: &str,
    ) -> Option<TirExpr> {
        let c = self.synth(cx, e)?;
        if c.ty == Type::Bool {
            Some(c)
        } else {
            let shown = self.show(&c.ty);
            self.report(
                cx.m,
                code,
                e.span(),
                format!("{what} needs a `Bool`, not `{shown}`; lingua1 has no truthiness"),
            );
            None
        }
    }

    // `L082` if the exact ranges decide `cond` and leave written statements that cannot run
    fn dead_branch(&mut self, cx: &FnCx, cond: &Expr, tir: &TirExpr, dead: [Option<Dead>; 2]) {
        // Only a comparison written here: a spliced one serves calls with different ranges
        let (Expr::Binary(span, _, left, right), TirKind::Cmp(op, a, b)) = (cond, &tir.kind) else {
            return;
        };
        let (Some(ra), Some(rb)) = (self.exact_range(a), self.exact_range(b)) else {
            return;
        };
        let Some(always) = types::decided(*op, ra, rb) else {
            return;
        };
        let Some((dead, remove)) = dead[usize::from(always)] else {
            return;
        };
        let shown = print::expr(cond);
        let summary = format!("`{shown}` is always {always}, so {dead}");
        self.never_runs(
            cx,
            *span,
            summary,
            [(left, ra), (right, rb)],
            [remove, "the check"],
        );
    }

    // Reports `L082` with the range of each operand, unless constants alone decided it
    fn never_runs(
        &mut self,
        cx: &FnCx,
        span: Span,
        summary: String,
        operands: [(&Expr, Range); 2],
        [remove, needed]: [&str; 2],
    ) {
        if cx.spliced || self.configuration(cx, operands.map(|(e, _)| e)) {
            return;
        }
        let ranges: Vec<String> = operands
            .iter()
            .filter(|(e, _)| literal_int(e).is_none())
            .map(|(e, r)| format!("`{}` is {}", print::expr(e), types::range_text(*r)))
            .collect();
        let help = if ranges.is_empty() {
            format!("remove {remove}")
        } else {
            let ranges = ranges.join(" and ");
            format!("{ranges}; remove {remove}, or widen the type if {needed} is needed")
        };
        self.report_help(cx.m, "L082", span, summary, help);
    }

    // Whether `exprs` mention a `const` and nothing known only at run time
    fn configuration(&self, cx: &FnCx, exprs: [&Expr; 2]) -> bool {
        struct Names<'c, 'a> {
            checker: &'c Checker<'a>,
            cx: &'c FnCx,
            comptime: bool,
            constant: bool,
            runtime: bool,
        }
        impl VisitMut for Names<'_, '_> {
            fn expr(&mut self, e: &mut Expr) -> bool {
                match e {
                    Expr::Comptime(_, inner) => {
                        let outer = std::mem::replace(&mut self.comptime, true);
                        quote::expr_mut(self, inner);
                        self.comptime = outer;
                        true
                    }
                    Expr::ClockNow(_) | Expr::HostFs(..) => {
                        self.runtime = true;
                        false
                    }
                    _ => false,
                }
            }

            fn name(&mut self, name: &mut String, _: Span) {
                match self.checker.resolve_name(self.cx, name) {
                    Some(Binding::Const(_)) => self.constant = true,
                    Some(Binding::Local(id)) if self.checker.consts.contains_key(&id) => {
                        self.constant = true;
                    }
                    Some(Binding::Local(_)) => self.runtime = true,
                    // A call, which folds only under `comptime`
                    Some(Binding::Function(_) | Binding::Resource(_)) => {
                        self.runtime |= !self.comptime;
                    }
                    _ => {}
                }
            }
        }
        let mut names = Names {
            checker: self,
            cx,
            comptime: false,
            constant: false,
            runtime: false,
        };
        for e in exprs {
            quote::expr_mut(&mut names, &mut e.clone());
        }
        names.constant && !names.runtime
    }

    /// Checks one statement; `follows` is whether another comes after it in its block. The
    /// flag returned is whether it diverges.
    #[allow(clippy::too_many_lines)]
    pub(super) fn stmt(
        &mut self,
        cx: &mut FnCx,
        stmt: &Stmt,
        follows: bool,
    ) -> (Option<TirStmt>, bool) {
        let m = cx.m;
        match stmt {
            Stmt::Let {
                span,
                name,
                ty: annotation,
                init,
            }
            | Stmt::Var {
                span,
                name,
                ty: annotation,
                init,
            } => {
                let mutable = matches!(stmt, Stmt::Var { .. });
                if cx.comptime {
                    let keyword = if mutable { "var" } else { "let" };
                    self.report_help(
                        m,
                        "L062",
                        word_at(*span, keyword.len()),
                        format!("`{keyword}` in a comptime context"),
                        "bind it with `const`".into(),
                    );
                }
                let value = match annotation {
                    Some(ty) => self
                        .resolve_type(m, ty)
                        .filter(|t| cx.comptime || self.runtime_type(m, t, ty.span()))
                        .and_then(|t| self.check(cx, init, &t).map(|e| (e, t))),
                    None => self.synth(cx, init).map(|e| {
                        let t = e.ty.clone();
                        (e, t)
                    }),
                };
                let keyword = if mutable { "var" } else { "let" };
                let at = Span {
                    start: Location {
                        line: span.start.line,
                        column: span.start.column + keyword.len(),
                    },
                    end: span.end,
                };
                let name_span = find_word(self.source(m), at, name);
                let ty = value.as_ref().map_or(Type::Nothing, |(_, t)| t.clone());
                let id = self.bind_local(cx, name, name_span, ty, mutable);
                if cx.comptime {
                    // `L062` above already explains every use
                    self.poisoned.insert(id);
                    return (None, false);
                }
                if let Some((e, _)) = value {
                    // An annotation or a `var` resets the range to the type's
                    if annotation.is_none() && !mutable {
                        self.symbols[id as usize].range = self.exact_range(&e);
                    }
                    (Some(TirStmt::Let(id, e)), false)
                } else {
                    self.poisoned.insert(id);
                    (None, false)
                }
            }
            Stmt::Const {
                span,
                name,
                ty,
                init,
            } => {
                self.inner_const(cx, *span, name, ty.as_ref(), init);
                (None, false)
            }
            Stmt::Set {
                span,
                name,
                op,
                value,
            } => {
                let name_span = find_word(self.source(m), *span, name);
                let id = match self.resolve_name(cx, name) {
                    Some(Binding::Local(id)) if self.symbols[id as usize].mutable => id,
                    Some(Binding::Poison) => return (None, false),
                    Some(_) => {
                        self.report(
                            m,
                            "L014",
                            name_span,
                            format!("`set` needs a `var`; `{name}` is not one"),
                        );
                        return (None, false);
                    }
                    None => {
                        self.unknown(cx, name_span, name);
                        return (None, false);
                    }
                };
                self.note(m, name_span, &self.sym_ty(id), Some(Refers::Symbol(id)));
                if self.is_poisoned(id) {
                    let _ = self.synth(cx, value);
                    return (None, false);
                }
                let ty = self.sym_ty(id);
                let e = match op {
                    AssignOp::Assign => self.check(cx, value, &ty),
                    AssignOp::AddAssign => self.add_assign(cx, *span, id, &ty, value),
                };
                (e.map(|e| TirStmt::Set(id, e)), false)
            }
            Stmt::Return { span, .. } if cx.comptime && !comptime_only(&cx.ret) => {
                let summary = "`return` in a package example or a package `comptime` block: there is no function to return from";
                self.report(m, "L012", word_at(*span, "return".len()), summary.into());
                (None, true)
            }
            Stmt::Return { value, .. } => {
                let ret = cx.ret.clone();
                (self.check(cx, value, &ret).map(TirStmt::Return), true)
            }
            Stmt::Assert {
                span,
                cond,
                message,
            } => {
                let c = self.bool_cond(cx, cond, "L020", "`assert`");
                let msg = self.message(cx, message, "an `assert` message");
                let out = c.zip(msg).map(|(cond, message)| TirStmt::Assert {
                    cond,
                    message,
                    span: word_at(*span, "assert".len()),
                });
                (out, false)
            }
            Stmt::Fail { span, message } => {
                let msg = self.message(cx, message, "a `fail` message");
                let out = msg.map(|message| TirStmt::Fail {
                    message,
                    span: word_at(*span, "fail".len()),
                });
                (out, true)
            }
            Stmt::If {
                span,
                cond,
                then,
                otherwise,
            } => {
                let c = self.bool_cond(cx, cond, "L027", "`if`");
                let (then_tir, a) = self.block(cx, then);
                let (else_tir, b) = match otherwise {
                    Some(stmts) => self.block(cx, stmts),
                    None => (Vec::new(), false),
                };
                if let Some(c) = &c {
                    let if_false =
                        (!then.is_empty()).then_some(("this block never runs", "the block"));
                    let if_true = if otherwise.as_ref().is_some_and(|o| !o.is_empty()) {
                        Some(("its `else` never runs", "the `else`"))
                    } else {
                        (a && follows).then_some((
                            "the statements after this `if` never run",
                            "those statements",
                        ))
                    };
                    self.dead_branch(cx, cond, c, [if_false, if_true]);
                }
                let span = word_at(*span, "if".len());
                (c.map(|c| TirStmt::If(c, then_tir, else_tir, span)), a && b)
            }
            Stmt::ForList {
                span,
                name,
                iter,
                body,
            } => {
                let list = self.synth(cx, iter);
                let elem = match list.as_ref().map(|l| l.ty.clone()) {
                    Some(Type::List(t)) => Some(*t),
                    Some(other) => {
                        let shown = self.show(&other);
                        self.report(
                            m,
                            "L020",
                            iter.span(),
                            format!("`for ... in` needs a `List`, not `{shown}`"),
                        );
                        None
                    }
                    None => None,
                };
                cx.scopes.push(Vec::new());
                let name_span = find_word(self.source(m), *span, name);
                let id = self.bind_local(
                    cx,
                    name,
                    name_span,
                    elem.clone().unwrap_or(Type::Nothing),
                    false,
                );
                if elem.is_none() {
                    self.poisoned.insert(id);
                }
                let (body, _) = self.block(cx, body);
                cx.scopes.pop();
                (
                    list.filter(|_| elem.is_some())
                        .map(|l| TirStmt::ForList(id, l, body)),
                    false,
                )
            }
            Stmt::ForRange {
                span,
                name,
                low,
                high,
                body,
            } => {
                let lo = self.synth(cx, low);
                let hi = self.synth(cx, high);
                let mut ok = lo.is_some() && hi.is_some();
                for e in [&lo, &hi].into_iter().flatten() {
                    if !types::is_int(&self.symbols, &e.ty) {
                        let shown = self.show(&e.ty);
                        self.report(
                            m,
                            "L020",
                            e.span,
                            format!("a `for` range needs integer bounds, not `{shown}`"),
                        );
                        ok = false;
                    }
                }
                let ty = match (literal_int(low), literal_int(high)) {
                    (Some(l), Some(u)) if l < u => types::of_range(Range { lo: l, hi: u - 1 }),
                    (Some(l), _) if l >= 0 => types::of_range(Range {
                        lo: l,
                        hi: i64::MAX,
                    }),
                    _ => Type::Int,
                };
                let ranges = [&lo, &hi].map(|e| e.as_ref().and_then(|e| self.exact_range(e)));
                cx.scopes.push(Vec::new());
                let name_span = find_word(self.source(m), *span, name);
                let id = self.bind_local(cx, name, name_span, ty, false);
                if let [Some(low), Some(high)] = ranges {
                    self.symbols[id as usize].range = types::binder(low, high);
                }
                if let ([Some(l), Some(h)], false) = (ranges, body.is_empty())
                    && types::binder(l, h).is_none()
                {
                    let shown = format!("{} until {}", print::expr(low), print::expr(high));
                    let summary = format!("`{shown}` is always empty, so this block never runs");
                    let range = Span {
                        start: low.span().start,
                        end: high.span().end,
                    };
                    self.never_runs(cx, range, summary, [(low, l), (high, h)], ["the loop"; 2]);
                }
                let (body, _) = self.block(cx, body);
                cx.scopes.pop();
                let out = lo
                    .zip(hi)
                    .filter(|_| ok)
                    .map(|(lo, hi)| TirStmt::ForRange(id, lo, hi, body));
                (out, false)
            }
            Stmt::WhileIs {
                span,
                name,
                pattern,
                body,
            } => (self.while_is(cx, *span, name, pattern, body), false),
            Stmt::Provide { span, .. } => {
                self.report(
                    m,
                    "L067",
                    *span,
                    "`provide` is legal only in a package `comptime` block".into(),
                );
                (None, false)
            }
            Stmt::ExprStmt { span, expr } => {
                if let Some((id, call)) = self.macro_call(cx, expr) {
                    return self
                        .splice_stmt(cx, expr, id, call)
                        .unwrap_or((None, false));
                }
                if let Expr::Match(mspan, scrutinee, arms, ArmKind::StmtArms) = expr {
                    return self.stmt_match(cx, *mspan, scrutinee, arms);
                }
                let Some(e) = self.synth(cx, expr) else {
                    return (None, false);
                };
                if e.ty != Type::Nothing {
                    let shown = self.show(&e.ty);
                    self.report_help(
                        m,
                        "L029",
                        *span,
                        format!("an expression statement must have type `Nothing`, not `{shown}`"),
                        "bind the value with `let`, or remove the statement".into(),
                    );
                    return (None, false);
                }
                (Some(TirStmt::Expr(e)), false)
            }
        }
    }

    // `set x += e` checks `x + e` against `x`'s type
    fn add_assign(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        id: SymbolId,
        ty: &Type,
        value: &Expr,
    ) -> Option<TirExpr> {
        if !types::is_int(&self.symbols, ty) {
            let shown = self.show(ty);
            self.report(
                cx.m,
                "L035",
                span,
                format!("`+=` needs an integer `var`, not `{shown}`"),
            );
            return None;
        }
        let right = self.synth(cx, value)?;
        if !types::is_int(&self.symbols, &right.ty) {
            let shown = self.show(&right.ty);
            self.report(
                cx.m,
                "L034",
                value.span(),
                format!("`+` needs integer operands, not `{shown}`"),
            );
            return None;
        }
        let left = tx(ty.clone(), span, TirKind::Local(id));
        let result = types::arith(
            BinOp::Add,
            self.expr_range(&left)?,
            self.expr_range(&right)?,
        );
        let range = self.surviving(cx.m, BinOp::Add, &left, &right, value.span())?;
        let sum = TirExpr {
            range: Some(range),
            ..tx(result, value.span(), TirKind::Add(bx(left), bx(right)))
        };
        self.coerce(cx, sum, ty, value.span(), Some(false))
    }

    #[allow(clippy::too_many_lines)]
    fn while_is(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        name: &str,
        pattern: &Pattern,
        body: &[Stmt],
    ) -> Option<TirStmt> {
        let m = cx.m;
        let name_span = find_word(
            self.source(m),
            Span {
                start: Location {
                    line: span.start.line,
                    column: span.start.column + 5,
                },
                end: span.end,
            },
            name,
        );
        let id = match self.resolve_name(cx, name) {
            Some(Binding::Local(id)) if self.symbols[id as usize].mutable => Some(id),
            Some(Binding::Poison) => None,
            Some(_) => {
                self.report(
                    m,
                    "L014",
                    name_span,
                    format!("`while {name} is ...` needs a `var`; `{name}` is not one"),
                );
                None
            }
            None => {
                self.unknown(cx, name_span, name);
                None
            }
        }
        .filter(|id| {
            self.note(m, name_span, &self.sym_ty(*id), Some(Refers::Symbol(*id)));
            !self.is_poisoned(*id)
        });
        let ty = id.map(|id| self.sym_ty(id));
        let variants = ty.as_ref().and_then(|t| self.sum_variants(t));
        if let (Some(t), None) = (&ty, &variants) {
            let shown = self.show(t);
            self.report(
                m,
                "L020",
                name_span,
                format!("`while ... is` needs a closed sum, not `{shown}`"),
            );
        }
        let (vname, vspan, inner) = match pattern {
            Pattern::Bind(s, n) => (n.clone(), *s, None),
            Pattern::VariantPat(s, n, p) => (n.clone(), *s, p.as_deref()),
            Pattern::OkPat(s, p) => ("Ok".to_owned(), *s, Some(p.as_ref())),
            Pattern::ErrPat(s, p) => ("Err".to_owned(), *s, Some(p.as_ref())),
            other => {
                self.report(
                    m,
                    "L020",
                    super::pattern::span_of(other),
                    "`while ... is` needs a variant pattern".into(),
                );
                (String::new(), span, None)
            }
        };
        let found = variants.as_ref().and_then(|vs| {
            vs.iter()
                .find(|(v, _)| self.symbols[*v as usize].name == vname)
                .cloned()
        });
        if variants.is_some() && found.is_none() && !vname.is_empty() {
            let shown = ty.as_ref().map_or_default(|t| self.show(t));
            let names: Vec<String> = variants
                .iter()
                .flatten()
                .map(|(v, _)| self.symbols[*v as usize].name.clone())
                .collect();
            self.report_help(
                m,
                "L020",
                vspan,
                format!("`{vname}` is not a variant of `{shown}`"),
                alternatives(&names),
            );
        }
        cx.scopes.push(Vec::new());
        let mut payload = None;
        let mut ok = found.is_some();
        if let Some((_, payload_ty)) = &found {
            match (payload_ty, inner) {
                (None, None) | (Some(_), Some(Pattern::Wild(_))) => {}
                (None, Some(_)) => {
                    self.report(
                        m,
                        "L020",
                        vspan,
                        format!("`{vname}` has no payload; write it bare"),
                    );
                    ok = false;
                }
                (Some(_), None) => {
                    self.report(
                        m,
                        "L028",
                        vspan,
                        format!("`{vname}` has a payload; write `{vname}(name)` or `{vname}(_)`"),
                    );
                    ok = false;
                }
                (Some(t), Some(Pattern::Bind(s, n))) => {
                    payload = Some(self.bind_local(cx, n, *s, t.clone(), false));
                }
                (Some(_), Some(other)) => {
                    self.not_yet(
                        m,
                        super::pattern::span_of(other),
                        "a nested pattern in `while ... is`",
                    );
                    ok = false;
                }
            }
        }
        let (body_tir, _) = self.block(cx, body);
        cx.scopes.pop();
        let mut first = Vec::new();
        let end = assigned_at_end(body, name, Assigned::NO, &mut first);
        if end.is_some_and(|end| !end.all) {
            self.report(
                m,
                "L030",
                word_at(span, "while".len()),
                format!(
                    "a path through this `while` returns to the condition without `set {name}`"
                ),
            );
        }
        let (id, (variant, _)) = (id?, found?);
        if ok {
            // As source, the pattern is also the expression for the value it matched, except
            // that no expression is spelled `V(_)`
            let held = print::pattern(pattern);
            for (at, value) in first {
                let value = print::expr(value);
                if value == name || value == held {
                    self.report_help(
                        m,
                        "L083",
                        at,
                        format!("`set {name} = {value}` changes nothing: `{name}` is already `{held}` here"),
                        "carry the loop's progress in the variant, or use `for ... until` with an early `return`".into(),
                    );
                }
            }
        }
        ok.then_some(TirStmt::WhileIs {
            span,
            scrutinee: id,
            variant,
            payload,
            body: body_tir,
        })
    }

    // ---- matches

    fn stmt_match(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        scrutinee: &Expr,
        arms: &[Arm],
    ) -> (Option<TirStmt>, bool) {
        let s = self.synth(cx, scrutinee);
        let mut all_diverge = true;
        let mut out = Vec::new();
        let mut pats = Vec::new();
        let mut ok = s.is_some();
        for arm in arms {
            cx.scopes.push(Vec::new());
            let pat = s
                .as_ref()
                .and_then(|s| self.pattern(cx, &arm.pattern, &s.ty.clone()));
            let ArmBody::StmtArm(stmts) = &arm.body else {
                cx.scopes.pop();
                continue;
            };
            let (body, diverges) = self.block(cx, stmts);
            cx.scopes.pop();
            all_diverge &= diverges;
            if !diverges {
                self.report(
                    cx.m,
                    "L012",
                    super::pattern::span_of(&arm.pattern),
                    "this arm can fall off the `match` without returning".into(),
                );
            }
            match pat {
                Some(pat) => {
                    pats.push((super::pattern::span_of(&arm.pattern), arm.span, pat.clone()));
                    out.push(TirArm {
                        span: arm.span,
                        pat,
                        body: TirArmBody::Stmts(body),
                    });
                }
                None => ok = false,
            }
        }
        let Some(s) = s else {
            return (None, all_diverge);
        };
        if ok {
            self.exhaustive(cx.m, span, &s.ty, &pats);
        }
        (ok.then_some(TirStmt::Match(s, out)), all_diverge)
    }

    fn match_expr(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        scrutinee: &Expr,
        arms: &[Arm],
        expected: Option<&Type>,
    ) -> Option<TirExpr> {
        let s = self.synth(cx, scrutinee);
        let mut pats = Vec::new();
        let mut bodies: Vec<(Option<TirPat>, Span, Result<TirExpr, &Expr>)> = Vec::new();
        let mut ok = s.is_some();
        for arm in arms {
            cx.scopes.push(Vec::new());
            let pat = s
                .as_ref()
                .and_then(|s| self.pattern(cx, &arm.pattern, &s.ty.clone()));
            if let Some(p) = &pat {
                pats.push((super::pattern::span_of(&arm.pattern), arm.span, p.clone()));
            } else {
                ok = false;
            }
            let ArmBody::ExprArm(e) = &arm.body else {
                cx.scopes.pop();
                continue;
            };
            let body = match expected {
                Some(t) => self.check(cx, e, t).ok_or(e),
                None if flexible(e) => Err(e),
                None => self.synth(cx, e).ok_or(e),
            };
            cx.scopes.pop();
            bodies.push((pat, arm.span, body));
        }
        // Arm join: non-literal arms agree on T; waiting literals then check against T
        let joined = if let Some(t) = expected {
            Some(t.clone())
        } else {
            let mut t: Option<Type> = None;
            for (_, _, body) in &bodies {
                if let Ok(e) = body {
                    match &t {
                        None => t = Some(e.ty.clone()),
                        Some(prev) if *prev != e.ty => {
                            let summary = format!(
                                "match arms have different types: `{}` and `{}`",
                                self.show(prev),
                                self.show(&e.ty)
                            );
                            self.report(cx.m, "L020", e.span, summary);
                            ok = false;
                        }
                        Some(_) => {}
                    }
                }
            }
            let waiting: Vec<&Expr> = bodies
                .iter()
                .filter_map(|(_, _, b)| b.as_ref().err().copied())
                .filter(|e| flexible(e))
                .collect();
            match t {
                Some(t) => Some(t),
                None if waiting.iter().all(|e| literal_int(e).is_some()) => Some(Type::Int),
                None if waiting.iter().all(|e| matches!(e, Expr::Text(..))) => Some(Type::Text),
                None => {
                    self.report(
                        cx.m,
                        "L020",
                        span,
                        "match arms mix integer and text literals".into(),
                    );
                    None
                }
            }
        };
        let t = joined?;
        let mut arms_out = Vec::new();
        for (pat, arm_span, body) in bodies {
            let e = match body {
                Ok(e) => Some(e),
                Err(e) if expected.is_none() && flexible(e) => self.check(cx, e, &t),
                Err(_) => None,
            };
            match (pat, e) {
                (Some(pat), Some(e)) => arms_out.push(TirArm {
                    span: arm_span,
                    pat,
                    body: TirArmBody::Expr(e),
                }),
                _ => ok = false,
            }
        }
        let s = s?;
        if ok {
            self.exhaustive(cx.m, span, &s.ty, &pats);
        }
        ok.then(|| tx(t, span, TirKind::Match(bx(s), arms_out)))
    }

    // ---- expressions

    /// `check(e, T)`.
    pub(super) fn check(&mut self, cx: &mut FnCx, e: &Expr, t: &Type) -> Option<TirExpr> {
        let out = self.check_expr(cx, e, t)?;
        self.note(cx.m, e.span(), &out.ty, None);
        Some(out)
    }

    #[allow(clippy::too_many_lines)]
    fn check_expr(&mut self, cx: &mut FnCx, e: &Expr, t: &Type) -> Option<TirExpr> {
        if let Some((id, call)) = self.macro_call(cx, e) {
            return self.splice_expr(cx, e, id, call, Some(t));
        }
        if let Some(v) = literal_int(e) {
            return self.literal(cx, e.span(), v, t);
        }
        match e {
            Expr::Text(span, parts) => {
                if types::is_textual(&self.symbols, t) {
                    self.text(cx, *span, parts, t.clone())
                } else {
                    let shown = self.show(t);
                    let hint = if *t == Type::TypeExprAst {
                        "; write the type itself, as in `payload: Cents`"
                    } else {
                        ""
                    };
                    self.report(
                        cx.m,
                        "L020",
                        *span,
                        format!("expected `{shown}`, found a string literal{hint}"),
                    );
                    None
                }
            }
            // Where a type belongs, an unknown name is an unknown type
            Expr::Name(span, name)
                if *t == Type::TypeExprAst && self.resolve_name(cx, name).is_none() =>
            {
                self.type_name(cx.m, *span, name);
                None
            }
            Expr::ListLit(span, items, _) => match t {
                Type::List(elem) => {
                    let items: Option<Vec<TirExpr>> = items
                        .iter()
                        .map(|i| self.check(cx, i, elem))
                        .collect::<Vec<_>>()
                        .into_iter()
                        .collect();
                    Some(tx(t.clone(), *span, TirKind::List(items?)))
                }
                _ if items.is_empty() => {
                    let shown = self.show(t);
                    self.report(
                        cx.m,
                        "L020",
                        *span,
                        format!("expected `{shown}`, found `[]`"),
                    );
                    None
                }
                _ => {
                    let s = self.synth(cx, e)?;
                    self.coerce(cx, s, t, e.span(), None)
                }
            },
            Expr::Call(span, callee, args, _) if matches!(callee.as_ref(), Expr::Name(_, n) if n == "Ok" || n == "Err") =>
            {
                let Expr::Name(_, n) = callee.as_ref() else {
                    return None;
                };
                let Type::Result(okt, errt) = t else {
                    let shown = self.show(t);
                    self.report(
                        cx.m,
                        "L020",
                        *span,
                        format!("expected `{shown}`, found `{n}(...)`"),
                    );
                    return None;
                };
                let (variant, payload) = if n == "Ok" {
                    (prelude::OK, okt)
                } else {
                    (prelude::ERR, errt)
                };
                let arg = self.payload_arg(cx, *span, n, args)?;
                let arg = self.check(cx, arg, payload)?;
                Some(tx(
                    t.clone(),
                    *span,
                    TirKind::Variant(variant, Some(bx(arg))),
                ))
            }
            Expr::Match(span, scrutinee, arms, ArmKind::ExprArms) => {
                self.match_expr(cx, *span, scrutinee, arms, Some(t))
            }
            Expr::Comptime(_, inner) if cx.comptime || cx.example => self.check(cx, inner, t),
            Expr::Comptime(_, inner) => {
                let root = self.check(&mut cx.comptime(), inner, t)?;
                self.fold_operand(cx.m, &root)
            }
            _ => {
                let s = self.synth(cx, e)?;
                let adoption = match e {
                    Expr::Binary(_, op, ..) if is_arithmetic(*op) => Some(false),
                    Expr::UnaryNeg(..) => Some(false),
                    Expr::Call(_, callee, ..) if matches!(callee.as_ref(), Expr::Name(_, n) if matches!(self.lookup(cx.m, n), Some(Binding::PreludeFn(prelude::MAX | prelude::MIN | prelude::ABS)))) => {
                        Some(false)
                    }
                    Expr::IntIn(..) | Expr::IntAtLeast(..) => Some(true),
                    Expr::OrReturn(_, inner, _)
                        if matches!(inner.as_ref(), Expr::IntIn(..) | Expr::IntAtLeast(..)) =>
                    {
                        Some(true)
                    }
                    _ => None,
                };
                self.coerce(cx, s, t, e.span(), adoption)
            }
        }
    }

    /// A synthesized `s` against expected `t`: identity, elimination, then adoption for the
    /// forms that allow it (`Some(equal_ranges)`), else `L023` or `L020`. The exact range of `s`
    /// decides, not the range of its type.
    fn coerce(
        &mut self,
        cx: &FnCx,
        mut s: TirExpr,
        t: &Type,
        span: Span,
        adoption: Option<bool>,
    ) -> Option<TirExpr> {
        if types::subtype(&self.symbols, &s.ty, t) {
            return Some(s);
        }
        if let (Some(own), Some(rs), Some(rt)) = (
            self.int_range(&s.ty),
            self.exact_range(&s),
            self.int_range(t),
        ) {
            if matches!(t, Type::Bound { .. }) && contains(rt, rs) {
                return Some(s);
            }
            if adoption.is_some_and(|equal| if equal { rs == rt } else { contains(rt, rs) }) {
                s.ty = t.clone();
                return Some(s);
            }
            let exact = if rs == own {
                String::new()
            } else {
                format!(" ({} through {})", rs.lo, rs.hi)
            };
            let summary = format!(
                "implicit narrowing from `{}`{exact} to `{}`",
                self.show(&s.ty),
                self.show(t)
            );
            self.report_help(cx.m, "L023", span, summary, "legal forms: a literal, `int_at_least` / `int_in`, or `max` / `min` / `abs` / `+` / binary or unary `-` / `*` / `/` / `%` whose exact range already fits".into());
            return None;
        }
        self.mismatch(cx, span, t, &s.ty);
        None
    }

    fn literal(&mut self, cx: &FnCx, span: Span, v: i64, t: &Type) -> Option<TirExpr> {
        match self.int_range(t) {
            Some(r) if contains(r, Range { lo: v, hi: v }) => {
                Some(tx(t.clone(), span, TirKind::Int(v)))
            }
            Some(r) => {
                let summary = format!(
                    "`{v}` is outside `{}` ({} through {})",
                    self.show(t),
                    r.lo,
                    r.hi
                );
                self.report(cx.m, "L024", span, summary);
                None
            }
            None => {
                let shown = self.show(t);
                self.report(
                    cx.m,
                    "L020",
                    span,
                    format!("expected `{shown}`, found an integer literal"),
                );
                None
            }
        }
    }

    fn text(&mut self, cx: &mut FnCx, span: Span, parts: &[TextPart], ty: Type) -> Option<TirExpr> {
        if parts.iter().all(|p| matches!(p, TextPart::Literal(_))) {
            let text: String = parts
                .iter()
                .map(|p| match p {
                    TextPart::Literal(s) => s.as_str(),
                    TextPart::Hole(_) => "",
                })
                .collect();
            return Some(tx(ty, span, TirKind::Text(text)));
        }
        let mut out = Vec::new();
        let mut ok = true;
        for part in parts {
            match part {
                TextPart::Literal(s) if s.is_empty() => {}
                TextPart::Literal(s) => out.push(tx(Type::Text, span, TirKind::Text(s.clone()))),
                TextPart::Hole(e) => match self.synth(cx, e) {
                    Some(h)
                        if types::is_int(&self.symbols, &h.ty)
                            || types::is_textual(&self.symbols, &h.ty) =>
                    {
                        out.push(h);
                    }
                    Some(h) => {
                        let shown = self.show(&h.ty);
                        self.report(
                            cx.m,
                            "L022",
                            e.span(),
                            format!("`{shown}` has no `Text` conversion for an interpolation hole"),
                        );
                        ok = false;
                    }
                    None => ok = false,
                },
            }
        }
        ok.then(|| tx(ty, span, TirKind::Concat(out)))
    }

    /// `synth(e)`.
    pub(super) fn synth(&mut self, cx: &mut FnCx, e: &Expr) -> Option<TirExpr> {
        let out = self.synth_expr(cx, e)?;
        self.note(cx.m, e.span(), &out.ty, None);
        Some(out)
    }

    #[allow(clippy::too_many_lines)]
    fn synth_expr(&mut self, cx: &mut FnCx, e: &Expr) -> Option<TirExpr> {
        let m = cx.m;
        if let Some((id, call)) = self.macro_call(cx, e) {
            return self.splice_expr(cx, e, id, call, None);
        }
        if let Some(v) = literal_int(e) {
            return Some(tx(Type::Int, e.span(), TirKind::Int(v)));
        }
        match e {
            Expr::IntLit(..) => None,
            Expr::UnaryNeg(span, inner) => {
                let a = self.synth(cx, inner)?;
                if !types::is_int(&self.symbols, &a.ty) {
                    let shown = self.show(&a.ty);
                    self.report(
                        m,
                        "L034",
                        *span,
                        format!("unary `-` needs an integer, not `{shown}`"),
                    );
                    return None;
                }
                let interval = types::negated(self.exact_range(&a)?);
                let range = types::clip(interval, types::FULL);
                if range.is_none() {
                    self.always_overflows(m, *span, "-", interval);
                    return None;
                }
                Some(TirExpr {
                    range,
                    ..tx(Type::Int, *span, TirKind::Neg(bx(a)))
                })
            }
            Expr::Text(span, parts) => self.text(cx, *span, parts, Type::Text),
            Expr::BoolLit(span, b) => Some(tx(Type::Bool, *span, TirKind::Bool(*b))),
            Expr::NothingLit(span) => Some(tx(Type::Nothing, *span, TirKind::Nothing)),
            Expr::Name(span, name) => self.name(cx, *span, name),
            Expr::ListLit(span, items, _) => {
                let Some(first) = items.iter().find(|i| !flexible(i)).or(items.first()) else {
                    self.report(m, "L020", *span, "`[]` needs an expected type; annotate the binding, e.g. `let xs: List<Int> = []`".into());
                    return None;
                };
                let elem = self.synth(cx, first)?.ty;
                let list = Type::List(Box::new(elem));
                self.check(cx, e, &list)
            }
            Expr::Call(span, callee, args, _) => self.call(cx, *span, callee, args),
            Expr::Field(span, base, field) => self.field(cx, *span, base, field),
            Expr::Index(span, list, index) => self.index(cx, *span, list, index),
            Expr::Binary(span, op, a, b) => self.binary(cx, *span, *op, a, b),
            Expr::Comptime(_, inner) if cx.comptime || cx.example => self.synth(cx, inner),
            Expr::Comptime(_, inner) => {
                let root = self.synth(&mut cx.comptime(), inner)?;
                self.fold_operand(m, &root)
            }
            Expr::Quote(span, body) => self.quote(cx, *span, body),
            Expr::Unquote(span, _) => {
                let summary = "`unquote` outside `quote` or `type(...)`".to_owned();
                let help = "use the `Expr` directly, or write `quote(... unquote(e) ...)`";
                self.report_help(m, "L066", *span, summary, help.into());
                None
            }
            Expr::TypeQuote(span, ty) => {
                self.type_context(cx, *span, "type(...)")?;
                let quoted = self.quoted_type(cx, ty)?;
                Some(TirExpr {
                    span: *span,
                    ..quoted
                })
            }
            Expr::OrReturn(span, inner, mapping) => {
                self.or_return(cx, *span, inner, mapping.as_deref())
            }
            Expr::OrFail(span, inner, message) => self.or_fail(cx, *span, inner, message),
            Expr::Match(span, scrutinee, arms, kind) => {
                if *kind == ArmKind::StmtArms {
                    self.report(
                        m,
                        "L020",
                        *span,
                        "a statement `match` has no value; use expression arms".into(),
                    );
                    return None;
                }
                self.match_expr(cx, *span, scrutinee, arms, None)
            }
            Expr::IntIn(span, source, lo, hi) => self.int_in(cx, *span, source, lo, Some(hi)),
            Expr::IntAtLeast(span, source, lo) => self.int_in(cx, *span, source, lo, None),
            Expr::ClockNow(span) => {
                if cx.example || !cx.effects.contains(&Effect::ReadsClock) {
                    self.report(m, "L025", *span, "`clock.now()` needs `reads clock`".into());
                    return None;
                }
                if cx.comptime {
                    let summary = "`clock.now()` is a runtime value; a comptime context cannot read the clock";
                    self.report(m, "L060", *span, summary.into());
                    return None;
                }
                Some(tx(Type::Int, *span, TirKind::ClockNow))
            }
            Expr::HostFs(span, op, args, _) => self.host_fs(cx, *span, *op, args),
            Expr::FsRead(span, ..) if cx.function => {
                let summary = "`fs.read` runs during the check, for a const, a generative type, or a package `comptime` block; a function cannot call it";
                let help = "use `fs.read_text(path)` under `reads fs` to read a file when the program runs";
                self.report_help(m, "L025", *span, summary.into(), help.into());
                None
            }
            Expr::FsRead(span, path, ..)
                if cx.comptime && cx.effects.contains(&Effect::ReadsFs) =>
            {
                let path = self.check(cx, path, &Type::Text)?;
                let ty = Type::Result(
                    Box::new(Type::Text),
                    Box::new(Type::Nominal(prelude::FS_ERROR)),
                );
                Some(tx(ty, *span, TirKind::FsRead(bx(path))))
            }
            Expr::CatalogColumns(span, table, ..)
                if cx.comptime && cx.effects.contains(&Effect::ReadsCatalog) =>
            {
                let table = self.check(cx, table, &Type::Text)?;
                let columns = Type::List(Box::new(Type::Nominal(prelude::COLUMN)));
                let ty = Type::Result(
                    Box::new(columns),
                    Box::new(Type::Nominal(prelude::DB_META_ERROR)),
                );
                Some(tx(ty, *span, TirKind::CatalogColumns(bx(table))))
            }
            Expr::FsRead(span, ..) | Expr::CatalogColumns(span, ..) => {
                self.report(m, "L025", *span, "`fs.read` and `catalog.columns` need `reads fs` or `reads catalog`, which only a const, a generative type, or a package `comptime` block can declare".into());
                None
            }
        }
    }

    // The operand of `comptime` in a runtime body, folded to a value the body can hold
    fn fold_operand(&mut self, m: usize, root: &TirExpr) -> Option<TirExpr> {
        if comptime_only(&root.ty) {
            let shown = self.show(&root.ty);
            let summary = format!("this is a `{shown}`, which only exists at compile time");
            let help = "bind it with `const`".to_owned();
            self.report_help(m, "L063", root.span, summary, help);
            return None;
        }
        self.fold(m, root, "a `comptime` expression")
    }

    // Resolves the type `id` names, or that variant `id` belongs to, before a use reads its
    // fields or payloads
    fn ensure_parent(&mut self, id: SymbolId) -> bool {
        match self.symbols[id as usize].kind {
            SymbolKind::Variant { parent, .. } => self.ensure(parent),
            _ => self.ensure(id),
        }
    }

    // A use of a folded const: its value at `span`, or quietly nothing when it did not fold.
    // A comptime-only value is `L063` outside a comptime context.
    fn const_use(&mut self, cx: &FnCx, id: SymbolId, span: Span) -> Option<TirExpr> {
        let Some(value) = self.consts.get(&id) else {
            self.hit_poison.set(true);
            return None;
        };
        if comptime_only(&value.ty) && !cx.comptime && !cx.example {
            let name = self.symbols[id as usize].name.clone();
            let shown = self.show(&value.ty);
            let summary = format!("`{name}` is a `{shown}`, which only exists at compile time");
            self.report(cx.m, "L063", span, summary);
            return None;
        }
        Some(TirExpr {
            span,
            ..value.clone()
        })
    }

    #[allow(clippy::too_many_lines)]
    fn name(&mut self, cx: &mut FnCx, span: Span, name: &str) -> Option<TirExpr> {
        let m = cx.m;
        match self.resolve_name(cx, name) {
            Some(Binding::Local(id)) => {
                self.note(m, span, &self.sym_ty(id), Some(Refers::Symbol(id)));
                if self.is_poisoned(id) {
                    return None;
                }
                if self.consts.contains_key(&id) {
                    return self.const_use(cx, id, span);
                }
                let param = self.symbols[id as usize].kind == SymbolKind::Param;
                if cx.comptime && !(param && cx.macro_body) {
                    self.report_help(
                        m,
                        "L060",
                        span,
                        format!(
                            "`{name}` is a runtime value; a comptime context needs a comptime value"
                        ),
                        "bind it with `const`, or move the computation out of the comptime context"
                            .into(),
                    );
                    return None;
                }
                Some(TirExpr {
                    range: self.symbols[id as usize].range,
                    ..tx(self.sym_ty(id), span, TirKind::Local(id))
                })
            }
            Some(Binding::Const(id)) => {
                if !self.ensure(id) {
                    return None;
                }
                self.const_use(cx, id, span)
            }
            Some(Binding::Variant(id)) => {
                if self.is_poisoned(id) || !self.ensure_parent(id) {
                    return None;
                }
                let SymbolKind::Variant {
                    parent, payload, ..
                } = &self.symbols[id as usize].kind
                else {
                    return None;
                };
                if payload.is_some() {
                    self.report(
                        m,
                        "L028",
                        span,
                        format!("`{name}` takes one payload: write `{name}(...)`"),
                    );
                    return None;
                }
                Some(tx(Type::Nominal(*parent), span, TirKind::Variant(id, None)))
            }
            Some(Binding::Function(_) | Binding::PreludeFn(_) | Binding::Log) => {
                self.report(
                    m,
                    "L020",
                    span,
                    format!("`{name}` is a function, not a value; call it"),
                );
                None
            }
            Some(Binding::Type(_) | Binding::Builtin(_)) => self.type_value(cx, span, name),
            Some(Binding::Comptime) if matches!(name, "Expr" | "Type" | "TypeExpr") => {
                self.type_value(cx, span, name)
            }
            Some(Binding::Resource(_)) => {
                self.report(
                    m,
                    "L020",
                    span,
                    format!("`{name}` is a resource, not a value; call its operation"),
                );
                None
            }
            Some(Binding::Comptime) => {
                self.not_yet(m, span, &format!("the comptime prelude name `{name}`"));
                None
            }
            Some(Binding::Poison) => None,
            None if name == "Ok" || name == "Err" => {
                self.report(
                    m,
                    "L028",
                    span,
                    format!("`{name}` takes one payload: write `{name}(...)`"),
                );
                None
            }
            None => {
                self.unknown(cx, span, name);
                None
            }
        }
    }

    // `L063` unless `cx` is a comptime context or an example, where the type written as
    // `shown` may be a value
    fn type_context(&mut self, cx: &FnCx, span: Span, shown: &str) -> Option<()> {
        if cx.comptime || cx.example {
            return Some(());
        }
        let summary = format!("`{shown}` here is a `TypeExpr`, which only exists at compile time");
        self.report(cx.m, "L063", span, summary);
        None
    }

    // The type name `name` in expression position: a `TypeExpr` in a comptime context or an
    // example, with the codes of a written type; `L063` in a runtime body
    fn type_value(&mut self, cx: &FnCx, span: Span, name: &str) -> Option<TirExpr> {
        self.type_context(cx, span, name)?;
        let ty = self.type_name(cx.m, span, name)?;
        self.runtime_type(cx.m, &ty, span)
            .then(|| tx(Type::TypeExprAst, span, TirKind::TypeExpr(ty)))
    }

    // `ty` inside `type(...)`, with the codes of a written type and its bounds folded here. It
    // names a type without expanding it, unlike `resolve_type`. One literal unless an
    // `unquote` in it, checked in `cx`, is only known when this runs.
    fn quoted_type(&mut self, cx: &mut FnCx, ty: &TypeExpr) -> Option<TirExpr> {
        let m = cx.m;
        match ty {
            TypeExpr::Named(span, name) => {
                if let Some(Binding::Local(_)) = self.resolve_name(cx, name) {
                    let summary = format!("`{name}` is not a type");
                    let help = format!("insert the `TypeExpr` it holds with `unquote({name})`");
                    self.report_help(m, "L020", *span, summary, help);
                    return None;
                }
                self.type_value(cx, *span, name)
            }
            TypeExpr::Apply(span, name, args) => {
                self.type_arity(m, *span, name, args.len())?;
                let args: Vec<Option<TirExpr>> =
                    args.iter().map(|a| self.quoted_type(cx, a)).collect();
                let args = args.into_iter().collect::<Option<Vec<_>>>()?;
                // A pending operand leaves the compound to the interpreter, which makes it
                // pending as its text
                let known = |e: &TirExpr| match &e.kind {
                    TirKind::TypeExpr(t) if !matches!(t, Type::Pending(_)) => {
                        Some(Box::new(t.clone()))
                    }
                    _ => None,
                };
                let kind = match args.as_slice() {
                    [t] => match known(t) {
                        Some(t) => TirKind::TypeExpr(Type::List(t)),
                        None => TirKind::TypeList(bx(t.clone())),
                    },
                    [t, e] => match (known(t), known(e)) {
                        (Some(t), Some(e)) => TirKind::TypeExpr(Type::Result(t, e)),
                        _ => TirKind::TypeResult(bx(t.clone()), bx(e.clone())),
                    },
                    _ => return None,
                };
                Some(tx(Type::TypeExprAst, *span, kind))
            }
            TypeExpr::AtLeast(span, atom, ..) | TypeExpr::Range(span, atom, ..) => {
                // An atom that failed for its own reason, `Some(None)`, reports nothing more
                let base = match atom.as_ref() {
                    TypeExpr::Unquote(..) => None,
                    atom => match self.quoted_type(cx, atom) {
                        Some(TirExpr {
                            kind: TirKind::TypeExpr(t),
                            ..
                        }) => Some(Some(t)),
                        Some(_) => None,
                        None => Some(None),
                    },
                };
                if base.is_none() {
                    let summary = "a bound's base must be `Int`, not an `unquote`".into();
                    self.report(m, "L020", atom.span(), summary);
                }
                let ty = self.bounded(m, ty, base.flatten(), &cx.scopes)?;
                Some(tx(Type::TypeExprAst, *span, TirKind::TypeExpr(ty)))
            }
            TypeExpr::Unquote(_, inner) => self.check(cx, inner, &Type::TypeExprAst),
        }
    }

    // The one positional argument of a variant payload or a text wrap
    fn payload_arg<'e>(
        &mut self,
        cx: &FnCx,
        span: Span,
        name: &str,
        args: &'e [Arg],
    ) -> Option<&'e Expr> {
        match args {
            [
                Arg {
                    name: None, value, ..
                },
            ] => Some(value),
            [
                Arg {
                    name: Some(_),
                    span: s,
                    ..
                },
            ] => {
                self.report(
                    cx.m,
                    "L028",
                    *s,
                    format!("`{name}(...)` takes its payload positionally, without a name"),
                );
                None
            }
            _ => {
                self.report(
                    cx.m,
                    "L028",
                    span,
                    format!(
                        "`{name}(...)` takes exactly one argument, got {}",
                        args.len()
                    ),
                );
                None
            }
        }
    }

    // Arguments to parameters: names by name, positionals in order, positionals only for a
    // parameter whose type is unique (L021), every parameter once (L028)
    pub(super) fn match_args<'e>(
        &mut self,
        cx: &FnCx,
        span: Span,
        what: &str,
        params: &[(String, Type)],
        args: &'e [Arg],
    ) -> Option<Matched<'e>> {
        let names: Vec<String> = params.iter().map(|(n, _)| n.clone()).collect();
        let mut out: Vec<Option<&Expr>> = vec![None; params.len()];
        let mut order = Vec::with_capacity(args.len());
        let mut ok = true;
        let mut position = 0;
        for arg in args {
            let i = if let Some(n) = &arg.name {
                if let Some(i) = names.iter().position(|p| p == n) {
                    let at = word_at(arg.span, n.chars().count());
                    self.note(cx.m, at, &params[i].1, None);
                    i
                } else {
                    self.report_help(
                        cx.m,
                        "L028",
                        arg.span,
                        format!("`{what}` has no parameter `{n}`"),
                        alternatives(&names),
                    );
                    ok = false;
                    continue;
                }
            } else {
                let i = position;
                position += 1;
                if i >= params.len() {
                    self.report_help(
                        cx.m,
                        "L028",
                        arg.span,
                        format!(
                            "`{what}` takes {} argument{}, got {}",
                            params.len(),
                            if params.len() == 1 { "" } else { "s" },
                            args.len()
                        ),
                        alternatives(&names),
                    );
                    ok = false;
                    continue;
                }
                let ty = &params[i].1;
                if params.iter().filter(|(_, t)| t == ty).count() > 1 && ok {
                    let summary = format!(
                        "positional argument for `{}`, whose type `{}` is not unique in `{what}`; name it",
                        params[i].0,
                        self.show(ty)
                    );
                    self.report_help(cx.m, "L021", arg.span, summary, alternatives(&names));
                    ok = false;
                }
                i
            };
            if out[i].is_some() {
                self.report(
                    cx.m,
                    "L028",
                    arg.span,
                    format!("`{}` is given twice", params[i].0),
                );
                ok = false;
            }
            out[i] = Some(&arg.value);
            order.push(i);
        }
        for (i, slot) in out.iter().enumerate() {
            if slot.is_none() && ok {
                self.report_help(
                    cx.m,
                    "L028",
                    span,
                    format!("`{what}` is missing argument `{}`", params[i].0),
                    alternatives(&names),
                );
                ok = false;
            }
        }
        ok.then_some(Matched { args: out, order })
    }

    fn checked_args(
        &mut self,
        cx: &mut FnCx,
        matched: &Matched,
        params: &[(String, Type)],
    ) -> Option<Vec<TirExpr>> {
        let args: Vec<Option<TirExpr>> = matched
            .args
            .iter()
            .zip(params)
            .map(|(a, (_, t))| a.and_then(|a| self.check(cx, a, t)))
            .collect();
        args.into_iter().collect()
    }

    // `make` builds the call from `args`, which are in parameter order. Arguments are evaluated
    // in source order (lingua1.md), so if that would move one with effects past another, the
    // non-trivial ones are bound to temporaries in source order first.
    fn in_source_order(
        &mut self,
        cx: &FnCx,
        order: &[usize],
        args: Vec<TirExpr>,
        make: impl FnOnce(Vec<TirExpr>) -> TirExpr,
    ) -> TirExpr {
        let trivial = |e: &TirExpr| {
            matches!(
                e.kind,
                TirKind::Int(_)
                    | TirKind::Text(_)
                    | TirKind::Bool(_)
                    | TirKind::Nothing
                    | TirKind::Local(_)
            )
        };
        let moved: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&i| !trivial(&args[i]))
            .collect();
        if moved.is_sorted() {
            return make(args);
        }
        let mut args = args;
        let mut binds = Vec::with_capacity(moved.len());
        for i in moved {
            let (ty, span) = (args[i].ty.clone(), args[i].span);
            let id = self.fresh(cx, "arg", ty.clone(), span);
            let range = args[i].range;
            self.symbols[id as usize].range = range;
            let temporary = TirExpr {
                range,
                ..tx(ty, span, TirKind::Local(id))
            };
            binds.push((id, std::mem::replace(&mut args[i], temporary)));
        }
        let call = make(args);
        TirExpr {
            range: call.range,
            ..tx(call.ty.clone(), call.span, TirKind::Let(binds, bx(call)))
        }
    }

    pub(super) fn effect_check(
        &mut self,
        cx: &FnCx,
        span: Span,
        what: &str,
        effects: &[Effect],
        module: usize,
    ) -> bool {
        if cx.example {
            self.report(
                cx.m,
                "L025",
                span,
                format!(
                    "an example may call only prelude functions and constructors, not `{what}`"
                ),
            );
            return false;
        }
        let refused = effects.iter().find(|to| {
            let mut lines = cx.effects.iter();
            !lines.any(|from| may_call(from, cx.m, to, module))
        });
        let Some(refused) = refused else {
            if cx.comptime && effects != [Effect::Pure] {
                self.report(
                    cx.m,
                    "L060",
                    span,
                    format!(
                        "`{what}` is `{}`, which needs a runtime resource; a comptime context can call only `pure` functions",
                        effects_text(effects)
                    ),
                );
                return false;
            }
            return true;
        };
        let summary = format!(
            "a `{}` function cannot call `{what}`, which is `{}`",
            effects_text(&cx.effects),
            effect_text(refused)
        );
        self.report(cx.m, "L025", span, summary);
        false
    }

    #[allow(clippy::too_many_lines)]
    fn call(&mut self, cx: &mut FnCx, span: Span, callee: &Expr, args: &[Arg]) -> Option<TirExpr> {
        let m = cx.m;
        if let Expr::Field(_, base, op) = callee
            && let Expr::Name(rspan, r) = base.as_ref()
            && let Some(Binding::Resource(rid)) = self.resolve_name(cx, r)
        {
            if rid == prelude::STDIO {
                return self.stdio_call(cx, span, *rspan, op, args);
            }
            if let Some(&id) = self.resource_ops.get(&rid) {
                let at = last_word(callee.span(), op);
                self.note(m, at, &self.sym_ty(id), Some(Refers::Symbol(id)));
            }
            return self.resource_call(cx, span, *rspan, rid, r, op, args);
        }
        let Expr::Name(nspan, name) = callee else {
            self.report(
                m,
                "L020",
                callee.span(),
                "only a named function, constructor, or resource operation can be called".into(),
            );
            return None;
        };
        let binding = self.resolve_name(cx, name);
        match binding {
            None if name == "Ok" || name == "Err" => {
                self.report(m, "L020", span, format!("`{name}(...)` needs an expected `Result` type; annotate the binding or return it"));
                None
            }
            None => {
                self.unknown(cx, *nspan, name);
                None
            }
            Some(Binding::Poison) => None,
            Some(Binding::Log) => {
                let params = [("message".to_owned(), Type::Text)];
                let matched = self.match_args(cx, span, "log", &params, args)?;
                let mut args = self.checked_args(cx, &matched, &params)?;
                Some(tx(Type::Nothing, span, TirKind::Log(bx(args.remove(0)))))
            }
            Some(Binding::PreludeFn(id)) => self.prelude_call(cx, span, id, name, args),
            Some(Binding::Function(id)) => {
                if !self.ensure(id) {
                    return None;
                }
                let sig = self.sigs.get(&id)?.clone();
                if comptime_only(&sig.ret) && !cx.comptime && !cx.example {
                    let shown = self.show(&sig.ret);
                    let summary =
                        format!("`{name}` returns `{shown}`, which only exists at compile time");
                    let help = "call it in a comptime context: a `const`, a generative type, or a package example";
                    self.report_help(m, "L063", span, summary, help.into());
                    return None;
                }
                let matched = self.match_args(cx, span, name, &sig.params, args);
                let effect_ok = self.effect_check(cx, *nspan, name, &sig.effects, sig.module);
                let matched = matched?;
                let args = self.checked_args(cx, &matched, &sig.params)?;
                (effect_ok && !self.is_poisoned(id)).then(|| {
                    self.in_source_order(cx, &matched.order, args, |args| {
                        tx(sig.ret, span, TirKind::Call(id, args))
                    })
                })
            }
            Some(Binding::Type(id) | Binding::Variant(id)) if !self.ensure_parent(id) => None,
            Some(Binding::Type(id)) => match self.symbols[id as usize].kind.clone() {
                SymbolKind::Type(TypeKind::Product) => {
                    if comptime_only(&Type::Nominal(id)) && !cx.comptime && !cx.example {
                        let summary = format!("a `{name}` only exists at compile time");
                        let help = "build it in a comptime context: a `const`, a generative type, or a function that returns one";
                        self.report_help(m, "L063", span, summary, help.into());
                        return None;
                    }
                    let fields = self.fields.get(&id)?.clone();
                    let matched = self.match_args(cx, span, name, &fields, args)?;
                    let args = self.checked_args(cx, &matched, &fields)?;
                    (!self.is_poisoned(id)).then(|| {
                        self.in_source_order(cx, &matched.order, args, |args| {
                            tx(Type::Nominal(id), span, TirKind::Record(id, args))
                        })
                    })
                }
                SymbolKind::Type(TypeKind::Newtype {
                    base: Type::Text, ..
                }) => {
                    let arg = self.payload_arg(cx, span, name, args)?;
                    let mut e = self.check(cx, arg, &Type::Text)?;
                    e.ty = Type::Nominal(id);
                    e.span = span;
                    Some(e)
                }
                SymbolKind::Type(TypeKind::Newtype { .. }) => {
                    let help = "use `int_in(...)` or `int_at_least(...)`, or a literal where the type is expected".to_owned();
                    self.report_help(
                        m,
                        "L023",
                        span,
                        format!("there is no `{name}(...)` conversion for an integer type"),
                        help,
                    );
                    None
                }
                _ => {
                    self.report(
                        m,
                        "L020",
                        *nspan,
                        format!("`{name}` is a sum; construct one of its variants"),
                    );
                    None
                }
            },
            Some(Binding::Variant(id)) => {
                let SymbolKind::Variant {
                    parent, payload, ..
                } = self.symbols[id as usize].kind.clone()
                else {
                    return None;
                };
                let Some(payload) = payload else {
                    if self.is_poisoned(id) {
                        return None;
                    }
                    self.report(
                        m,
                        "L028",
                        span,
                        format!("`{name}` takes no payload; write it bare"),
                    );
                    return None;
                };
                let arg = self.payload_arg(cx, span, name, args)?;
                let arg = self.check(cx, arg, &payload)?;
                Some(tx(
                    Type::Nominal(parent),
                    span,
                    TirKind::Variant(id, Some(bx(arg))),
                ))
            }
            Some(Binding::Comptime) => {
                self.not_yet(
                    m,
                    *nspan,
                    &format!("the comptime prelude function `{name}`"),
                );
                None
            }
            Some(
                Binding::Local(_) | Binding::Builtin(_) | Binding::Resource(_) | Binding::Const(_),
            ) => {
                self.report(m, "L020", *nspan, format!("`{name}` is not a function"));
                None
            }
        }
    }

    fn stdio_call(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        rspan: Span,
        op: &str,
        args: &[Arg],
    ) -> Option<TirExpr> {
        let reads = Effect::Reads(STDIO.to_owned());
        let text = ("text".to_owned(), Type::Text);
        let (host, effect, params, ok) = match op {
            "read_line" => {
                let line = Type::Nominal(prelude::STDIN_LINE);
                (HostOp::StdioReadLine, reads, vec![], line)
            }
            "read_all" => (HostOp::StdioReadAll, reads, vec![], Type::Text),
            "write_stdout" => {
                let writes = Effect::Writes(STDIO.to_owned());
                (HostOp::StdioWriteStdout, writes, vec![text], Type::Nothing)
            }
            _ => {
                let summary = format!("resource `stdio` has no operation `{op}`");
                let help = alternatives(&["read_line", "read_all", "write_stdout"]);
                self.report_help(cx.m, "L011", span, summary, help);
                return None;
            }
        };
        let what = format!("stdio.{op}");
        let on = "stdin or stdout";
        self.host_call(
            cx,
            span,
            rspan,
            (&what, on),
            args,
            (host, effect, &params, ok),
        )
    }

    fn host_fs(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        op: HostFsOp,
        args: &[Arg],
    ) -> Option<TirExpr> {
        let what = format!("fs.{}", op.name());
        let [path, text] = ["path", "text"].map(|name| (name.to_owned(), Type::Text));
        let both = [path, text];
        let signature = match op {
            HostFsOp::ReadText => (HostOp::FsReadText, Effect::ReadsFs, &both[..1], Type::Text),
            HostFsOp::WriteText => (
                HostOp::FsWriteText,
                Effect::WritesFs,
                &both[..],
                Type::Nothing,
            ),
        };
        let at = word_at(span, what.len());
        self.host_call(cx, span, at, (&what, "files"), args, signature)
    }

    // A call of `what`, spelled at `at`, which acts on the running program's `on`. Its signature
    // is the operation, its effect, its parameters, and its `Ok` type
    fn host_call(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        at: Span,
        (what, on): (&str, &str),
        args: &[Arg],
        (host, effect, params, ok): (HostOp, Effect, &[(String, Type)], Type),
    ) -> Option<TirExpr> {
        // `L060` even where no effect line could allow it, such as a file-level `const`
        if cx.comptime && !cx.example {
            let summary = format!(
                "`{what}` acts on the running program's {on}; a comptime context cannot call it"
            );
            self.report(cx.m, "L060", at, summary);
            return None;
        }
        let matched = self.match_args(cx, span, what, params, args);
        let effect_ok = self.effect_check(cx, at, what, &[effect], cx.m);
        let matched = matched?;
        let args = self.checked_args(cx, &matched, params)?;
        let ty = Type::Result(Box::new(ok), Box::new(Type::Nominal(prelude::IO_ERROR)));
        effect_ok.then(|| {
            self.in_source_order(cx, &matched.order, args, |args| {
                tx(ty, span, TirKind::HostCall(host, args))
            })
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn resource_call(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        rspan: Span,
        rid: SymbolId,
        r: &str,
        op: &str,
        args: &[Arg],
    ) -> Option<TirExpr> {
        let op_id = *self.resource_ops.get(&rid)?;
        let op_name = self.symbols[op_id as usize].name.clone();
        if op_name != op {
            let summary = format!("resource `{r}` has no operation `{op}`");
            self.report_help(cx.m, "L011", span, summary, alternatives(&[op_name]));
            return None;
        }
        let sig = self.sigs.get(&op_id)?.clone();
        let what = format!("{r}.{op}");
        let matched = self.match_args(cx, span, &what, &sig.params, args);
        let effect_ok = self.effect_check(cx, rspan, &what, &sig.effects, sig.module);
        let args = self.checked_args(cx, &matched?, &sig.params)?;
        if !effect_ok || self.is_poisoned(op_id) {
            return None;
        }
        let key = self.key(cx.m).to_owned();
        self.resource_calls.push((op_id, key, span));
        Some(tx(sig.ret, span, TirKind::ResourceCall(op_id, args)))
    }

    #[allow(clippy::too_many_lines)]
    fn prelude_call(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        id: SymbolId,
        name: &str,
        args: &[Arg],
    ) -> Option<TirExpr> {
        let m = cx.m;
        let text = || ("text".to_owned(), Type::Text);
        let any_list = Type::List(Box::new(Type::Nothing));
        match id {
            prelude::TRIM
            | prelude::LOWER
            | prelude::SPLIT
            | prelude::CONTAINS
            | prelude::STARTS_WITH
            | prelude::ENDS_WITH
            | prelude::REPLACE
            | prelude::CHARS
            | prelude::BYTES => {
                let list = |elem| Type::List(Box::new(elem));
                // The other `Text` parameters, and the result
                let (rest, ty): (&[&str], Type) = match id {
                    prelude::SPLIT => (&["separator"], list(Type::Text)),
                    prelude::CONTAINS => (&["part"], Type::Bool),
                    prelude::STARTS_WITH => (&["prefix"], Type::Bool),
                    prelude::ENDS_WITH => (&["suffix"], Type::Bool),
                    prelude::REPLACE => (&["old", "new"], Type::Text),
                    prelude::CHARS => (&[], list(Type::Text)),
                    prelude::BYTES => (&[], list(Type::Bound { lo: 0, hi: 255 })),
                    _ => (&[], Type::Text),
                };
                let params: Vec<(String, Type)> = std::iter::once(text())
                    .chain(rest.iter().map(|n| ((*n).to_owned(), Type::Text)))
                    .collect();
                let matched = self.match_args(cx, span, name, &params, args)?;
                let empty = match id {
                    prelude::SPLIT => Some("`split` on an empty separator"),
                    prelude::REPLACE => Some("`replace` of an empty `old`"),
                    _ => None,
                };
                if let Some(summary) = empty
                    && let Some(needle) = matched.args[1]
                    && hole_free(needle).is_some_and(|s| s.is_empty())
                {
                    self.report(m, "L046", needle.span(), summary.into());
                    return None;
                }
                let args = self.checked_args(cx, &matched, &params)?;
                Some(self.in_source_order(cx, &matched.order, args, |args| {
                    tx(ty, span, TirKind::Call(id, args))
                }))
            }
            prelude::LENGTH => {
                let params = [("list".to_owned(), any_list)];
                let matched = self.match_args(cx, span, name, &params, args)?;
                let list = self.synth(cx, matched.args[0]?)?;
                if !matches!(list.ty, Type::List(_)) {
                    let shown = self.show(&list.ty);
                    self.report(
                        m,
                        "L020",
                        list.span,
                        format!("`length` needs a `List`, not `{shown}`"),
                    );
                    return None;
                }
                Some(tx(
                    Type::Bound {
                        lo: 0,
                        hi: i64::MAX,
                    },
                    span,
                    TirKind::Call(id, vec![list]),
                ))
            }
            prelude::ABS => {
                let params = [("n".to_owned(), Type::Int)];
                let matched = self.match_args(cx, span, name, &params, args)?;
                let args = self.checked_args(cx, &matched, &params)?;
                let magnitude = types::magnitude(self.exact_range(&args[0])?);
                let Some(range) = types::clip(magnitude, types::FULL) else {
                    self.always_overflows(m, span, "abs", magnitude);
                    return None;
                };
                let ty = Type::Bound {
                    lo: 0,
                    hi: i64::MAX,
                };
                Some(TirExpr {
                    range: Some(range),
                    ..tx(ty, span, TirKind::Call(id, args))
                })
            }
            prelude::MAX | prelude::MIN => {
                let range = if id == prelude::MAX {
                    types::max
                } else {
                    types::min
                };
                let params = [("a".to_owned(), Type::Int), ("b".to_owned(), Type::Int)];
                let matched = self.match_args(cx, span, name, &params, args)?;
                let args = self.checked_args(cx, &matched, &params)?;
                let (a, b) = (self.expr_range(&args[0])?, self.expr_range(&args[1])?);
                let ty = match range(a, b) {
                    // Source cannot spell a bound that starts at `INT_MIN`
                    Range { lo: i64::MIN, .. } => Type::Int,
                    bound => types::of_range(bound),
                };
                let (a, b) = (self.exact_range(&args[0])?, self.exact_range(&args[1])?);
                Some(
                    self.in_source_order(cx, &matched.order, args, |args| TirExpr {
                        range: Some(range(a, b)),
                        ..tx(ty, span, TirKind::Call(id, args))
                    }),
                )
            }
            prelude::JOIN => {
                let params = [
                    ("left".to_owned(), any_list.clone()),
                    ("right".to_owned(), any_list),
                ];
                let matched = self.match_args(cx, span, name, &params, args)?;
                let (left, right) = (matched.args[0]?, matched.args[1]?);
                let empty = |e: &Expr| matches!(e, Expr::ListLit(_, items, _) if items.is_empty());
                let (first, second, swapped) = match (empty(left), empty(right)) {
                    (true, true) => {
                        self.report(
                            m,
                            "L020",
                            span,
                            "`join` of two `[]` has no element type; annotate one side".into(),
                        );
                        return None;
                    }
                    (true, false) => (right, left, true),
                    _ => (left, right, false),
                };
                let a = self.synth(cx, first)?;
                if !matches!(a.ty, Type::List(_)) {
                    let shown = self.show(&a.ty);
                    self.report(m, "L020", a.span, format!("`join` needs lists, not `{shown}`; it is list concatenation, not text join"));
                    return None;
                }
                let ty = a.ty.clone();
                let b = self.check(cx, second, &ty)?;
                let args = if swapped { vec![b, a] } else { vec![a, b] };
                Some(self.in_source_order(cx, &matched.order, args, |args| {
                    tx(ty, span, TirKind::Call(id, args))
                }))
            }
            prelude::HTTP_GET => {
                if !(cx.comptime && cx.effects.contains(&Effect::ReadsNet)) {
                    let at = word_at(span, name.len());
                    self.report(m, "L025", at, "`http_get` needs `reads net`, which only a const, a generative type, or a package `comptime` block can declare".into());
                    return None;
                }
                let params = [("url".to_owned(), Type::Text)];
                let matched = self.match_args(cx, span, name, &params, args)?;
                let args = self.checked_args(cx, &matched, &params)?;
                if !self.loaded.sockets {
                    self.report_help(
                        m,
                        "L072",
                        span,
                        "this compiler was built without sockets, so it cannot perform `http_get`"
                            .into(),
                        "run `lingua check` on your own machine; no flag adds sockets".into(),
                    );
                    return None;
                }
                let error = Type::Nominal(prelude::NET_ERROR);
                let ty = Type::Result(Box::new(Type::Text), Box::new(error));
                Some(tx(ty, span, TirKind::Call(id, args)))
            }
            prelude::SLICE
            | prelude::REVERSE
            | prelude::APPEND
            | prelude::PUT
            | prelude::REPEAT => self.list_call(cx, span, id, name, args),
            prelude::RECORD_FROM_COLUMNS
            | prelude::RECORD_FROM_FIELDS
            | prelude::SUM_FROM_VARIANTS
            | prelude::TYPES_FROM_OPENAPI
            | prelude::SCHEMA => {
                let items = |id| Type::List(Box::new(Type::Nominal(id)));
                let params: &[(&str, Type)] = match id {
                    prelude::RECORD_FROM_COLUMNS => &[("columns", items(prelude::COLUMN))],
                    prelude::RECORD_FROM_FIELDS => &[("fields", items(prelude::RECORD_FIELD))],
                    prelude::SUM_FROM_VARIANTS => &[("variants", items(prelude::SUM_VARIANT))],
                    prelude::TYPES_FROM_OPENAPI => &[("spec", Type::Text)],
                    _ => &[("module_type", Type::TypeAst), ("name", Type::Text)],
                };
                let params: Vec<(String, Type)> = params
                    .iter()
                    .map(|(n, t)| ((*n).to_owned(), t.clone()))
                    .collect();
                let matched = self.match_args(cx, span, name, &params, args)?;
                let args = self.checked_args(cx, &matched, &params)?;
                if !cx.comptime && !cx.example {
                    let summary =
                        format!("`{name}` returns a `Type`, which only exists at compile time");
                    self.report_help(
                        m,
                        "L063",
                        span,
                        summary,
                        "call it in a generative type's body or a `provide`".into(),
                    );
                    return None;
                }
                Some(self.in_source_order(cx, &matched.order, args, |args| {
                    tx(Type::TypeAst, span, TirKind::Call(id, args))
                }))
            }
            prelude::TYPE_FROM_TEXT => {
                let params = [text()];
                let matched = self.match_args(cx, span, name, &params, args)?;
                let args = self.checked_args(cx, &matched, &params)?;
                if !cx.comptime && !cx.example {
                    self.report_help(
                        m,
                        "L063",
                        span,
                        "`type_from_text` returns a `TypeExpr`, which only exists at compile time"
                            .into(),
                        "call it in a const, a generative type's body, or a function that returns a `TypeExpr`".into(),
                    );
                    return None;
                }
                Some(tx(Type::TypeExprAst, span, TirKind::Call(id, args)))
            }
            _ => None,
        }
    }

    // `slice`, `reverse`, `append`, `put`, or `repeat`. `T` is the element type of the list,
    // or, with no list to read it from, the type `item` synthesizes.
    fn list_call(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        id: SymbolId,
        name: &str,
        args: &[Arg],
    ) -> Option<TirExpr> {
        let list_of = |elem| Type::List(Box::new(elem));
        let count = Type::Bound {
            lo: 0,
            hi: i64::MAX,
        };
        // For the naming rule, `T` is the type of any parameter it could be equal to
        let params: &[(&str, Type)] = match id {
            prelude::SLICE => &[
                ("list", list_of(Type::Nothing)),
                ("low", Type::Int),
                ("high", Type::Int),
            ],
            prelude::REVERSE => &[("list", list_of(Type::Nothing))],
            prelude::APPEND => &[("list", list_of(Type::Nothing)), ("item", Type::Nothing)],
            prelude::PUT => &[
                ("list", list_of(Type::Nothing)),
                ("index", Type::Int),
                ("item", Type::Int),
            ],
            _ => &[("item", count.clone()), ("count", count)],
        };
        let mut params: Vec<(String, Type)> = params
            .iter()
            .map(|(n, t)| ((*n).to_owned(), t.clone()))
            .collect();
        let matched = self.match_args(cx, span, name, &params, args)?;
        let first = matched.args[0]?;
        // The argument that gives `T`
        let from_item = match id {
            prelude::REPEAT => Some(0),
            prelude::APPEND => {
                matches!(first, Expr::ListLit(_, items, _) if items.is_empty()).then_some(1)
            }
            _ => None,
        };
        let source = from_item.unwrap_or(0);
        let given = self.synth(cx, matched.args[source]?)?;
        let elem = match (&given.ty, from_item) {
            (ty, Some(_)) => ty.clone(),
            (Type::List(elem), None) => elem.as_ref().clone(),
            (ty, None) => {
                let shown = self.show(ty);
                let summary = format!("`{name}` needs a `List`, not `{shown}`");
                self.report(cx.m, "L020", given.span, summary);
                return None;
            }
        };
        let list = list_of(elem.clone());
        for (name, ty) in &mut params {
            match name.as_str() {
                "list" => *ty = list.clone(),
                "item" => *ty = elem.clone(),
                _ => {}
            }
        }
        let mut given = Some(given);
        let args: Vec<Option<TirExpr>> = matched
            .args
            .iter()
            .zip(&params)
            .enumerate()
            .map(|(i, (arg, (_, ty)))| {
                if i == source {
                    given.take()
                } else {
                    self.check(cx, (*arg)?, ty)
                }
            })
            .collect();
        let args = args.into_iter().collect::<Option<Vec<_>>>()?;
        let ty = match id {
            prelude::SLICE | prelude::PUT => Type::Result(
                Box::new(list),
                Box::new(Type::Nominal(prelude::BOUNDS_ERROR)),
            ),
            _ => list,
        };
        Some(self.in_source_order(cx, &matched.order, args, |args| {
            tx(ty, span, TirKind::Call(id, args))
        }))
    }

    fn field(&mut self, cx: &mut FnCx, span: Span, base: &Expr, field: &str) -> Option<TirExpr> {
        let b = self.synth(cx, base)?;
        let Type::Nominal(id) = b.ty else {
            let shown = self.show(&b.ty);
            self.report(
                cx.m,
                "L020",
                span,
                format!("field access needs a product, not `{shown}`"),
            );
            return None;
        };
        let Some(fields) = self.fields.get(&id).cloned() else {
            let shown = self.show(&b.ty);
            self.report(
                cx.m,
                "L020",
                span,
                format!("field access needs a product, not `{shown}`"),
            );
            return None;
        };
        let Some(index) = fields.iter().position(|(n, _)| n == field) else {
            let names: Vec<String> = fields.iter().map(|(n, _)| n.clone()).collect();
            let summary = format!("`{}` has no field `{field}`", self.show(&b.ty));
            self.report_help(cx.m, "L011", span, summary, alternatives(&names));
            return None;
        };
        let ty = fields[index].1.clone();
        let at = last_word(span, field);
        self.note(cx.m, at, &ty, Some(Refers::Field(id, field.to_owned())));
        Some(tx(
            ty,
            span,
            TirKind::Field(bx(b), u32::try_from(index).unwrap_or(u32::MAX)),
        ))
    }

    fn index(&mut self, cx: &mut FnCx, span: Span, list: &Expr, index: &Expr) -> Option<TirExpr> {
        let l = self.synth(cx, list);
        let i = self.synth(cx, index);
        let (l, i) = (l?, i?);
        let Type::List(elem) = l.ty.clone() else {
            let shown = self.show(&l.ty);
            self.report(
                cx.m,
                "L020",
                list.span(),
                format!("indexing needs a `List`, not `{shown}`"),
            );
            return None;
        };
        let Some(r) = self.expr_range(&i) else {
            let shown = self.show(&i.ty);
            self.report(
                cx.m,
                "L020",
                index.span(),
                format!("an index must be an integer, not `{shown}`"),
            );
            return None;
        };
        if let Expr::ListLit(_, items, _) = list {
            let top = i64::try_from(items.len()).unwrap_or(i64::MAX) - 1;
            if contains(Range { lo: 0, hi: top }, r) {
                return Some(tx(
                    *elem,
                    span,
                    TirKind::Index {
                        list: bx(l),
                        index: bx(i),
                        checked: false,
                    },
                ));
            }
            if r.hi < 0 || r.lo > top {
                self.report(
                    cx.m,
                    "L024",
                    index.span(),
                    format!("index is outside the list literal's 0 through {top}"),
                );
                return None;
            }
        }
        let ty = Type::Result(elem, Box::new(Type::Nominal(prelude::BOUNDS_ERROR)));
        Some(tx(
            ty,
            span,
            TirKind::Index {
                list: bx(l),
                index: bx(i),
                checked: true,
            },
        ))
    }

    // Synthesizes both sides of a comparison. A flexible literal adopts a nominal other side;
    // against `Int` or an anonymous bound it stays `Int`, since those compare after elimination.
    fn operands(&mut self, cx: &mut FnCx, a: &Expr, b: &Expr) -> Option<(TirExpr, TirExpr)> {
        let nominal = |_: &Self, t: &Type| matches!(t, Type::Nominal(_));
        match (flexible(a), flexible(b)) {
            (true, false) => {
                let y = self.synth(cx, b)?;
                let x = if nominal(self, &y.ty) {
                    self.check(cx, a, &y.ty)?
                } else {
                    self.synth(cx, a)?
                };
                Some((x, y))
            }
            (false, true) => {
                let x = self.synth(cx, a)?;
                let y = if nominal(self, &x.ty) {
                    self.check(cx, b, &x.ty)?
                } else {
                    self.synth(cx, b)?
                };
                Some((x, y))
            }
            _ => {
                let x = self.synth(cx, a);
                let y = self.synth(cx, b);
                x.zip(y)
            }
        }
    }

    // `+ - * / %` of an operand already checked and `b`
    fn arithmetic(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        op: BinOp,
        x: Option<TirExpr>,
        b: &Expr,
    ) -> Option<TirExpr> {
        let m = cx.m;
        let y = self.synth(cx, b);
        let (x, y) = (x?, y?);
        let (Some(rx), Some(ry)) = (self.expr_range(&x), self.expr_range(&y)) else {
            let summary = format!(
                "`{}` needs integer operands, not `{}` and `{}`",
                op_text(op),
                self.show(&x.ty),
                self.show(&y.ty)
            );
            self.report(m, "L034", span, summary);
            return None;
        };
        let ty = types::arith(op, rx, ry);
        let range = self.surviving(m, op, &x, &y, span)?;
        let kind = match op {
            BinOp::Add => TirKind::Add(bx(x), bx(y)),
            BinOp::Sub => TirKind::Sub(bx(x), bx(y)),
            BinOp::Mul => TirKind::Mul(bx(x), bx(y)),
            BinOp::Div => TirKind::Div(bx(x), bx(y)),
            _ => TirKind::Rem(bx(x), bx(y)),
        };
        Some(TirExpr {
            range: Some(range),
            ..tx(ty, span, kind)
        })
    }

    // The exact range of `left op right`, where `op` is arithmetic. `None` after a diagnostic if it
    // faults for every pair of operands (docs/lingua1.md, Guaranteed faults)
    fn surviving(
        &mut self,
        m: usize,
        op: BinOp,
        left: &TirExpr,
        right: &TirExpr,
        span: Span,
    ) -> Option<Range> {
        let (a, b) = (self.exact_range(left)?, self.exact_range(right)?);
        match types::exact(op, a, b, types::FULL) {
            Ok(range) => return Some(range),
            Err(Fault::ZeroDivisor) => {
                self.report(m, "L076", right.span, "division by zero".into());
            }
            Err(Fault::Overflow(interval)) => self.always_overflows(m, span, op_text(op), interval),
        }
        None
    }

    fn always_overflows(&mut self, m: usize, span: Span, op: &str, (lo, hi): types::Interval) {
        let what = if op == "%" { "quotient" } else { "result" };
        let through = if lo == hi {
            String::new()
        } else {
            format!(" through {hi}")
        };
        let summary = format!("`{op}` always overflows: the {what} is {lo}{through}");
        self.report(m, "L040", span, summary);
    }

    #[allow(clippy::many_single_char_names)]
    fn binary(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        op: BinOp,
        a: &Expr,
        b: &Expr,
    ) -> Option<TirExpr> {
        let m = cx.m;
        let sym = op_text(op);
        if is_arithmetic(op) {
            // `a + b + c` nests on the left, as deep as it is long, so walk it in a loop
            let mut chain = vec![(span, op, b)];
            let mut first = a;
            while let Expr::Binary(span, op, a, b) = first
                && is_arithmetic(*op)
            {
                chain.push((*span, *op, b));
                first = a;
            }
            let first = self.synth(cx, first);
            return chain.into_iter().rev().fold(first, |x, (span, op, b)| {
                self.arithmetic(cx, span, op, x, b)
            });
        }
        let (x, y) = self.operands(cx, a, b)?;
        let s = &self.symbols;
        let ints = types::is_int(s, &x.ty) && types::is_int(s, &y.ty);
        let nominal = types::is_nominal_int(s, &x.ty) || types::is_nominal_int(s, &y.ty);
        let legal = match op {
            BinOp::Eq | BinOp::Ne => {
                (x.ty == y.ty
                    && (x.ty == Type::Bool
                        || types::is_int(s, &x.ty)
                        || types::is_textual(s, &x.ty)))
                    || (ints && !nominal)
            }
            _ => ints && (!nominal || x.ty == y.ty),
        };
        if !legal {
            let summary = format!(
                "`{sym}` does not apply to `{}` and `{}`",
                self.show(&x.ty),
                self.show(&y.ty)
            );
            self.report(m, "L034", span, summary);
            return None;
        }
        let cmp = match op {
            BinOp::Eq => CmpOp::Eq,
            BinOp::Ne => CmpOp::Ne,
            BinOp::Lt => CmpOp::Lt,
            BinOp::Gt => CmpOp::Gt,
            BinOp::Le => CmpOp::Le,
            _ => CmpOp::Ge,
        };
        Some(tx(Type::Bool, span, TirKind::Cmp(cmp, bx(x), bx(y))))
    }

    fn result_of(
        &mut self,
        cx: &mut FnCx,
        inner: &Expr,
        what: &str,
    ) -> Option<(TirExpr, Type, Type)> {
        let e = self.synth(cx, inner)?;
        match e.ty.clone() {
            Type::Result(s, err) => Some((e, *s, *err)),
            other => {
                let shown = self.show(&other);
                self.report(
                    cx.m,
                    "L020",
                    inner.span(),
                    format!("`{what}` needs a `Result`, not `{shown}`"),
                );
                None
            }
        }
    }

    fn ok_arm(&mut self, cx: &FnCx, span: Span, s: &Type) -> TirArm {
        let v = self.fresh(cx, "ok", s.clone(), span);
        TirArm {
            span,
            pat: TirPat::Variant(prelude::OK, Some(Box::new(TirPat::Bind(v)))),
            body: TirArmBody::Expr(tx(s.clone(), span, TirKind::Local(v))),
        }
    }

    fn or_return(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        inner: &Expr,
        mapping: Option<&Expr>,
    ) -> Option<TirExpr> {
        let (e, s, err) = self.result_of(cx, inner, "or return")?;
        let ret = cx.ret.clone();
        let err_arm = match mapping {
            None => {
                let fn_err = match &ret {
                    Type::Result(_, fe) => Some(fe.as_ref().clone()),
                    _ => None,
                };
                if fn_err.as_ref() != Some(&err) {
                    let theirs = fn_err.map_or_else(
                        || format!("the function returns `{}`", self.show(&ret)),
                        |fe| format!("`{}` in the function's return type", self.show(&fe)),
                    );
                    let summary = format!(
                        "`or return` across different error types: `{}` here, {theirs}",
                        self.show(&err)
                    );
                    self.report_help(
                        cx.m,
                        "L026",
                        span,
                        summary,
                        "map the error: `or return Err(...)`".into(),
                    );
                    return None;
                }
                let id = self.fresh(cx, "err", err.clone(), span);
                let value = tx(
                    ret.clone(),
                    span,
                    TirKind::Variant(prelude::ERR, Some(bx(tx(err, span, TirKind::Local(id))))),
                );
                TirArm {
                    span,
                    pat: TirPat::Variant(prelude::ERR, Some(Box::new(TirPat::Bind(id)))),
                    body: TirArmBody::Stmts(vec![TirStmt::Return(value)]),
                }
            }
            Some(mapped) => {
                let value = self.check(cx, mapped, &ret)?;
                TirArm {
                    span,
                    pat: TirPat::Variant(prelude::ERR, Some(Box::new(TirPat::Wild))),
                    body: TirArmBody::Stmts(vec![TirStmt::Return(value)]),
                }
            }
        };
        let ok = self.ok_arm(cx, span, &s);
        Some(tx(s, span, TirKind::Match(bx(e), vec![ok, err_arm])))
    }

    fn or_fail(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        inner: &Expr,
        message: &Expr,
    ) -> Option<TirExpr> {
        let result = self.result_of(cx, inner, "or fail");
        let message_text = self.message(cx, message, "an `or fail` message");
        let ((e, s, _), message_text) = (result?, message_text?);
        // The report points at the `or fail` keywords
        let source = self.source(cx.m);
        let after = Span {
            start: inner.span().end,
            end: span.end,
        };
        let or = find_word(source, after, "or");
        let fail = find_word(
            source,
            Span {
                start: or.end,
                end: span.end,
            },
            "fail",
        );
        let keywords = Span {
            start: or.start,
            end: fail.end,
        };
        let ok = self.ok_arm(cx, span, &s);
        let err_arm = TirArm {
            span,
            pat: TirPat::Variant(prelude::ERR, Some(Box::new(TirPat::Wild))),
            body: TirArmBody::Stmts(vec![TirStmt::Fail {
                message: message_text,
                span: keywords,
            }]),
        };
        Some(tx(s, span, TirKind::Match(bx(e), vec![ok, err_arm])))
    }

    fn int_in(
        &mut self,
        cx: &mut FnCx,
        span: Span,
        source: &Expr,
        lo: &Expr,
        hi: Option<&Expr>,
    ) -> Option<TirExpr> {
        let src = self.synth(cx, source);
        let lo_v = self.fold_bound(cx.m, lo, &cx.scopes);
        let hi_v = match hi {
            Some(hi) => self.fold_bound(cx.m, hi, &cx.scopes),
            None => Some(i64::MAX),
        };
        let (src, lo_v, hi_v) = (src?, lo_v?, hi_v?);
        if lo_v > hi_v {
            self.report(
                cx.m,
                "L024",
                span,
                format!("empty range: {lo_v} is greater than {hi_v}"),
            );
            return None;
        }
        let s = &self.symbols;
        if !types::is_textual(s, &src.ty) && !types::is_int(s, &src.ty) {
            let shown = self.show(&src.ty);
            self.report(
                cx.m,
                "L020",
                source.span(),
                format!("the source must be `Text` or an integer, not `{shown}`"),
            );
            return None;
        }
        if let Some(v) = literal_int(source)
            && !(lo_v..=hi_v).contains(&v)
        {
            self.report(
                cx.m,
                "L024",
                source.span(),
                format!("`{v}` is already outside {lo_v} through {hi_v}"),
            );
            return None;
        }
        let ok = types::of_range(Range { lo: lo_v, hi: hi_v });
        let ty = Type::Result(Box::new(ok), Box::new(Type::Nominal(prelude::BOUNDS_ERROR)));
        let kind = match hi {
            Some(_) => TirKind::IntIn(bx(src), lo_v, hi_v),
            None => TirKind::IntAtLeast(bx(src), lo_v),
        };
        Some(tx(ty, span, kind))
    }
}

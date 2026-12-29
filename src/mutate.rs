//! `lingua check --mutate`: scores how much the examples pin down. Each mutant is one small
//! change to one function's TIR body, run against that function's examples and every package
//! example. One that fails kills the mutant; a survivor is a change no example notices.
//!
//! Only what the function's own source spells is changed: a folded `const` or a macro's
//! template has no operator or digits at its span, so it is left alone. So are the operands
//! of `log` and of resource operations, which no example observes.

use crate::ast::{Effect, Span};
use crate::check::{Checked, types};
use crate::eval;
use crate::tir::{
    CmpOp, Symbol, TirArm, TirArmBody, TirBody, TirExpr, TirFn, TirKind, TirModule, TirStmt,
};

/// Steps per example for a mutant, so one that loops forever dies soon.
const FUEL: u64 = 20_000;

/// What [`run`] found.
#[derive(Debug, PartialEq)]
pub struct Score {
    /// `path:line:column: survived: what changed`, in source order.
    pub survivors: Vec<String>,
    pub total: usize,
}

/// Mutates every function in the modules named on the command line, or those named `only`.
/// `main`, `primitive` bodies, and comptime-only functions are skipped. `None` when `only`
/// names nothing to mutate.
#[must_use]
pub fn run(checked: &Checked, only: Option<&str>) -> Option<Score> {
    let symbols = &checked.symbols;
    let mut score = Score {
        survivors: Vec::new(),
        total: 0,
    };
    let mut found = only.is_none();
    for (m, module) in checked.modules.iter().enumerate() {
        if !checked.requested.contains(&module.key) {
            continue;
        }
        for f in &module.functions {
            let name = symbols[f.id as usize].name.as_str();
            let TirBody::Stmts(body) = &f.body else {
                continue;
            };
            if name == "main" || comptime(symbols, f) || only.is_some_and(|only| only != name) {
                continue;
            }
            found = true;
            function(checked, (m, module), f, body, &mut score);
        }
    }
    found.then_some(score)
}

fn comptime(symbols: &[Symbol], f: &TirFn) -> bool {
    types::comptime_only(&f.ret)
        || f.params
            .iter()
            .any(|p| types::comptime_only(&symbols[*p as usize].ty))
        || f.effects
            .iter()
            .any(|e| matches!(e, Effect::ReadsNet | Effect::ReadsFs | Effect::ReadsCatalog))
}

fn function(
    checked: &Checked,
    (m, module): (usize, &TirModule),
    f: &TirFn,
    body: &[TirStmt],
    score: &mut Score,
) {
    // An example that already needs much of `FUEL` gets the usual limit, or running out would
    // count as noticing the change
    let fuel = if eval::passes(checked, m, f, f, FUEL / 2) {
        FUEL
    } else {
        eval::FUEL
    };
    let mut survivors = Vec::new();
    // ponytail: walks the body once per mutant, quadratic in its size; keep a path to each
    // site if a function ever has thousands
    for target in 0.. {
        let mut mutant = body.to_vec();
        let mut mutator = Mutator {
            symbols: &checked.symbols,
            source: &module.source,
            left: target,
            change: None,
        };
        mutator.block(&mut mutant);
        let Some((span, what)) = mutator.change else {
            break;
        };
        score.total += 1;
        let mutant = TirFn {
            id: f.id,
            span: f.span,
            effects: f.effects.clone(),
            params: f.params.clone(),
            ret: f.ret.clone(),
            body: TirBody::Stmts(mutant),
            examples: Vec::new(),
        };
        if eval::passes(checked, m, f, &mutant, fuel) {
            survivors.push((span.start.line, span.start.column, what));
        }
    }
    // Stable: two changes at one place stay in the order they were made
    survivors.sort_by_key(|(line, column, _)| (*line, *column));
    score.survivors.extend(
        survivors.into_iter().map(|(line, column, what)| {
            format!("{}:{line}:{column}: survived: {what}", module.path)
        }),
    );
}

/// Walks a body and makes the change numbered `left`.
struct Mutator<'a> {
    symbols: &'a [Symbol],
    source: &'a str,
    /// Changes to pass over first.
    left: usize,
    /// The change made: where, and what.
    change: Option<(Span, String)>,
}

impl Mutator<'_> {
    // Whether the change offered now is the one to make
    fn take(&mut self, span: Span, what: impl FnOnce() -> String) -> bool {
        if self.change.is_some() {
            return false;
        }
        if self.left > 0 {
            self.left -= 1;
            return false;
        }
        self.change = Some((span, what()));
        true
    }

    // Where `token` is, when it is what the source has before `span`, open parentheses aside
    fn before(&self, span: Span, token: &str) -> Option<Span> {
        let mut line = span.start.line;
        let mut width = span.start.column.saturating_sub(1);
        loop {
            let text: String = line_text(self.source, line).chars().take(width).collect();
            let text = text.trim_end_matches(|c: char| c.is_whitespace() || c == '(');
            if text.is_empty() {
                line = line.checked_sub(1).filter(|line| *line > 0)?;
                width = usize::MAX;
                continue;
            }
            let start = text.strip_suffix(token)?.chars().count() + 1;
            let at = |column| crate::lex::Location { line, column };
            return Some(Span {
                start: at(start),
                end: at(start + token.chars().count()),
            });
        }
    }

    // The operator between two operands, or the `+` of `+=`
    fn operator(&self, a: &TirExpr, b: &TirExpr, token: &str) -> Option<Span> {
        let at = match self.before(b.span, token) {
            None if token == "+" => self.before(b.span, "+="),
            at => at,
        }?;
        let place = |span: Span| (span.start.line, span.start.column);
        // Both operands of a macro's template have the span of its call
        (place(a.span) < place(at)).then_some(at)
    }

    fn block(&mut self, stmts: &mut [TirStmt]) {
        for stmt in stmts {
            match stmt {
                TirStmt::Let(_, e)
                | TirStmt::Set(_, e)
                | TirStmt::Return(e)
                | TirStmt::Expr(e)
                | TirStmt::Assert { cond: e, .. } => self.expr(e),
                TirStmt::Fail { .. } => {}
                TirStmt::If(cond, then, otherwise, _) => {
                    // Flipping `==` or `!=` below is the same mutant
                    let flipped = matches!(cond.kind, TirKind::Cmp(CmpOp::Eq | CmpOp::Ne, ..));
                    if !flipped
                        && self.before(cond.span, "if").is_some()
                        && self.take(cond.span, || "negated the 'if' condition".to_owned())
                    {
                        std::mem::swap(then, otherwise);
                    }
                    self.expr(cond);
                    self.block(then);
                    self.block(otherwise);
                }
                TirStmt::ForList(_, e, body) => {
                    self.expr(e);
                    self.block(body);
                }
                TirStmt::ForRange(_, low, high, body) => {
                    self.expr(low);
                    self.expr(high);
                    self.block(body);
                }
                TirStmt::WhileIs { body, .. } => self.block(body),
                TirStmt::Match(e, arms) => {
                    self.expr(e);
                    self.arms(arms);
                }
            }
        }
    }

    fn arms(&mut self, arms: &mut [TirArm]) {
        for arm in arms {
            match &mut arm.body {
                TirArmBody::Expr(e) => self.expr(e),
                TirArmBody::Stmts(stmts) => self.block(stmts),
            }
        }
    }

    fn exprs(&mut self, items: &mut [TirExpr]) {
        for e in items {
            self.expr(e);
        }
    }

    fn expr(&mut self, e: &mut TirExpr) {
        if let TirKind::Int(n) = e.kind {
            self.int(e, n);
            return;
        }
        self.swap(&mut e.kind);
        match &mut e.kind {
            TirKind::Add(a, b)
            | TirKind::Sub(a, b)
            | TirKind::Mul(a, b)
            | TirKind::Div(a, b)
            | TirKind::Rem(a, b)
            | TirKind::Cmp(_, a, b)
            | TirKind::Index {
                list: a, index: b, ..
            } => {
                self.expr(a);
                self.expr(b);
            }
            TirKind::Neg(a)
            | TirKind::Field(a, _)
            | TirKind::Variant(_, Some(a))
            | TirKind::IntIn(a, ..)
            | TirKind::IntAtLeast(a, _) => self.expr(a),
            TirKind::List(items)
            | TirKind::Record(_, items)
            | TirKind::Call(_, items)
            | TirKind::HostCall(_, items)
            | TirKind::Concat(items) => self.exprs(items),
            TirKind::Match(scrutinee, arms) => {
                self.expr(scrutinee);
                self.arms(arms);
            }
            TirKind::Let(bindings, body) => {
                for (_, e) in bindings {
                    self.expr(e);
                }
                self.expr(body);
            }
            // Nothing inside, comptime only, or not observed by an example
            TirKind::Int(_)
            | TirKind::Text(_)
            | TirKind::Bool(_)
            | TirKind::Nothing
            | TirKind::Local(_)
            | TirKind::Variant(_, None)
            | TirKind::ClockNow
            | TirKind::FsRead(_)
            | TirKind::CatalogColumns(_)
            | TirKind::TypeValue(_)
            | TirKind::TypeExpr(_)
            | TirKind::TypeList(_)
            | TirKind::TypeResult(..)
            | TirKind::Quote(..)
            | TirKind::ResourceCall(..)
            | TirKind::Log(_) => {}
        }
    }

    // Offers `n + 1` and `n - 1`, or only 1 for 0, where the literal's type holds them
    fn int(&mut self, e: &mut TirExpr, n: i64) {
        let written = eval::snippet(self.source, e.span);
        if written.split_whitespace().collect::<String>() != n.to_string() {
            return;
        }
        let range = types::range(self.symbols, &e.ty);
        let below = if n == 0 { None } else { n.checked_sub(1) };
        for to in [n.checked_add(1), below].into_iter().flatten() {
            if range.is_none_or(|r| (r.lo..=r.hi).contains(&to))
                && self.take(e.span, || format!("changed '{n}' to '{to}'"))
            {
                e.kind = TirKind::Int(to);
            }
        }
    }

    // Offers the other operator of a pair
    fn swap(&mut self, kind: &mut TirKind) {
        let (from, to, a, b) = match kind {
            TirKind::Add(a, b) => ("+", "-", a, b),
            TirKind::Sub(a, b) => ("-", "+", a, b),
            TirKind::Mul(a, b) => ("*", "/", a, b),
            TirKind::Div(a, b) => ("/", "*", a, b),
            TirKind::Cmp(op, a, b) => {
                let (from, to) = match op {
                    CmpOp::Lt => ("<", "<="),
                    CmpOp::Le => ("<=", "<"),
                    CmpOp::Gt => (">", ">="),
                    CmpOp::Ge => (">=", ">"),
                    CmpOp::Eq => ("==", "!="),
                    CmpOp::Ne => ("!=", "=="),
                };
                (from, to, a, b)
            }
            _ => return,
        };
        let Some(at) = self.operator(a, b, from) else {
            return;
        };
        if !self.take(at, || format!("changed '{from}' to '{to}'")) {
            return;
        }
        *kind = match std::mem::replace(kind, TirKind::Nothing) {
            TirKind::Add(a, b) => TirKind::Sub(a, b),
            TirKind::Sub(a, b) => TirKind::Add(a, b),
            TirKind::Mul(a, b) => TirKind::Div(a, b),
            TirKind::Div(a, b) => TirKind::Mul(a, b),
            TirKind::Cmp(op, a, b) => {
                let op = match op {
                    CmpOp::Lt => CmpOp::Le,
                    CmpOp::Le => CmpOp::Lt,
                    CmpOp::Gt => CmpOp::Ge,
                    CmpOp::Ge => CmpOp::Gt,
                    CmpOp::Eq => CmpOp::Ne,
                    CmpOp::Ne => CmpOp::Eq,
                };
                TirKind::Cmp(op, a, b)
            }
            other => other,
        };
    }
}

fn line_text(source: &str, line: usize) -> &str {
    source.lines().nth(line.saturating_sub(1)).unwrap_or("")
}

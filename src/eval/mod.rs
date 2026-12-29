//! The TIR interpreter and the function-example runner (docs/lingua1.md, Examples, Typed IR).
//! `crate::check` runs every function example on it after typechecking; a failing example is
//! a diagnostic. `compile.rs` turns the TIR into bytecode and `vm.rs` runs it; this file has
//! the values, the runner, and the entry points. The machine trusts the types on the TIR and
//! checks overflow, fuel, the heap, and scripts dynamically.
//!
//! Faults render through `crate::report`, the renderer the native binary's pre-rendered
//! reports come from, so the two engines print the same block (docs/build.md, Parity).
//!
//! Values differ from lingua1.md's listing in one way: nominal integers and text are plain
//! `Int` and `Text`. Both sides of every comparison have the same static type, so the
//! nominal id never decides an equality the checker has not already decided.

mod compile;
mod coverage;
mod profile;
#[cfg(test)]
mod tests;
mod vm;

use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::rc::Rc;
use std::sync::PoisonError;

use crate::ast::{Effect, Span};
use crate::check::Diagnostic;
use crate::tir::{
    ExampleKind, Symbol, SymbolId, TirExample, TirExpect, TirExpr, TirFn, TirModule, TirStmt, Type,
    prelude,
};
pub use coverage::{Coverage, CoverageReport, FnCoverage};
pub use profile::{Costs, RootCost, examples_table};
use vm::{Disk, Machine, Stdout, TextFiles};

/// Each product's field names and types, in declaration order.
pub(crate) type Fields = HashMap<SymbolId, Vec<(String, Type)>>;

/// Steps per example: one per expression evaluated, statement entered, or loop back-edge.
pub(crate) const FUEL: u64 = 100_000;
/// Live bytes per example, sized as the native heap would allocate them (docs/build.md, Value
/// representation). A block counts until its last reference drops, unlike in that bump heap.
const HEAP: usize = 64 << 20;
/// Nested user calls per example, reported as `L047`. A tail call replaces its caller, so it
/// does not nest.
const DEPTH: usize = 10_000;

/// A runtime value. The checker turns a folded comptime value back into literal TIR.
#[derive(Debug, Clone)]
pub(crate) enum Value {
    Int(i64),
    Text(Text),
    Bool(bool),
    Nothing,
    List(Items),
    Record(SymbolId, Items),
    /// Its payload is one item.
    Variant(SymbolId, Option<Items>),
    /// A comptime `Type`.
    Type(Rc<crate::provider::Generated<Type>>),
    /// A comptime `TypeExpr`, its names resolved to symbols where it was written, or a
    /// `Type::Pending` text from `type_from_text`.
    TypeExpr(Rc<Type>),
    /// A comptime `Expr`: a quoted tree, `unquote` already applied.
    Expr(Ast),
}

/// Bytes counted against one run's live heap until this drops. It holds that run's counter,
/// so a value that outlives its run does not touch the next one's.
#[derive(Debug)]
struct Charge {
    bytes: usize,
    live: Rc<Cell<usize>>,
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.live.set(self.live.get().saturating_sub(self.bytes));
    }
}

/// What a value's references share. `charge` is `None` for a constant or a value from
/// outside the run, which allocate nothing.
#[derive(Debug)]
struct Block<T> {
    data: T,
    charge: Option<Charge>,
}

/// A text, shared.
#[derive(Debug, Clone)]
pub(crate) struct Text(Rc<Block<String>>);

impl Text {
    fn new(data: String, charge: Option<Charge>) -> Self {
        Text(Rc::new(Block { data, charge }))
    }
}

impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0.data
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Text {}

impl PartialOrd for Text {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Text {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        str::cmp(self, other)
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Text::new(text.to_owned(), None)
    }
}

/// A value's children, shared. A recursive type can nest as deep as the heap allows, so
/// dropping a value, comparing two, rendering one ([`render`]), and finding where two
/// differ ([`diff_values`]) loop instead of recursing.
#[derive(Debug, Clone)]
pub(crate) struct Items(Rc<Block<Vec<Value>>>);

impl std::ops::Deref for Items {
    type Target = [Value];
    fn deref(&self) -> &[Value] {
        &self.0.data
    }
}

impl FromIterator<Value> for Items {
    fn from_iter<I: IntoIterator<Item = Value>>(items: I) -> Self {
        Items::new(items.into_iter().collect(), None)
    }
}

impl Items {
    fn new(data: Vec<Value>, charge: Option<Charge>) -> Self {
        Items(Rc::new(Block { data, charge }))
    }

    // The items, to write to, when nothing else holds them
    fn owned(&mut self) -> Option<&mut Vec<Value>> {
        Rc::get_mut(&mut self.0).map(|block| &mut block.data)
    }

    // How many items the block is charged for, when nothing else holds it
    fn room(&mut self) -> Option<usize> {
        let block = Rc::get_mut(&mut self.0)?;
        Some(block.charge.as_ref().map_or(0, |c| c.bytes / 8 - 1))
    }

    fn recharge(&mut self, charge: Option<Charge>) {
        if let Some(block) = Rc::get_mut(&mut self.0) {
            block.charge = charge;
        }
    }

    // Moves the children only this holds, and that have children, to `out`
    fn unlink(&mut self, out: &mut Vec<Items>) {
        let Some(block) = Rc::get_mut(&mut self.0) else {
            return;
        };
        for child in &mut block.data {
            if !child.children().is_empty()
                && let Value::List(items) | Value::Record(_, items) | Value::Variant(_, Some(items)) =
                    std::mem::replace(child, Value::Nothing)
            {
                out.push(items);
            }
        }
    }
}

impl Drop for Items {
    fn drop(&mut self) {
        let mut work = Vec::new();
        self.unlink(&mut work);
        while let Some(mut items) = work.pop() {
            items.unlink(&mut work);
        }
    }
}

impl Value {
    fn children(&self) -> &[Value] {
        match self {
            Value::List(items) | Value::Record(_, items) | Value::Variant(_, Some(items)) => items,
            _ => &[],
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        let mut work = Vec::new();
        let (mut a, mut b) = (self, other);
        loop {
            let same = match (a, b) {
                (Value::Int(a), Value::Int(b)) => a == b,
                (Value::Text(a), Value::Text(b)) => **a == **b,
                (Value::Bool(a), Value::Bool(b)) => a == b,
                (Value::Nothing, Value::Nothing) => true,
                (Value::List(a), Value::List(b)) => a.len() == b.len(),
                (Value::Record(a, x), Value::Record(b, y)) => a == b && x.len() == y.len(),
                (Value::Variant(a, x), Value::Variant(b, y)) => {
                    a == b && x.is_some() == y.is_some()
                }
                (Value::Type(a), Value::Type(b)) => a == b,
                (Value::TypeExpr(a), Value::TypeExpr(b)) => a == b,
                (Value::Expr(a), Value::Expr(b)) => a == b,
                _ => false,
            };
            if !same {
                return false;
            }
            work.extend(a.children().iter().zip(b.children()));
            match work.pop() {
                Some(pair) => (a, b) = pair,
                None => return true,
            }
        }
    }
}

/// A quoted tree. Equality is structural over the tree as source, so spans and layout do
/// not count (lingua1.md, Typed IR: `Expr` equality is not the user `==`).
#[derive(Debug, Clone)]
pub(crate) struct Ast(pub Rc<crate::ast::QuoteBody>);

impl PartialEq for Ast {
    fn eq(&self, other: &Self) -> bool {
        crate::ast::print::quote_body(&self.0) == crate::ast::print::quote_body(&other.0)
    }
}

/// Where a node is: a module index and a span in its source.
#[derive(Debug, Clone, Copy)]
struct At {
    module: usize,
    span: Span,
}

/// Why evaluation left the normal path.
#[derive(Debug)]
enum Stop {
    Exception {
        message: String,
        at: At,
    },
    Fault {
        code: &'static str,
        at: At,
    },
    Script {
        resource: String,
        at: At,
    },
    Heap(At),
    Depth(At),
    /// `L047` with its summary.
    Limit(At, String),
    /// `L064`: a statement filled an `unquote` hole in expression position.
    Splice(At),
    /// A call of a function this run was not given: unchecked, or skipped because its check
    /// had a diagnostic.
    Missing(SymbolId),
    /// A provider effect in a run that has no source root to perform it in.
    Skipped,
    Internal(String),
}

type Eval<T> = Result<T, Stop>;

fn internal(what: &str) -> Stop {
    Stop::Internal(what.to_owned())
}

const NOWHERE: Span = Span {
    start: crate::lex::Location { line: 0, column: 0 },
    end: crate::lex::Location { line: 0, column: 0 },
};

/// A module's printed path and source text, for reports.
#[derive(Clone, Copy)]
pub(crate) struct File<'a> {
    pub path: &'a str,
    pub source: &'a str,
}

/// The functions a run may call, each with the index of its module's [`File`].
pub(crate) type Functions<'a> = HashMap<SymbolId, (usize, &'a TirFn)>;

// A value as an example report prints it
fn render(symbols: &[Symbol], v: &Value) -> String {
    enum Piece<'v> {
        Value(&'v Value),
        Text(&'static str),
    }
    let mut out = String::new();
    let mut work = vec![Piece::Value(v)];
    while let Some(piece) = work.pop() {
        let v = match piece {
            Piece::Value(v) => v,
            Piece::Text(t) => {
                out.push_str(t);
                continue;
            }
        };
        let close = match v {
            Value::Int(n) => {
                out.push_str(&n.to_string());
                continue;
            }
            Value::Text(t) => {
                out.push_str(&quote(t));
                continue;
            }
            Value::Bool(b) => {
                out.push_str(&b.to_string());
                continue;
            }
            Value::Nothing => {
                out.push_str("nothing");
                continue;
            }
            Value::Type(generated) => {
                let (what, n, items) = match generated.as_ref() {
                    crate::provider::Generated::Record(f) => ("type", f.len(), "fields"),
                    crate::provider::Generated::Sum(v) => ("type", v.len(), "variants"),
                    crate::provider::Generated::Module(t) => ("module", t.len(), "types"),
                };
                let _ = write!(out, "{what} with {n} {items}");
                continue;
            }
            Value::TypeExpr(ty) => {
                out.push_str(&crate::check::types::show(symbols, ty));
                continue;
            }
            Value::Expr(ast) => {
                let body = crate::ast::print::quote_body(&ast.0);
                out.push_str(&crate::ast::quote::clean(&format!("quote({body})")));
                continue;
            }
            Value::List(_) => {
                out.push('[');
                "]"
            }
            Value::Record(id, _) | Value::Variant(id, _) => {
                out.push_str(&symbols[*id as usize].name);
                if matches!(v, Value::Variant(_, None)) {
                    continue;
                }
                out.push('(');
                ")"
            }
        };
        work.push(Piece::Text(close));
        for (i, child) in v.children().iter().enumerate().rev() {
            work.push(Piece::Value(child));
            if i > 0 {
                work.push(Piece::Text(", "));
            }
        }
    }
    out
}

/// Where two values of one type first differ, walking matching records (`at .field`), lists
/// (`at [i]`, or `length` when they differ in length), and the payloads of matching variants
/// (`at Variant`): `at PATH: expected X, got Y`. `None` when they are equal or differ at the
/// top, where the summary already shows both.
/// `fields` names each product's fields in declaration order.
pub(crate) fn diff_values(
    symbols: &[Symbol],
    fields: &Fields,
    expected: &Value,
    got: &Value,
) -> Option<String> {
    let first = |xs: &[Value], ys: &[Value]| xs.iter().zip(ys).position(|(x, y)| x != y);
    if expected == got {
        return None;
    }
    let mut path = String::new();
    let mut pair = (expected, got);
    // The pair differs, and `path` leads to them
    loop {
        pair = match pair {
            (Value::Record(a, xs), Value::Record(b, ys)) if a == b => {
                let i = first(xs, ys)?;
                let name = fields.get(a).and_then(|list| list.get(i));
                path.push('.');
                path.push_str(&name.map_or_else(|| i.to_string(), |(name, _)| name.clone()));
                (&xs[i], &ys[i])
            }
            (Value::List(xs), Value::List(ys)) if xs.len() != ys.len() => {
                let at = if path.is_empty() {
                    String::new()
                } else {
                    format!("at {path} ")
                };
                let (want, len) = (xs.len(), ys.len());
                return Some(format!("{at}length: expected {want}, got {len}"));
            }
            (Value::List(xs), Value::List(ys)) => {
                let i = first(xs, ys)?;
                let _ = write!(path, "[{i}]");
                (&xs[i], &ys[i])
            }
            (Value::Variant(a, Some(x)), Value::Variant(b, Some(y))) if a == b => {
                if !path.is_empty() {
                    path.push('.');
                }
                path.push_str(&symbols[*a as usize].name);
                (&x[0], &y[0])
            }
            _ if path.is_empty() => return None,
            (want, got) => {
                let (want, got) = (render(symbols, want), render(symbols, got));
                return Some(format!("at {path}: expected {want}, got {got}"));
            }
        };
    }
}

// The files a list of `TextFile`s writes, in list order
fn text_files(items: &[Value]) -> Eval<TextFiles> {
    let file = |item: &Value| match item {
        Value::Record(prelude::TEXT_FILE, fields) => match &fields[..] {
            [Value::Text(path), Value::Text(text)] => Ok((path.clone(), text.clone())),
            _ => Err(internal("a `TextFile` without two texts")),
        },
        v => Err(internal(&format!("expected a `TextFile`, found {v:?}"))),
    };
    items.iter().map(file).collect()
}

// The source text `span` covers on its first line
pub(crate) fn snippet(source: &str, span: Span) -> String {
    let line = source
        .lines()
        .nth(span.start.line.saturating_sub(1))
        .unwrap_or("");
    let end = if span.end.line == span.start.line {
        span.end.column
    } else {
        usize::MAX
    };
    line.chars()
        .skip(span.start.column.saturating_sub(1))
        .take(end.saturating_sub(span.start.column))
        .collect()
}

// A text value as a Lingua literal
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::from('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '{' => out.push_str("{{"),
            '}' => out.push_str("}}"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// The example's `->` line, from the arrow to the end of the expected value
fn arrow_span(source: &str, ex: &TirExample) -> Span {
    let lines: Vec<&str> = source.lines().collect();
    let arrow = (ex.span.start.line..=ex.span.end.line)
        .rev()
        .find_map(|line| {
            let text = lines.get(line.checked_sub(1)?)?;
            let indent = text.chars().take_while(|c| c.is_whitespace()).count();
            text.trim_start()
                .starts_with("->")
                .then(|| (line, indent, text.trim_end().chars().count()))
        });
    let Some((line, indent, width)) = arrow else {
        return ex.span;
    };
    let end = match &ex.expect {
        TirExpect::Value(e) if e.span.end.line == line => e.span.end.column,
        _ => width + 1,
    };
    let at = |column| crate::lex::Location { line, column };
    Span {
        start: at(indent + 1),
        end: at(end),
    }
}

impl<'a> Machine<'a> {
    // Records in `costs` what the root `name` at `at` used of its `FUEL`
    fn record(&self, costs: Option<&Costs>, at: At, name: String) {
        let Some(costs) = costs else {
            return;
        };
        costs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(RootCost {
                fuel: Reverse(FUEL - self.fuel),
                path: self.files[at.module].path.to_owned(),
                line: at.span.start.line,
                column: at.span.start.column,
                name,
            });
    }

    fn render(&self, v: &Value) -> String {
        render(self.symbols, v)
    }

    fn diagnostic(&self, code: &'static str, at: At, summary: String) -> Diagnostic {
        let file = self.files[at.module];
        Diagnostic::new(code, summary, file.path).at(file.source, at.span)
    }

    // Runs one function example in module `m`; `None` when it passes
    fn example(
        &mut self,
        m: usize,
        f: &'a TirFn,
        ex: &'a TirExample,
        fields: &Fields,
        fuel: u64,
    ) -> Option<Diagnostic> {
        self.reset(fuel);
        let result = self.call_example(m, f, ex);
        let label = &ex.label;
        let arrow = At {
            module: m,
            span: arrow_span(self.files[m].source, ex),
        };
        let summary = match (result, &ex.expect) {
            (Ok(got), TirExpect::Value(e)) => match self.eval(m, &[], Some(e)) {
                Ok(want) if want == got => return self.unwritten(label, arrow),
                Ok(want) => {
                    let summary = format!(
                        "example \"{label}\" expected {} got {}",
                        self.render(&want),
                        self.render(&got)
                    );
                    return Some(Diagnostic {
                        help: diff_values(self.symbols, fields, &want, &got),
                        ..self.diagnostic("L043", arrow, summary)
                    });
                }
                Err(stop) => return Some(self.stopped(label, arrow, stop)),
            },
            (Ok(got), TirExpect::Exception { message }) => (
                "L059",
                format!(
                    "example \"{label}\" expected exception \"{message}\" got {}",
                    self.render(&got)
                ),
            ),
            (Err(Stop::Exception { message: got, .. }), TirExpect::Exception { message })
                if got == *message =>
            {
                return self.unwritten(label, arrow);
            }
            (Err(Stop::Exception { message: got, .. }), TirExpect::Exception { message }) => (
                "L059",
                format!(
                    "example \"{label}\" expected exception \"{message}\" got exception \"{got}\""
                ),
            ),
            (Err(Stop::Exception { message, at }), TirExpect::Value(_)) => {
                let summary = format!(
                    "example \"{label}\" expected a value but raised exception \"{message}\" at {}",
                    self.place(at)
                );
                ("L057", summary)
            }
            // It calls a function whose check had a diagnostic, which already explains it
            (Err(Stop::Missing(_)), _) => return None,
            (Err(stop), _) => return Some(self.stopped(label, arrow, stop)),
        };
        Some(self.diagnostic(summary.0, arrow, summary.1))
    }

    // `L043` when the example left other output or files than its scripts say
    fn unwritten(&self, label: &str, arrow: At) -> Option<Diagnostic> {
        self.wrong_stdout(label, arrow)
            .or_else(|| self.wrong_files(label, arrow))
    }

    // At the first path, in text order, whose file differs
    fn wrong_files(&self, label: &str, arrow: At) -> Option<Diagnostic> {
        let (Some(want), Disk::Model(got)) = (&self.want_files, &self.disk) else {
            return None;
        };
        let path = want
            .keys()
            .chain(got.keys())
            .filter(|path| want.get(*path) != got.get(*path))
            .min()?;
        let shown = |files: &TextFiles| {
            let file = files.get(path).map(|text| quote(text));
            file.unwrap_or_else(|| "no file".to_owned())
        };
        let (want, got, path) = (shown(want), shown(got), quote(path));
        let summary = format!("example \"{label}\" expected {want} got {got} at path {path}");
        let help = format!("at fs.after[{path}]: expected {want}, got {got}");
        Some(self.diagnostic("L043", arrow, summary).help(help))
    }

    fn wrong_stdout(&self, label: &str, arrow: At) -> Option<Diagnostic> {
        let (Some(want), Stdout::Text(got)) = (&self.want_stdout, &self.stdout) else {
            return None;
        };
        if **want == **got {
            return None;
        }
        let (want, got) = (quote(want), quote(got));
        let summary = format!("example \"{label}\" expected {want} got {got}");
        let help = format!("at stdio.stdout: expected {want}, got {got}");
        Some(self.diagnostic("L043", arrow, summary).help(help))
    }

    // `path:line:column` of `at`
    fn place(&self, at: At) -> String {
        let file = self.files[at.module];
        format!(
            "{}:{}:{}",
            file.path, at.span.start.line, at.span.start.column
        )
    }

    // Runs one package example in module `m`: its statements, then the arrow; `None` when it
    // passes
    fn package_example(&mut self, m: usize, ex: &'a TirExample, fuel: u64) -> Option<Diagnostic> {
        self.reset(fuel);
        let label = &ex.label;
        let arrow = At {
            module: m,
            span: arrow_span(self.files[m].source, ex),
        };
        let arrow_value = match &ex.expect {
            TirExpect::Value(e) => Some(e),
            TirExpect::Exception { .. } => None,
        };
        let ran = self.eval(m, &ex.body, arrow_value);
        let (code, summary) = match (ran, &ex.expect) {
            (Err(Stop::Missing(_)), _) | (Ok(Value::Bool(true)), TirExpect::Value(_)) => {
                return None;
            }
            (Ok(_), TirExpect::Value(e)) => (
                "L056",
                format!(
                    "package example \"{label}\" evaluated to false: {}",
                    snippet(self.files[m].source, e.span)
                ),
            ),
            (Ok(_), TirExpect::Exception { message }) => (
                "L059",
                format!(
                    "package example \"{label}\" expected exception \"{message}\" but finished without raising"
                ),
            ),
            (Err(Stop::Exception { message: got, .. }), TirExpect::Exception { message })
                if got == *message =>
            {
                return None;
            }
            (Err(Stop::Exception { message: got, .. }), TirExpect::Exception { message }) => (
                "L059",
                format!(
                    "example \"{label}\" expected exception \"{message}\" got exception \"{got}\""
                ),
            ),
            (Err(Stop::Exception { message, at }), TirExpect::Value(_)) => (
                "L057",
                format!(
                    "example \"{label}\" expected a value but raised exception \"{message}\" at {}",
                    self.place(at)
                ),
            ),
            (Err(stop), _) => return Some(self.stopped(label, arrow, stop)),
        };
        Some(self.diagnostic(code, arrow, summary))
    }

    // The scripts, the inputs in source order, then the call
    fn call_example(&mut self, m: usize, f: &'a TirFn, ex: &'a TirExample) -> Eval<Value> {
        for (effect, script) in &ex.scripts {
            let name = match effect {
                Effect::Reads(resource) | Effect::Writes(resource) => resource,
                Effect::ReadsFs | Effect::WritesFs => "fs",
                _ => "clock",
            };
            let items = match &self.eval(m, &[], Some(script))? {
                Value::List(items) if name == "fs" => {
                    self.disk = Disk::Model(text_files(items)?);
                    continue;
                }
                Value::Record(prelude::FS_SCRIPT, fields) => {
                    let [Value::List(before), Value::List(after)] = &fields[..] else {
                        return Err(internal("an `FsScript` without two lists"));
                    };
                    self.disk = Disk::Model(text_files(before)?);
                    self.want_files = Some(text_files(after)?);
                    continue;
                }
                Value::List(items) => items.iter().cloned().collect(),
                Value::Text(stdin) => {
                    self.script_stdin(script.span, stdin)?;
                    continue;
                }
                Value::Record(prelude::STDIO_SCRIPT, fields) => {
                    let [Value::Text(stdin), Value::Text(stdout)] = &fields[..] else {
                        return Err(internal("a `StdioScript` without two texts"));
                    };
                    self.script_stdin(script.span, stdin)?;
                    self.want_stdout = Some(stdout.clone());
                    continue;
                }
                v => return Err(internal(&format!("expected a list, found {v:?}"))),
            };
            self.scripts.insert(name, items);
        }
        let mut inputs = HashMap::new();
        for (param, e) in &ex.inputs {
            inputs.insert(*param, self.eval(m, &[], Some(e))?);
        }
        let args = f
            .params
            .iter()
            .map(|p| inputs.remove(p))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| internal("an example input is missing"))?;
        self.call(f.id, args)
    }

    // The diagnostic for a comptime root, `what`, that stopped at `at`
    fn comptime_failed(&self, what: &str, at: At, stop: Stop) -> Diagnostic {
        match stop {
            Stop::Exception {
                message,
                at: raised,
            } => {
                let summary = format!(
                    "exception \"{message}\" aborted the comptime evaluation of {what} at {}",
                    self.place(raised)
                );
                let d = self.diagnostic("L058", at, summary);
                // `or fail` discarded the reason
                match &self.failed {
                    Some(failed) => d.help(failed),
                    None => d,
                }
            }
            Stop::Heap(at) => self.diagnostic(
                "L047",
                at,
                format!("the comptime evaluation of {what} exceeded the 64 MiB heap limit"),
            ),
            Stop::Depth(at) => self.diagnostic(
                "L047",
                at,
                format!(
                    "the comptime evaluation of {what} exceeded the call depth limit of {DEPTH}"
                ),
            ),
            stop => self.stopped(what, at, stop),
        }
    }

    // A fault, an exhausted script, a limit, or a bug, as the example's diagnostic
    fn stopped(&self, label: &str, arrow: At, stop: Stop) -> Diagnostic {
        match stop {
            Stop::Fault { code, at } => {
                let file = self.files[at.module];
                Diagnostic::fault(code, file.path, file.source, at.span)
            }
            Stop::Script { resource, at } => self.diagnostic(
                "L041",
                at,
                format!("example \"{label}\" ran out of script for `{resource}`"),
            ),
            Stop::Heap(at) => self.diagnostic(
                "L047",
                at,
                format!("example \"{label}\" exceeded the 64 MiB heap limit"),
            ),
            Stop::Depth(at) => self.diagnostic(
                "L047",
                at,
                format!("example \"{label}\" exceeded the call depth limit of {DEPTH}"),
            ),
            Stop::Limit(at, summary) => self.diagnostic("L047", at, summary),
            Stop::Splice(at) => self.diagnostic(
                "L064",
                at,
                "the splice is not a node the grammar can parse: an `unquote` in expression position holds a statement".into(),
            ),
            Stop::Exception { .. } | Stop::Missing(_) | Stop::Skipped => self.diagnostic(
                crate::check::NOT_YET,
                arrow,
                format!("internal error: example \"{label}\" stopped unexpectedly; this is a bug in lingua"),
            ),
            Stop::Internal(what) => self.diagnostic(
                crate::check::NOT_YET,
                arrow,
                format!("internal error in example \"{label}\": {what}; this is a bug in lingua"),
            ),
        }
    }
}

/// Runs every function example in the modules `runnable` accepts, in link order and then
/// source order, then their package examples the same way, and returns a diagnostic for each
/// one that fails. The functions in `skip` and every example that reaches one do not run.
/// What each example used is recorded in `costs`, and the branches they took in `coverage`.
pub(crate) fn run_examples(
    symbols: &[Symbol],
    modules: &[TirModule],
    skip: &HashSet<SymbolId>,
    fields: &Fields,
    runnable: &dyn Fn(&TirModule) -> bool,
    costs: Option<&Costs>,
    coverage: Option<&Coverage>,
) -> Vec<Diagnostic> {
    let mut machine = Machine::new(symbols, modules, skip);
    if coverage.is_some() {
        machine.track();
    }
    let run: Vec<(usize, &TirModule)> = modules
        .iter()
        .enumerate()
        .filter(|(_, m)| runnable(m))
        .collect();
    let mut out = Vec::new();
    for &(m, module) in &run {
        for f in module.functions.iter().filter(|f| !skip.contains(&f.id)) {
            for ex in &f.examples {
                if ex.kind == ExampleKind::Function {
                    out.extend(machine.example(m, f, ex, fields, FUEL));
                    let at = At {
                        module: m,
                        span: ex.span,
                    };
                    let name = &symbols[f.id as usize].name;
                    machine.record(costs, at, format!("{name} example \"{}\"", ex.label));
                }
            }
        }
    }
    for &(m, module) in &run {
        for ex in &module.examples {
            out.extend(machine.package_example(m, ex, FUEL));
            let at = At {
                module: m,
                span: ex.span,
            };
            machine.record(costs, at, format!("package example \"{}\"", ex.label));
        }
    }
    if let Some(coverage) = coverage {
        let functions = run.iter().flat_map(|(_, module)| &module.functions);
        coverage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(functions.filter_map(|f| machine.coverage(f)));
    }
    out
}

/// Whether every example of `f`, in module `m`, and every package example passes on `fuel`
/// steps each with `body` run in place of `f`. Stops at the first that fails.
pub(crate) fn passes(
    checked: &crate::check::Checked,
    m: usize,
    f: &TirFn,
    body: &TirFn,
    fuel: u64,
) -> bool {
    let mut machine = Machine::new(&checked.symbols, &checked.modules, &checked.skip);
    machine.replace(body);
    f.examples
        .iter()
        .all(|ex| machine.example(m, f, ex, &checked.fields, fuel).is_none())
        && checked.modules.iter().enumerate().all(|(m, module)| {
            module
                .examples
                .iter()
                .all(|ex| machine.package_example(m, ex, fuel).is_none())
        })
}

/// Why a probed call stopped.
#[derive(Debug)]
pub(crate) struct Failure {
    pub code: &'static str,
    /// The report `lingua run` would print.
    pub report: String,
}

impl Failure {
    /// Whether both are one finding: the same report, or the same limit, which stops
    /// different inputs at different places.
    pub fn same(&self, other: &Failure) -> bool {
        self.code == other.code
            && (matches!(self.code, "L042" | "L047") || self.report == other.report)
    }
}

/// Runs one call at a time for `lingua probe`, each with an example's fuel and heap.
pub(crate) struct Sandbox<'a>(Machine<'a>);

impl<'a> Sandbox<'a> {
    pub fn new(symbols: &'a [Symbol], modules: &'a [TirModule]) -> Self {
        Sandbox(Machine::new(symbols, modules, &HashSet::new()))
    }

    /// Calls `f`; `None` when it returns, whatever the value.
    pub fn call(&mut self, f: SymbolId, args: Vec<Value>) -> Option<Failure> {
        let machine = &mut self.0;
        machine.reset(FUEL);
        let stop = machine.call(f, args).err()?;
        if let Stop::Exception { message, at } = &stop {
            let file = machine.files[at.module];
            return Some(Failure {
                code: "L057",
                report: crate::report::exception(message, file.path, file.source, at.span),
            });
        }
        let (module, span) = machine
            .function(f)
            .map_or((0, NOWHERE), |(m, f)| (m, f.span));
        let d = machine.stopped("probe", At { module, span }, stop);
        Some(Failure {
            code: d.code,
            report: d.to_string(),
        })
    }
}

/// Why a comptime root has no value.
pub(crate) enum Unfolded {
    /// It called a function it was not given; check that one and fold again.
    Missing(SymbolId),
    /// It reached a provider effect, and `fold` was given nowhere to run one.
    Skipped,
    Failed(Box<Diagnostic>),
}

/// A comptime root: an expression, or the statements of a generative body or a package
/// `comptime` block (its value is what it `return`s, else `nothing`).
#[derive(Clone, Copy)]
pub(crate) enum Root<'t> {
    Expr(&'t TirExpr),
    Body(&'t [TirStmt], Span),
}

/// Evaluates the comptime root `root` in module `m` with fuel `100_000`: a `const` initializer,
/// a bound, a `comptime` expression, or a provider body, which `what` names for `L058`.
/// Provider effects run in the source root of `loaded`, and `calls` is the root's `http_get`
/// calls. What it used is recorded in `costs`.
///
/// # Errors
/// A missing function, an effect when `loaded` is `None`, or the root's fault (`L040`,
/// `L042`, `L076`, `L046`), exception (`L058`), or limit (`L047`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn fold(
    symbols: &[Symbol],
    files: Vec<File<'_>>,
    functions: Functions<'_>,
    loaded: Option<(&crate::check::Loaded, &crate::http::Calls)>,
    m: usize,
    root: Root<'_>,
    what: &str,
    costs: Option<&Costs>,
) -> Result<Value, Unfolded> {
    let mut machine = Machine::with(symbols, files, functions);
    machine.root = loaded;
    machine.reset(FUEL);
    let (ran, span) = match root {
        Root::Expr(e) => (machine.eval(m, &[], Some(e)), e.span),
        Root::Body(stmts, span) => (machine.eval(m, stmts, None), span),
    };
    let at = At { module: m, span };
    // The caller folds a root that is missing a function again, and a skipped one did not run
    if !matches!(ran, Err(Stop::Missing(_) | Stop::Skipped)) {
        machine.record(costs, at, what.to_owned());
    }
    ran.map_err(|stop| match stop {
        Stop::Missing(id) => Unfolded::Missing(id),
        Stop::Skipped => Unfolded::Skipped,
        stop => Unfolded::Failed(Box::new(machine.comptime_failed(what, at, stop))),
    })
}

/// Runs the function `entry` with no arguments as a comptime root with fuel `100_000`,
/// recording each argument passed to the resource op `submit`.
///
/// # Errors
/// The entry's fault, exception, or limit, as [`fold`] reports them.
pub(crate) fn run_compile_program(
    symbols: &[Symbol],
    modules: &[TirModule],
    entry: SymbolId,
    submit: SymbolId,
) -> Result<Vec<Value>, Box<Diagnostic>> {
    let mut machine = Machine::new(symbols, modules, &HashSet::new());
    let (module, span) = machine
        .function(entry)
        .map_or((0, NOWHERE), |(m, f)| (m, f.span));
    machine.reset(FUEL);
    machine.sink = Some((submit, Vec::new()));
    match machine.call(entry, Vec::new()) {
        Ok(_) => Ok(machine
            .sink
            .take()
            .map_or_default(|(_, submitted)| submitted)),
        Err(stop) => {
            let what = format!("`{}`", symbols[entry as usize].name);
            let at = At { module, span };
            Err(Box::new(machine.comptime_failed(&what, at, stop)))
        }
    }
}

/// Runs `main` with no arguments on the interpreter with `fuel` steps, and returns what the
/// native binary would write to stderr, with what it would write to stdout in call order;
/// `None` when `main` takes parameters. Its stdin is empty.
pub(crate) fn run_main(program: &crate::tir::TirProgram, fuel: u64) -> Option<String> {
    let main = program
        .modules
        .iter()
        .flat_map(|m| &m.functions)
        .find(|f| f.id == program.main)?;
    if !main.params.is_empty() {
        return None;
    }
    let config = RunConfig {
        argv: Vec::new(),
        program_name: String::new(),
        fuel: Some(fuel),
        live_clock: false,
        live_host: false,
        trace: false,
    };
    let help = "the playground stops `main` after this many steps so a loop cannot hang the page; a built binary has no fuel cap";
    Some(interpret_main(program, &config, help).0)
}

/// How `lingua run` runs `main`.
#[derive(Debug, Clone)]
pub struct RunConfig {
    /// `Process.args`: the arguments after `--`.
    pub argv: Vec<String>,
    /// `Process.program`: the path or module name given to `lingua run`.
    pub program_name: String,
    /// The step cap; `None` is unlimited, like the native binary.
    pub fuel: Option<u64>,
    /// `clock.now` reads the host's Unix seconds.
    pub live_clock: bool,
    /// `stdio` acts on the process's stdin and stdout, `fs` on the host's files, and `log` writes
    /// each line to stderr as it runs. Otherwise stdin is empty, what `stdio` and `log` write is
    /// buffered in call order, and `fs` is refused.
    pub live_host: bool,
    /// Adds a table of what each function used after everything else.
    pub trace: bool,
}

/// Runs a linked program's `main` on the interpreter as `config` says, passing a `Process`
/// built from the host when `main` takes one. Returns the text not already streamed
/// (the buffered logs and output, then the exception or fault report, then the trace) and the exit status:
/// `main`'s integer or 0 when it returns, 1 on an exception or fault.
#[must_use]
pub fn run(program: &crate::tir::TirProgram, config: &RunConfig) -> (String, u8) {
    let help = "`--fuel` stops `main` after this many steps; omit it to run without a cap, like a built binary";
    interpret_main(program, config, help)
}

// Unix seconds now, clamped to `Int`; 0 before 1970
fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

// The `Process` the native runtime would fill for `config`
fn process(config: &RunConfig) -> Value {
    let text = |t: &str| Value::Text(t.into());
    let args = config.argv.iter().map(|a| text(a)).collect();
    let parallelism = std::thread::available_parallelism()
        .map_or(1, |n| i64::try_from(n.get()).unwrap_or(i64::MAX));
    let thread = Value::Record(
        prelude::THREAD,
        [Value::Int(1), text("main")].into_iter().collect(),
    );
    Value::Record(
        prelude::PROCESS,
        [
            text(&config.program_name),
            Value::List(args),
            text(std::env::consts::OS),
            text(std::env::consts::ARCH),
            Value::Int(i64::from(std::process::id())),
            thread,
            Value::Int(parallelism),
        ]
        .into_iter()
        .collect(),
    )
}

/// `50_000_000`, matching the `100_000` spelling in the `L042` catalog line.
fn fuel_digits(fuel: u64) -> String {
    let raw = fuel.to_string();
    let mut out = String::new();
    for (index, ch) in raw.chars().enumerate() {
        if index > 0 && (raw.len() - index).is_multiple_of(3) {
            out.push('_');
        }
        out.push(ch);
    }
    out
}

// The process's stdin and stdout with nothing between a write and the system call.
// `std::io::Stdin` and `Stdout` also hide a descriptor that is not open for reading or writing
#[cfg(unix)]
fn host_stdio() -> std::io::Result<(Box<dyn BufRead>, Box<dyn Write>)> {
    use std::os::fd::AsFd;
    let stdin = std::io::stdin().as_fd().try_clone_to_owned()?;
    let stdout = std::io::stdout().as_fd().try_clone_to_owned()?;
    let (stdin, stdout) = (std::fs::File::from(stdin), std::fs::File::from(stdout));
    Ok((Box::new(std::io::BufReader::new(stdin)), Box::new(stdout)))
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn host_stdio() -> std::io::Result<(Box<dyn BufRead>, Box<dyn Write>)> {
    Ok((
        Box::new(std::io::stdin().lock()),
        Box::new(std::io::stdout()),
    ))
}

fn interpret_main(
    program: &crate::tir::TirProgram,
    config: &RunConfig,
    fuel_help: &str,
) -> (String, u8) {
    let mut machine = Machine::new(&program.symbols, &program.modules, &HashSet::new());
    machine.live_clock = config.live_clock;
    machine.stream_logs = config.live_host;
    let Some((_, f)) = machine.function(program.main) else {
        return ("internal error: the program has no `main`\n".to_owned(), 1);
    };
    let args = if f.params.is_empty() {
        Vec::new()
    } else {
        vec![process(config)]
    };
    let fuel = config.fuel.unwrap_or(u64::MAX);
    machine.reset(fuel);
    machine.stdout = Stdout::Logs;
    machine.disk = Disk::Refused;
    if config.live_host {
        machine.disk = Disk::Host;
        let (stdin, stdout) = match host_stdio() {
            Ok(streams) => streams,
            Err(error) => return (format!("error: cannot open stdin and stdout: {error}\n"), 1),
        };
        (machine.stdin, machine.stdout) = (stdin, Stdout::Host(stdout));
    }
    machine.trace(config.trace);
    let result = machine.call(f.id, args);
    let exit = match &result {
        // The checker keeps `main`'s integer in `0 through 255` (`L075`)
        Ok(Value::Int(code)) => u8::try_from(*code).unwrap_or(1),
        Ok(_) => 0,
        Err(_) => 1,
    };
    let module = |at: At| &program.modules[at.module];
    let tail = match result {
        Ok(_) => String::new(),
        Err(Stop::Exception { message, at }) => {
            crate::report::exception(&message, &module(at).path, &module(at).source, at.span)
        }
        Err(Stop::Fault { code, at }) => {
            let file = module(at);
            if code == "L042" {
                // Examples and comptime roots use the catalog's 100_000. `main` is given
                // its own budget, and the native binary has none.
                let header = format!("fault L042: fuel exceeded ({} steps)", fuel_digits(fuel));
                crate::report::block(
                    &header,
                    &file.path,
                    Some((at.span, crate::report::line_of(&file.source, at.span))),
                    Some(fuel_help),
                )
            } else {
                crate::report::fault(code, &file.path, &file.source, Some(at.span))
            }
        }
        // As the native binary, which does not know which allocation failed
        Err(Stop::Heap(_)) => crate::report::fault("L047", "", "", None),
        Err(stop) => format!("{stop:?}\n"),
    };
    let logs = std::mem::take(&mut machine.logs);
    (logs + &tail + &machine.trace_table(), exit)
}

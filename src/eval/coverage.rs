//! Which branches the examples took: `lingua check --coverage`.
//!
//! With a [`CoverageTracker`], `compile.rs` puts one `Op::Cover` at the start of each branch
//! of a function. Without one it emits none, so an ordinary run pays nothing.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use super::profile::columns;
use super::quote;
use crate::ast::Span;
use crate::report::push_json_string;
use crate::tir::{Symbol, TirPat};

/// An index into [`CoverageTracker`]'s branches.
pub(super) type BranchId = u32;

/// What takes a branch.
#[derive(Debug, Clone, Copy)]
pub(super) enum BranchKind<'a> {
    Then,
    Else,
    /// The condition was false and there is no `else`.
    NoElse,
    /// `or return` and `or fail` are an `Ok` arm and an `Err` arm.
    Arm(&'a TirPat),
    WhileEntered,
    /// The loop ended before its first iteration.
    WhileSkipped,
}

impl BranchKind<'_> {
    fn show(self, symbols: &[Symbol]) -> String {
        match self {
            BranchKind::Then => "`if` branch".to_owned(),
            BranchKind::Else => "`else` branch".to_owned(),
            BranchKind::NoElse => "implicit `else` branch".to_owned(),
            BranchKind::Arm(pat) => format!("match arm {}", show_pat(symbols, pat)),
            BranchKind::WhileEntered => "`while` body".to_owned(),
            BranchKind::WhileSkipped => "skipped `while` body".to_owned(),
        }
    }
}

// A pattern as an arm's name. A payload that is only a binder or `_` is left out.
fn show_pat(symbols: &[Symbol], pat: &TirPat) -> String {
    let name = |id: u32| symbols[id as usize].name.clone();
    match pat {
        TirPat::Wild => "_".to_owned(),
        TirPat::Bind(id) => name(*id),
        TirPat::Variant(id, inner) => match inner.as_deref() {
            None | Some(TirPat::Wild | TirPat::Bind(_)) => name(*id),
            Some(inner) => format!("{}({})", name(*id), show_pat(symbols, inner)),
        },
        TirPat::LitInt(n) => n.to_string(),
        TirPat::LitText(text) => quote(text),
        TirPat::List(items) => {
            let items: Vec<String> = items.iter().map(|p| show_pat(symbols, p)).collect();
            format!("[{}]", items.join(", "))
        }
    }
}

#[derive(Debug)]
struct Branch<'a> {
    /// The index in `Code.fns` of the function it is in.
    function: u32,
    kind: BranchKind<'a>,
    span: Span,
    hit: bool,
}

/// The branches of every function compiled so far, and which ones ran.
#[derive(Debug, Default)]
pub(super) struct CoverageTracker<'a> {
    branches: Vec<Branch<'a>>,
}

impl<'a> CoverageTracker<'a> {
    pub fn add(&mut self, function: u32, kind: BranchKind<'a>, span: Span) -> BranchId {
        let branch = Branch {
            function,
            kind,
            span,
            hit: false,
        };
        super::compile::push(&mut self.branches, branch)
    }

    pub fn hit(&mut self, id: BranchId) {
        self.branches[id as usize].hit = true;
    }

    /// The branches of `fns[function]` in source order.
    pub fn of(&self, function: u32, symbols: &[Symbol]) -> Vec<BranchCoverage> {
        let mut out: Vec<BranchCoverage> = self
            .branches
            .iter()
            .filter(|b| b.function == function)
            .map(|b| BranchCoverage {
                kind: b.kind.show(symbols),
                line: b.span.start.line,
                column: b.span.start.column,
                hit: b.hit,
            })
            .collect();
        out.sort_by_key(|b| (b.line, b.column));
        out
    }
}

#[derive(Debug, Clone)]
pub(super) struct BranchCoverage {
    kind: String,
    line: usize,
    column: usize,
    hit: bool,
}

/// One function's branches.
#[derive(Debug, Clone)]
pub struct FnCoverage {
    pub(super) path: String,
    pub(super) line: usize,
    pub(super) name: String,
    /// It has no examples, as `main` may, so it does not count.
    pub(super) skipped: bool,
    pub(super) branches: Vec<BranchCoverage>,
}

impl FnCoverage {
    fn covered(&self) -> usize {
        self.branches.iter().filter(|b| b.hit).count()
    }
}

/// Where a check records which branches its examples took, when `check::Options` has one.
pub type Coverage = Arc<Mutex<Vec<FnCoverage>>>;

/// What `check --coverage` prints: every function that has a branch, by path and then source
/// order.
#[derive(Debug)]
pub struct CoverageReport {
    functions: Vec<FnCoverage>,
    pub covered: usize,
    pub total: usize,
}

// Rounded down, so only full coverage is 100
fn percent(covered: usize, total: usize) -> usize {
    (covered * 100).checked_div(total).unwrap_or(100)
}

impl CoverageReport {
    #[must_use]
    pub fn new(coverage: &Coverage) -> Self {
        let mut functions = coverage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        functions.retain(|f| !f.branches.is_empty());
        functions.sort_by(|a, b| (&a.path, a.line, &a.name).cmp(&(&b.path, b.line, &b.name)));
        // A module that `build.lf` imports is checked with it and again with the package
        functions.dedup_by(|again, first| {
            let same =
                (&again.path, again.line, &again.name) == (&first.path, first.line, &first.name);
            if same {
                for (a, b) in first.branches.iter_mut().zip(&again.branches) {
                    a.hit |= b.hit;
                }
            }
            same
        });
        let counted = || functions.iter().filter(|f| !f.skipped);
        CoverageReport {
            covered: counted().map(FnCoverage::covered).sum(),
            total: counted().map(|f| f.branches.len()).sum(),
            functions,
        }
    }

    /// The share of branches covered, rounded down; 100 when there are none.
    #[must_use]
    pub fn percent(&self) -> usize {
        percent(self.covered, self.total)
    }

    fn uncovered(&self) -> impl Iterator<Item = (&FnCoverage, &BranchCoverage)> {
        self.functions
            .iter()
            .filter(|f| !f.skipped)
            .flat_map(|f| f.branches.iter().filter(|b| !b.hit).map(move |b| (f, b)))
    }

    /// The totals, a row per function, and a line per uncovered branch.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = format!(
            "coverage: {} of {} branches ({}%)\n",
            self.covered,
            self.total,
            self.percent()
        );
        if self.functions.is_empty() {
            return out;
        }
        let rows: Vec<([String; 2], String)> = self
            .functions
            .iter()
            .map(|f| {
                let name = format!("{} in {}", f.name, f.path);
                if f.skipped {
                    let cells = ["skipped".to_owned(), "-".to_owned()];
                    return (cells, format!("{name} (no examples)"));
                }
                let (covered, total) = (f.covered(), f.branches.len());
                let share = format!("{}%", percent(covered, total));
                ([format!("{covered}/{total}"), share], name)
            })
            .collect();
        out.push_str(&columns(["branches", "percent"], "function", &rows));
        for (f, b) in self.uncovered() {
            let _ = writeln!(
                out,
                "uncovered {} in {} at {}:{}:{}",
                b.kind, f.name, f.path, b.line, b.column
            );
        }
        out
    }

    /// The same as [`CoverageReport::text`], as one JSON object.
    #[must_use]
    pub fn json(&self) -> String {
        let string = |text: &str| {
            let mut out = String::new();
            push_json_string(&mut out, text);
            out
        };
        let counts = |covered: usize, total: usize| {
            format!(
                "\"covered\":{covered},\"total\":{total},\"percent\":{}",
                percent(covered, total)
            )
        };
        let functions: Vec<String> = self
            .functions
            .iter()
            .map(|f| {
                format!(
                    "{{\"name\":{},\"path\":{},\"skipped\":{},{}}}",
                    string(&f.name),
                    string(&f.path),
                    f.skipped,
                    counts(f.covered(), f.branches.len())
                )
            })
            .collect();
        let uncovered: Vec<String> = self
            .uncovered()
            .map(|(f, b)| {
                format!(
                    "{{\"kind\":{},\"function\":{},\"path\":{},\"line\":{},\"col\":{}}}",
                    string(&b.kind),
                    string(&f.name),
                    string(&f.path),
                    b.line,
                    b.column
                )
            })
            .collect();
        format!(
            "{{{},\"functions\":[{}],\"uncovered\":[{}]}}",
            counts(self.covered, self.total),
            functions.join(","),
            uncovered.join(",")
        )
    }
}

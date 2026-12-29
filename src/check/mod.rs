//! The binder and typechecker (docs/lingua1.md, Module and file model, Name resolution, Types,
//! Effects): a package of parsed modules in, the typed IR in `crate::tir` out.
//!
//! Comptime roots (`const`, `comptime`, bounds) fold on `crate::eval` as the checker reaches
//! them; each use of a folded value is literal TIR. Function examples, then package examples,
//! run on the same interpreter when their module and its imports checked clean.
//!
//! Generative types and package `comptime` blocks expand first in each module
//! (`generative.rs`), under the `provided/` cache policy, to ordinary product declarations.
//!
//! A macro call (a function that returns `Expr`) splices into the caller's body before the
//! caller's check goes on (`splice.rs`); the macro itself is comptime only and is not linked.
//!
//! What the checker does not support yet is reported as `error: ... not supported yet` rather
//! than guessed at. Such a diagnostic does not stop the module's examples,
//! only those of functions whose check had a diagnostic or met the unsupported declaration, and
//! of examples that call them.

mod body;
mod catalog;
mod comptime;
mod decl;
mod generative;
mod header;
mod pack;
mod package;
mod pattern;
mod query;
mod splice;
pub(crate) mod types;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::path::PathBuf;
use std::sync::Arc;

use crate::ast::Span;
use crate::report;
use crate::tir::{HostOperation, SymbolId, SymbolKind, TirModule, TirProgram, Type};

pub use catalog::explain;
pub use header::header;
pub use pack::pack;
pub(crate) use pack::sees;
pub use package::{Cache, Options, is_module_key, resolve};
pub(crate) use package::{Loaded, Parse, parse_module};
pub use query::{Analysis, analyze};

/// The code for a construct that is legal Lingua but that this checker cannot handle yet.
/// Not an `L` code.
pub const NOT_YET: &str = "error";

/// A machine-applicable fix: replace `span` (end exclusive, as a diagnostic's) in `path` with
/// `replacement`. An empty span inserts.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub path: String,
    pub span: Span,
    pub replacement: String,
    pub title: String,
}

/// One issue: code, summary, where, an optional `help:` line, and any mechanical fixes.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub summary: String,
    /// The path relative to the source root (`order.lf`), or the path as given.
    pub path: String,
    pub span: Option<Span>,
    /// The source line the span starts on.
    pub line: String,
    pub help: Option<String>,
    /// A runtime fault (`L040`, `L042`, `L046`, `L076`): rendered as `fault CODE: summary`.
    pub fault: bool,
    /// Unambiguous fixes for `lingua check --format json`; the text report does not show them.
    pub edits: Vec<Edit>,
}

impl Diagnostic {
    #[must_use]
    pub fn new(code: &'static str, summary: impl Into<String>, path: &str) -> Self {
        Diagnostic {
            code,
            summary: summary.into(),
            path: path.to_owned(),
            span: None,
            line: String::new(),
            help: None,
            fault: false,
            edits: Vec::new(),
        }
    }

    /// The fault report for `code` at `span`, the block `crate::report::fault` renders.
    #[must_use]
    pub fn fault(code: &'static str, path: &str, source: &str, span: Span) -> Self {
        Diagnostic {
            fault: true,
            ..Diagnostic::new(code, report::fault_summary(code), path).at(source, span)
        }
    }

    /// Points the diagnostic at `span` in `source`.
    #[must_use]
    pub fn at(self, source: &str, span: Span) -> Self {
        Diagnostic {
            span: Some(span),
            line: report::line_of(source, span).to_owned(),
            ..self
        }
    }

    #[must_use]
    pub fn help(self, help: impl Into<String>) -> Self {
        Diagnostic {
            help: Some(help.into()),
            ..self
        }
    }

    #[must_use]
    pub fn edit(mut self, edit: Edit) -> Self {
        self.edits.push(edit);
        self
    }

    /// A parser or lexer diagnostic, which has a position but no extent.
    #[must_use]
    pub fn from_parse(d: &crate::parse::Diagnostic, path: &str, source: &str) -> Self {
        let span = Span {
            start: d.location,
            end: d.location,
        };
        Diagnostic {
            code: d.code,
            summary: d.message.clone(),
            path: path.to_owned(),
            span: Some(span),
            line: report::line_of(source, span).to_owned(),
            help: d.help.clone(),
            fault: false,
            edits: Vec::new(),
        }
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let at = self.span.map(|span| (span, self.line.as_str()));
        let fault = if self.fault { "fault " } else { "" };
        f.write_str(&report::block(
            &format!("{fault}{}: {}", self.code, self.summary),
            &self.path,
            at,
            self.help.as_deref(),
        ))
    }
}

/// `diagnostics` as the JSON array `lingua check --format json` prints, one object per line:
/// `code`, `kind` (`error` or `fault`), `summary`, `path`, `span` (or `null`), `help` (or
/// `null`), and `edits`. Lines and columns are 1-based; an end column is exclusive.
#[must_use]
pub fn json(diagnostics: &[Diagnostic]) -> String {
    use std::fmt::Write;
    fn range(out: &mut String, span: Span) {
        let _ = write!(
            out,
            "\"start_line\":{},\"start_col\":{},\"end_line\":{},\"end_col\":{}",
            span.start.line, span.start.column, span.end.line, span.end.column
        );
    }
    let objects: Vec<String> = diagnostics
        .iter()
        .map(|d| {
            let mut out = String::from("{\"code\":");
            report::push_json_string(&mut out, d.code);
            out.push_str(if d.fault {
                ",\"kind\":\"fault\",\"summary\":"
            } else {
                ",\"kind\":\"error\",\"summary\":"
            });
            report::push_json_string(&mut out, &d.summary);
            out.push_str(",\"path\":");
            report::push_json_string(&mut out, &d.path);
            out.push_str(",\"span\":");
            match d.span {
                Some(span) => {
                    out.push('{');
                    range(&mut out, span);
                    out.push('}');
                }
                None => out.push_str("null"),
            }
            out.push_str(",\"help\":");
            match &d.help {
                Some(help) => report::push_json_string(&mut out, help),
                None => out.push_str("null"),
            }
            out.push_str(",\"edits\":[");
            for (i, edit) in d.edits.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str("{\"path\":");
                report::push_json_string(&mut out, &edit.path);
                out.push(',');
                range(&mut out, edit.span);
                out.push_str(",\"replacement\":");
                report::push_json_string(&mut out, &edit.replacement);
                out.push_str(",\"title\":");
                report::push_json_string(&mut out, &edit.title);
                out.push('}');
            }
            out.push_str("]}");
            out
        })
        .collect();
    format!("[{}]", objects.join(",\n"))
}

/// Why a check produced nothing to build.
#[derive(Debug, PartialEq)]
pub enum Error {
    /// Exit 2: not a Lingua diagnostic.
    Usage(String),
    /// Exit 1, sorted by path, position, and code, and capped at 100 per file.
    Diagnostics(Vec<Diagnostic>),
}

/// A checked package: every module in `paths` and its import closure.
#[derive(Debug)]
pub struct Checked {
    pub symbols: Vec<crate::tir::Symbol>,
    /// Imports before importers.
    pub modules: Vec<TirModule>,
    /// The keys of the modules named on the command line, closure excluded.
    pub requested: Vec<String>,
    /// Each call of a user resource in the residue: the operation, and the call's module and span.
    resource_calls: Vec<(SymbolId, String, Span)>,
    /// Functions whose examples do not run (see the module docs).
    pub(crate) skip: HashSet<SymbolId>,
    /// Each product's fields in declaration order.
    pub(crate) fields: std::collections::HashMap<SymbolId, Vec<(String, Type)>>,
    /// Each resource operation's parameters in signature order; its symbol has the return type.
    op_params: HashMap<SymbolId, Vec<(String, Type)>>,
    /// Folded consts as literal TIR.
    consts: std::collections::HashMap<SymbolId, crate::tir::TirExpr>,
    /// Expansions: module index, the generated name's span, the name, and what it expanded to.
    generated: Vec<(usize, Span, String, crate::provider::Generated)>,
    /// Macro calls and the trees that replaced them.
    spliced: Vec<splice::Splice>,
    /// Comptime roots: module index, the root's span, and its value as literal TIR.
    folded: Vec<(usize, Span, crate::tir::TirExpr)>,
    /// What each checked span is, for [`Analysis`].
    notes: Vec<query::Note>,
    /// Symbols whose declaration has a diagnostic; their types mean nothing.
    poisoned: HashSet<SymbolId>,
}

/// `lingua check`: loads `paths` (default `.`) and their import closure and typechecks them.
///
/// # Errors
/// A usage error, or every diagnostic.
/// A source root's `build.lf` is checked too, as [`compile_program`].
pub fn check(paths: &[PathBuf], options: &Options) -> Result<Checked, Error> {
    Package::load(paths, options, &parse_module)?
        .check()
        .map_err(Error::Diagnostics)
}

/// What one check reads: the modules `paths` name with their import closure, and the source
/// root's `build.lf` with its own.
#[derive(Debug)]
pub(crate) struct Package {
    modules: Loaded,
    program: Option<Loaded>,
}

/// What [`check`] and then [`link`] make of a [`Package`].
#[derive(Debug, Clone)]
pub(crate) enum Verdict {
    /// The package does not check.
    Unchecked(Vec<Diagnostic>),
    /// It checks and breaks a link-set rule.
    Unlinked(Vec<Diagnostic>),
    Linked(Arc<TirProgram>),
}

impl Package {
    /// # Errors
    /// A usage error: a path that does not exist, or paths that imply different roots.
    pub fn load(paths: &[PathBuf], options: &Options, parse: Parse) -> Result<Self, Error> {
        Ok(Self {
            modules: package::load(paths, options, parse)?,
            program: package::load_compile_program(paths, options, parse)?,
        })
    }

    /// See [`Loaded::inputs`].
    pub fn inputs(&self) -> impl Hash {
        (
            self.modules.inputs(),
            self.program.as_ref().map(Loaded::inputs),
        )
    }

    /// See [`Loaded::live`].
    pub fn live(&self) -> bool {
        self.modules.live() || self.program.as_ref().is_some_and(Loaded::live)
    }

    fn check(&self) -> Result<Checked, Vec<Diagnostic>> {
        let checked = check_loaded(&self.modules);
        let program = match &self.program {
            Some(program) => check_program(program).map(drop),
            None => Ok(()),
        };
        match (checked, program) {
            (Err(mut a), Err(b)) => {
                a.extend(b);
                Err(finish(a))
            }
            (Err(e), Ok(())) | (Ok(_), Err(e)) => Err(e),
            (Ok(checked), Ok(())) => Ok(checked),
        }
    }

    pub fn verdict(&self) -> Verdict {
        Verdict::of(self.check(), &self.modules)
    }
}

impl Verdict {
    fn of(checked: Result<Checked, Vec<Diagnostic>>, loaded: &Loaded) -> Self {
        match checked.map(|checked| link_checked(checked, loaded)) {
            Err(diagnostics) => Self::Unchecked(diagnostics),
            Ok(Err(diagnostics)) => Self::Unlinked(diagnostics),
            Ok(Ok(program)) => Self::Linked(Arc::new(program)),
        }
    }

    /// For one source buffer, with no source root: the playground's input.
    pub fn of_source(key: &str, source: &str) -> Self {
        let loaded = package::load_memory(key, source);
        Self::of(check_loaded(&loaded), &loaded)
    }
}

/// A checked `build.lf`: what the interpreter runs, and the names it decodes submissions by.
#[derive(Debug)]
pub struct CompileProgram {
    pub symbols: Vec<crate::tir::Symbol>,
    /// Imports before importers; `build` last.
    pub modules: Vec<TirModule>,
    /// The entry, `fn main() -> Nothing` with `writes build`.
    pub main: SymbolId,
    /// The `build.submit` operation.
    pub submit: SymbolId,
    pub job: SymbolId,
    pub profile: SymbolId,
}

/// Checks the `build.lf` of the source root `paths` names, if it has one. It is checked, not
/// linked: exactly one `main` (`L074`) with no parameters (`L075`) and `writes build` (`L025`).
///
/// # Errors
/// A usage error, or every diagnostic.
pub fn compile_program(
    paths: &[PathBuf],
    options: &Options,
) -> Result<Option<CompileProgram>, Error> {
    let Some(loaded) = package::load_compile_program(paths, options, &parse_module)? else {
        return Ok(None);
    };
    check_program(&loaded).map(Some).map_err(Error::Diagnostics)
}

fn check_program(loaded: &Loaded) -> Result<CompileProgram, Vec<Diagnostic>> {
    decl::compile_entry(check_loaded(loaded)?).map_err(finish)
}

/// Checks one module already in memory. Same rules as [`check`], including examples.
fn check_loaded(loaded: &Loaded) -> Result<Checked, Vec<Diagnostic>> {
    let (checked, diagnostics) = check_all(loaded);
    if diagnostics.is_empty() {
        Ok(checked)
    } else {
        Err(diagnostics)
    }
}

// [`check_loaded`], with what checked even when there are diagnostics
fn check_all(loaded: &Loaded) -> (Checked, Vec<Diagnostic>) {
    let mut diagnostics = loaded.diagnostics.clone();
    let (checked, mut more) = decl::check_package(loaded);
    let runnable = runnable(loaded, &more);
    more.extend(crate::eval::run_examples(
        &checked.symbols,
        &checked.modules,
        &checked.skip,
        &checked.fields,
        &|module| runnable.contains(&module.key),
        loaded.costs.as_ref(),
        loaded.coverage.as_ref(),
    ));
    diagnostics.extend(more);
    (checked, finish(diagnostics))
}

/// `lingua expand`: the same fixed point and cache policy as [`check`], without the examples.
/// Each requested module's residue as source text (see [`pack::residue`]), a blank line
/// between; and every diagnostic, sorted. The text holds what expanded even when there are
/// diagnostics.
///
/// # Errors
/// A usage error.
pub fn expand(paths: &[PathBuf], options: &Options) -> Result<(String, Vec<Diagnostic>), Error> {
    let loaded = package::load(paths, options, &parse_module)?;
    let mut diagnostics = loaded.diagnostics.clone();
    let (checked, more) = decl::check_package(&loaded);
    diagnostics.extend(more);
    let text = checked
        .requested
        .iter()
        .filter_map(|key| {
            let m = loaded.index(key)?;
            let source = &loaded.sources[m];
            Some(pack::residue(
                &checked,
                m,
                source.module.as_deref()?,
                &source.text,
            ))
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok((text, finish(diagnostics)))
}

// The modules whose examples run: those with no diagnostic but a "not yet" one, whose imports
// all run too, since a function with a diagnostic may be missing from the residue. One in a
// module's `provided/` file is the module's: its generated names did not expand. Sources
// come imports first, so one pass sees every import before its importer. `diagnostics` must
// include the loader's.
fn runnable(loaded: &Loaded, diagnostics: &[Diagnostic]) -> HashSet<String> {
    let mut out = HashSet::new();
    for source in &loaded.sources {
        let Some(module) = &source.module else {
            continue;
        };
        let provided = crate::provider::cache_name(&source.key);
        if diagnostics
            .iter()
            .chain(&loaded.diagnostics)
            .all(|d| (d.path != source.path && d.path != provided) || d.code == NOT_YET)
            && module.imports.iter().all(|i| out.contains(&i.path))
        {
            out.insert(source.key.clone());
        }
    }
    out
}

/// `lingua build`: checks `paths`, then applies the link-set rules: exactly one `main`
/// (`L074`) with the entry signature (`L075`), and a finite layout for each resource operation
/// it calls (`L081`). The link set is every module checked. Whether each of those operations has
/// a host adapter is the caller's to check, with [`without_adapter`].
///
/// # Errors
/// As [`check`], plus the link-set diagnostics.
pub fn link(paths: &[PathBuf], options: &Options) -> Result<TirProgram, Error> {
    let package = Package::load(paths, options, &parse_module)?;
    let checked = package.check().map_err(Error::Diagnostics)?;
    link_checked(checked, &package.modules).map_err(Error::Diagnostics)
}

/// [`check`] for one source buffer.
#[cfg(test)]
pub(crate) fn check_source(key: &str, source: &str) -> Result<Checked, Error> {
    check_loaded(&package::load_memory(key, source)).map_err(Error::Diagnostics)
}

/// [`link`] for one source buffer.
#[cfg(test)]
pub(crate) fn link_source(key: &str, source: &str) -> Result<TirProgram, Error> {
    let loaded = package::load_memory(key, source);
    let checked = check_loaded(&loaded).map_err(Error::Diagnostics)?;
    link_checked(checked, &loaded).map_err(Error::Diagnostics)
}

/// `L072` at each call of a resource for which `help` gives what to do about it.
#[must_use]
pub fn without_adapter(
    program: &TirProgram,
    help: impl Fn(&HostOperation) -> Option<String>,
) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for operation in &program.resources {
        let Some(help) = help(operation) else {
            continue;
        };
        let name = operation.source_name(&program.symbols);
        for &(m, span) in &operation.calls {
            let module = &program.modules[m];
            out.push(
                Diagnostic::new(
                    "L072",
                    format!("`{name}` has no host adapter"),
                    &module.path,
                )
                .at(&module.source, span)
                .help(&help),
            );
        }
    }
    finish(out)
}

// The operations of user resources the link set calls, or `L081` for each with no finite layout
fn host_operations(
    checked: &Checked,
    loaded: &Loaded,
) -> Result<Vec<HostOperation>, Vec<Diagnostic>> {
    let index = |key: &str| checked.modules.iter().position(|m| m.key == key);
    let mut out = Vec::new();
    let mut infinite = Vec::new();
    for (m, module) in checked.modules.iter().enumerate() {
        let called = |id: SymbolId| checked.resource_calls.iter().any(|(op, ..)| *op == id);
        let declares = |(id, ..): &(SymbolId, String, Span)| {
            checked.symbols[*id as usize].module == module.key
        };
        let (Some(source), true) = (
            loaded.index(&module.key),
            checked.resource_calls.iter().any(declares),
        ) else {
            continue;
        };
        for op in header::ops(checked, loaded, source) {
            if !called(op.id) {
                continue;
            }
            infinite.extend(op.infinite(checked, &loaded.sources[source]));
            let calls = checked.resource_calls.iter();
            out.push(HostOperation {
                op: op.id,
                resource: format!("{}.{}", module.key, op.resource),
                declared: (m, op.span),
                params: op.params.iter().map(|(_, ty)| ty.clone()).collect(),
                returns: op.returns().to_owned(),
                calls: calls
                    .filter(|(id, ..)| *id == op.id)
                    .filter_map(|(_, key, span)| Some((index(key)?, *span)))
                    .collect(),
                symbol: op.symbol,
            });
        }
    }
    if infinite.is_empty() {
        Ok(out)
    } else {
        Err(infinite)
    }
}

fn link_checked(checked: Checked, loaded: &Loaded) -> Result<TirProgram, Vec<Diagnostic>> {
    let (resources, mut diagnostics) = match host_operations(&checked, loaded) {
        Ok(resources) => (resources, Vec::new()),
        Err(infinite) => (Vec::new(), infinite),
    };
    let mains: Vec<(usize, usize)> = checked
        .modules
        .iter()
        .enumerate()
        .flat_map(|(m, module)| {
            module
                .functions
                .iter()
                .enumerate()
                .filter(|(_, f)| checked.symbols[f.id as usize].name == "main")
                .map(move |(i, _)| (m, i))
        })
        .collect();
    for &(m, i) in &mains {
        diagnostics.extend(decl::entry_rules(&checked, m, i));
    }
    for &(m, i) in mains.iter().skip(1) {
        let module = &checked.modules[m];
        diagnostics.push(
            Diagnostic::new("L074", "more than one `main` function", &module.path)
                .at(&module.source, module.functions[i].span)
                .help("keep one `main` and rename or delete the others"),
        );
    }
    if mains.is_empty() {
        let first = checked
            .requested
            .first()
            .and_then(|key| checked.modules.iter().find(|m| &m.key == key))
            .or(checked.modules.last());
        let start = crate::lex::Location { line: 1, column: 1 };
        let d = match first {
            Some(m) => Diagnostic::new("L074", "no `main` function to build", &m.path)
                .at(&m.source, Span { start, end: start }),
            None => Diagnostic::new("L074", "no `main` function to build: no modules", "."),
        };
        diagnostics.push(d.help("add `fn main() -> Nothing`"));
    }
    if !diagnostics.is_empty() {
        return Err(finish(diagnostics));
    }
    let (m, i) = mains[0];
    let main = checked.modules[m].functions[i].id;
    // A function that returns a comptime-only type lives on only as its splices
    let mut modules = checked.modules;
    for module in &mut modules {
        module.functions.retain(|f| !types::comptime_only(&f.ret));
    }
    let mut symbols = checked.symbols;
    symbols.extend(field_symbols(checked.fields));
    Ok(TirProgram {
        symbols,
        modules,
        main,
        resources,
    })
}

// The fields of each declared product, which the backend lays out; the prelude's are symbols
fn field_symbols(
    fields: HashMap<SymbolId, Vec<(String, Type)>>,
) -> impl Iterator<Item = crate::tir::Symbol> {
    let start = crate::lex::Location { line: 0, column: 0 };
    let mut products: Vec<_> = fields
        .into_iter()
        .filter(|(parent, _)| *parent >= crate::tir::prelude::END)
        .collect();
    products.sort_by_key(|(parent, _)| *parent);
    products.into_iter().flat_map(move |(parent, fields)| {
        (0..)
            .zip(fields)
            .map(move |(index, (name, ty))| crate::tir::Symbol {
                name,
                kind: crate::tir::SymbolKind::Field { parent, index },
                ty,
                range: None,
                effects: Vec::new(),
                mutable: false,
                span: Span { start, end: start },
                module: String::new(),
            })
    })
}

// Sorts by file, position, and code, and caps each file at 100 (the 100th is `L047`)
fn finish(mut diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    diagnostics.sort_by(|a, b| {
        let key = |d: &Diagnostic| {
            (
                d.path.clone(),
                d.span.map_or((0, 0), |s| (s.start.line, s.start.column)),
                d.code,
            )
        };
        key(a).cmp(&key(b))
    });
    diagnostics.dedup();
    let mut out: Vec<Diagnostic> = Vec::new();
    let mut count = 0;
    for d in diagnostics {
        if out.last().is_some_and(|last| last.path != d.path) {
            count = 0;
        }
        count += 1;
        match count {
            ..100 => out.push(d),
            100 => out.push(Diagnostic::new(
                "L047",
                "diagnostic limit: 100 per file; fix these and check again",
                &d.path,
            )),
            _ => {}
        }
    }
    out
}

/// Whether `ty` is a nominal type whose symbol is a user or prelude sum.
fn is_sum(symbols: &[crate::tir::Symbol], ty: &Type) -> bool {
    matches!(ty, Type::Nominal(id) if matches!(symbols[*id as usize].kind, SymbolKind::Type(crate::tir::TypeKind::Sum)))
}

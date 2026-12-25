//! The TIR interpreter and the function-example runner (docs/lingua1.md, Examples, Typed IR).
//! `crate::check` runs every function example on it after typechecking; a failing example is
//! a diagnostic. The runner trusts the types on the TIR and checks overflow, fuel, the heap,
//! and scripts dynamically.
//!
//! Faults render through `crate::report`, the renderer the native binary's pre-rendered
//! reports come from, so the two engines print the same block (docs/build.md, Parity).
//!
//! Values differ from lingua1.md's listing in one way: nominal integers and text are plain
//! `Int` and `Text`. Both sides of every comparison have the same static type, so the
//! nominal id never decides an equality the checker has not already decided.

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use crate::ast::Span;
use crate::check::Diagnostic;
use crate::tir::{
    CmpOp, ExampleKind, Symbol, SymbolId, SymbolKind, TirArm, TirArmBody, TirBody, TirExample,
    TirExpect, TirExpr, TirFn, TirKind, TirModule, TirPat, TirStmt, Type, prelude,
};

/// Each product's field names and types, in declaration order.
pub(crate) type Fields = HashMap<SymbolId, Vec<(String, Type)>>;

/// Steps per example: one per expression evaluated, statement entered, or loop back-edge.
const FUEL: u64 = 100_000;
/// Bytes per example, counted as the native heap would allocate them (docs/build.md, Value
/// representation) and never freed, like that bump heap.
// ponytail: cumulative allocation, not live bytes, so a loop that rebuilds a big list can hit
// `L047` while holding little; count live bytes (drop of `Rc`s) if a real example trips it.
const HEAP: usize = 64 << 20;
/// Nested user calls per example, reported as `L047`. Fuel alone would allow about 33 000.
/// wasm32 has no thread to give the interpreter a 256 MiB stack, so the cap stays inside a
/// browser call stack. `factorial(20)` fits; a deeper recursion is `L047`.
#[cfg(target_arch = "wasm32")]
const DEPTH: usize = 256;
// ponytail: a fixed cap instead of a stack probe; raise it with `STACK` if examples recurse
// deeper.
#[cfg(not(target_arch = "wasm32"))]
const DEPTH: usize = 10_000;
/// The runner's thread stack, sized so `DEPTH` nested calls fit. Unused on wasm32.
const STACK: usize = 256 << 20;

/// A runtime value. The checker turns a folded comptime value back into literal TIR.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Int(i64),
    Text(Rc<str>),
    Bool(bool),
    Nothing,
    List(Rc<[Value]>),
    Record(SymbolId, Rc<[Value]>),
    Variant(SymbolId, Option<Rc<Value>>),
    /// A comptime `Type`.
    Type(Rc<crate::provider::Generated<Type>>),
    /// A comptime `TypeExpr`, its names resolved to symbols where it was written, or a
    /// `Type::Pending` text from `type_from_text`.
    TypeExpr(Rc<Type>),
    /// A comptime `Expr`: a quoted tree, `unquote` already applied.
    Expr(Ast),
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

/// Why evaluation left the normal path. `Return` unwinds to the enclosing call.
#[derive(Debug)]
enum Stop {
    Return(Value),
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
type Env = HashMap<SymbolId, Value>;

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

struct Machine<'a> {
    symbols: &'a [Symbol],
    /// Where a provider effect runs; `None` outside a comptime root, and when a root is only
    /// checked.
    root: Option<&'a crate::check::Loaded>,
    files: Vec<File<'a>>,
    functions: Functions<'a>,
    fuel: u64,
    heap: usize,
    depth: usize,
    script: VecDeque<Value>,
    logs: Vec<String>,
    /// The submit op and the values it received, in order. A call of that op records its
    /// argument instead of popping a script.
    sink: Option<(SymbolId, Vec<Value>)>,
    /// The module whose code is running.
    module: usize,
    /// The last expression entered, which a statement or back-edge out of fuel points at.
    last: Span,
    /// `clock.now` reads the host clock instead of popping the script (`lingua run`).
    live_clock: bool,
    /// `log` writes stderr as it runs instead of only buffering in `logs` (`lingua run`).
    stream_logs: bool,
}

fn internal(what: &str) -> Stop {
    Stop::Internal(what.to_owned())
}

impl<'a> Machine<'a> {
    // The machine for `modules`, without the functions in `skip`
    fn new(symbols: &'a [Symbol], modules: &'a [TirModule], skip: &HashSet<SymbolId>) -> Self {
        let functions = modules
            .iter()
            .enumerate()
            .flat_map(|(m, module)| module.functions.iter().map(move |f| (f.id, (m, f))))
            .filter(|(id, _)| !skip.contains(id))
            .collect();
        let files = modules
            .iter()
            .map(|module| File {
                path: &module.path,
                source: &module.source,
            })
            .collect();
        Machine::with(symbols, files, functions)
    }

    fn with(symbols: &'a [Symbol], files: Vec<File<'a>>, functions: Functions<'a>) -> Self {
        Machine {
            symbols,
            root: None,
            files,
            functions,
            fuel: FUEL,
            heap: 0,
            depth: 0,
            script: VecDeque::new(),
            logs: Vec::new(),
            sink: None,
            module: 0,
            last: NOWHERE,
            live_clock: false,
            stream_logs: false,
        }
    }

    // A fresh root in module `m`
    fn reset(&mut self, m: usize, fuel: u64) {
        self.fuel = fuel;
        self.heap = 0;
        self.depth = 0;
        self.script.clear();
        self.logs.clear();
        self.module = m;
    }

    fn at(&self, span: Span) -> At {
        At {
            module: self.module,
            span,
        }
    }

    fn tick(&mut self) -> Eval<()> {
        if self.fuel == 0 {
            return Err(Stop::Fault {
                code: "L042",
                at: self.at(self.last),
            });
        }
        self.fuel -= 1;
        Ok(())
    }

    fn alloc(&mut self, span: Span, bytes: usize) -> Eval<()> {
        self.heap = self.heap.saturating_add(bytes);
        if self.heap > HEAP {
            return Err(Stop::Heap(self.at(span)));
        }
        Ok(())
    }

    fn text(&mut self, span: Span, text: String) -> Eval<Value> {
        self.alloc(span, 8 + text.len().next_multiple_of(8))?;
        Ok(Value::Text(text.into()))
    }

    fn list(&mut self, span: Span, items: Vec<Value>) -> Eval<Value> {
        self.alloc(span, 8 + 8 * items.len())?;
        Ok(Value::List(items.into()))
    }

    fn variant(&mut self, span: Span, id: SymbolId, payload: Option<Value>) -> Eval<Value> {
        if payload.is_some() {
            self.alloc(span, 16)?;
        }
        Ok(Value::Variant(id, payload.map(Rc::new)))
    }

    fn fault(&self, code: &'static str, span: Span) -> Stop {
        Stop::Fault {
            code,
            at: self.at(span),
        }
    }

    fn int(&mut self, e: &TirExpr, env: &mut Env) -> Eval<i64> {
        match self.eval(e, env)? {
            Value::Int(n) => Ok(n),
            v => Err(internal(&format!("expected an integer, found {v:?}"))),
        }
    }

    fn texts(&mut self, e: &TirExpr, env: &mut Env) -> Eval<Rc<str>> {
        match self.eval(e, env)? {
            Value::Text(t) => Ok(t),
            v => Err(internal(&format!("expected text, found {v:?}"))),
        }
    }

    fn items(&mut self, e: &TirExpr, env: &mut Env) -> Eval<Rc<[Value]>> {
        match self.eval(e, env)? {
            Value::List(items) => Ok(items),
            v => Err(internal(&format!("expected a list, found {v:?}"))),
        }
    }

    fn arith(
        &mut self,
        e: &TirExpr,
        env: &mut Env,
        a: &TirExpr,
        b: &TirExpr,
        op: fn(i64, i64) -> Option<i64>,
        divides: bool,
    ) -> Eval<Value> {
        let (a, b) = (self.int(a, env)?, self.int(b, env)?);
        if divides && b == 0 {
            return Err(self.fault("L076", e.span));
        }
        op(a, b)
            .map(Value::Int)
            .ok_or_else(|| self.fault("L040", e.span))
    }

    #[allow(clippy::too_many_lines)]
    fn eval(&mut self, e: &TirExpr, env: &mut Env) -> Eval<Value> {
        self.last = e.span;
        self.tick()?;
        match &e.kind {
            TirKind::Int(n) => Ok(Value::Int(*n)),
            TirKind::Text(t) => Ok(Value::Text(t.as_str().into())),
            TirKind::Bool(b) => Ok(Value::Bool(*b)),
            TirKind::Nothing => Ok(Value::Nothing),
            TirKind::Local(id) => env
                .get(id)
                .cloned()
                .ok_or_else(|| internal(&format!("unbound local {id}"))),
            TirKind::List(items) => {
                let items = items
                    .iter()
                    .map(|item| self.eval(item, env))
                    .collect::<Eval<Vec<_>>>()?;
                self.list(e.span, items)
            }
            TirKind::Record(id, fields) => {
                let fields = fields
                    .iter()
                    .map(|f| self.eval(f, env))
                    .collect::<Eval<Vec<_>>>()?;
                self.alloc(e.span, 8 * fields.len())?;
                Ok(Value::Record(*id, fields.into()))
            }
            TirKind::Variant(id, payload) => {
                let payload = payload.as_ref().map(|p| self.eval(p, env)).transpose()?;
                self.variant(e.span, *id, payload)
            }
            TirKind::Call(id, args) => {
                let args = args
                    .iter()
                    .map(|a| self.eval(a, env))
                    .collect::<Eval<Vec<_>>>()?;
                self.call(e.span, *id, args)
            }
            TirKind::Field(record, index) => match self.eval(record, env)? {
                Value::Record(_, fields) => fields
                    .get(*index as usize)
                    .cloned()
                    .ok_or_else(|| internal("field index out of range")),
                v => Err(internal(&format!("field of a non-record {v:?}"))),
            },
            TirKind::Index {
                list,
                index,
                checked,
            } => {
                let items = self.items(list, env)?;
                let i = self.int(index, env)?;
                let item = usize::try_from(i).ok().and_then(|i| items.get(i)).cloned();
                match (item, checked) {
                    (Some(item), false) => Ok(item),
                    (None, false) => Err(internal("a static index was out of range")),
                    (Some(item), true) => self.variant(e.span, prelude::OK, Some(item)),
                    (None, true) => {
                        let error = Value::Variant(prelude::OUT_OF_RANGE, None);
                        self.variant(e.span, prelude::ERR, Some(error))
                    }
                }
            }
            TirKind::Neg(a) => {
                let a = self.int(a, env)?;
                a.checked_neg()
                    .map(Value::Int)
                    .ok_or_else(|| self.fault("L040", e.span))
            }
            TirKind::Add(a, b) => self.arith(e, env, a, b, i64::checked_add, false),
            TirKind::Sub(a, b) => self.arith(e, env, a, b, i64::checked_sub, false),
            TirKind::Mul(a, b) => self.arith(e, env, a, b, i64::checked_mul, false),
            TirKind::Div(a, b) => self.arith(e, env, a, b, i64::checked_div, true),
            TirKind::Rem(a, b) => self.arith(e, env, a, b, i64::checked_rem, true),
            TirKind::Cmp(op, a, b) => {
                let (a, b) = (self.eval(a, env)?, self.eval(b, env)?);
                let ordered = |f: fn(&i64, &i64) -> bool| match (&a, &b) {
                    (Value::Int(a), Value::Int(b)) => Ok(f(a, b)),
                    _ => Err(internal("an ordering of non-integers")),
                };
                Ok(Value::Bool(match op {
                    CmpOp::Eq => a == b,
                    CmpOp::Ne => a != b,
                    CmpOp::Lt => ordered(i64::lt)?,
                    CmpOp::Le => ordered(i64::le)?,
                    CmpOp::Gt => ordered(i64::gt)?,
                    CmpOp::Ge => ordered(i64::ge)?,
                }))
            }
            TirKind::Match(scrutinee, arms) => self.matching(scrutinee, arms, env),
            TirKind::Concat(parts) => {
                let mut out = String::new();
                for part in parts {
                    match self.eval(part, env)? {
                        Value::Text(t) => out.push_str(&t),
                        Value::Int(n) => out.push_str(&n.to_string()),
                        v => return Err(internal(&format!("a text hole holds {v:?}"))),
                    }
                }
                self.text(e.span, out)
            }
            TirKind::IntIn(source, lo, hi) => self.int_in(e.span, source, *lo, *hi, env),
            TirKind::IntAtLeast(source, lo) => self.int_in(e.span, source, *lo, i64::MAX, env),
            TirKind::ClockNow if self.live_clock => Ok(Value::Int(unix_seconds())),
            TirKind::ClockNow => self.pop(e.span, "clock"),
            TirKind::ResourceCall(op, args) => {
                let values = args
                    .iter()
                    .map(|a| self.eval(a, env))
                    .collect::<Eval<Vec<_>>>()?;
                if let Some((_, submitted)) = self.sink.as_mut().filter(|(sink, _)| sink == op) {
                    submitted.extend(values);
                    return Ok(Value::Nothing);
                }
                let resource = match self.symbols.get(*op as usize).map(|s| &s.kind) {
                    Some(SymbolKind::ResourceOp { resource }) => *resource,
                    _ => return Err(internal("a resource call of a non-operation")),
                };
                let name = self.symbols[resource as usize].name.clone();
                self.pop(e.span, &name)
            }
            TirKind::Log(message) => {
                let message = self.texts(message, env)?;
                if self.stream_logs {
                    // `eprintln!` takes the lock per line, and stderr is unbuffered
                    eprintln!("{message}");
                } else {
                    self.logs.push(message.to_string());
                }
                Ok(Value::Nothing)
            }
            TirKind::Let(binds, body) => {
                for (id, value) in binds {
                    let value = self.eval(value, env)?;
                    env.insert(*id, value);
                }
                self.eval(body, env)
            }
            TirKind::FsRead(path) => {
                let path = self.texts(path, env)?;
                self.fs_read(e.span, &path)
            }
            TirKind::TypeValue(record) => Ok(Value::Type(Rc::new(record.clone()))),
            TirKind::TypeExpr(ty) => Ok(Value::TypeExpr(Rc::new(ty.clone()))),
            TirKind::TypeList(elem) => {
                let elem = self.type_operand(elem, env)?;
                self.type_expr(e.span, Type::List(Box::new(elem)))
            }
            TirKind::TypeResult(ok, err) => {
                let ok = self.type_operand(ok, env)?;
                let err = self.type_operand(err, env)?;
                self.type_expr(e.span, Type::Result(Box::new(ok), Box::new(err)))
            }
            TirKind::Quote(template, holes) => {
                let values = holes
                    .iter()
                    .map(|h| match self.eval(h, env)? {
                        Value::Expr(ast) => Ok(ast.0),
                        v => Err(internal(&format!("`unquote` of {v:?}"))),
                    })
                    .collect::<Eval<Vec<_>>>()?;
                let mut body = template.as_ref().clone();
                if !values.is_empty() {
                    let values: Vec<&crate::ast::QuoteBody> =
                        values.iter().map(Rc::as_ref).collect();
                    crate::ast::quote::fill(&mut body, &values)
                        .map_err(|_| Stop::Splice(self.at(e.span)))?;
                }
                Ok(Value::Expr(Ast(Rc::new(body))))
            }
            TirKind::CatalogColumns(table) => {
                let table = self.texts(table, env)?;
                self.catalog_columns(e.span, &table)
            }
        }
    }

    // An operand of a `type(...)` that unquotes, charged to the heap before it is copied
    fn type_operand(&mut self, e: &TirExpr, env: &mut Env) -> Eval<Type> {
        match self.eval(e, env)? {
            Value::TypeExpr(ty) => {
                self.alloc(e.span, 16 * type_size(&ty).0)?;
                Ok(ty.as_ref().clone())
            }
            v => Err(internal(&format!("`unquote` of {v:?} in a type"))),
        }
    }

    // `L047` when `ty` nests deeper than source can spell, so a generated declaration parses.
    // A pending operand makes the whole type pending, as its text.
    fn type_expr(&mut self, span: Span, ty: Type) -> Eval<Value> {
        let max = crate::parse::MAX_NESTING;
        let summary = format!("`type(...)` built a type nested deeper than {max}");
        if !has_pending(&ty) {
            if type_size(&ty).1 > max {
                return Err(Stop::Limit(self.at(span), summary));
            }
            return Ok(Value::TypeExpr(Rc::new(ty)));
        }
        let text = crate::check::types::show(self.symbols, &ty);
        match crate::provider::type_text(&text) {
            Some(text) => Ok(Value::TypeExpr(Rc::new(Type::Pending(text)))),
            None => Err(Stop::Limit(self.at(span), summary)),
        }
    }

    // `fs.read(path)` as the prelude's `Result<Text, FsError>`
    fn fs_read(&mut self, span: Span, path: &str) -> Eval<Value> {
        let root = self.root.ok_or(Stop::Skipped)?;
        let error = match root.fs_read(path) {
            Ok(text) => {
                let text = self.text(span, text)?;
                return self.variant(span, prelude::OK, Some(text));
            }
            Err(crate::provider::FsFail::TooBig) => {
                return Err(Stop::Limit(
                    self.at(span),
                    format!("`fs.read(\"{path}\")`: the file is over the 1 MiB limit"),
                ));
            }
            Err(crate::provider::FsFail::NotFound) => prelude::NOT_FOUND,
            Err(crate::provider::FsFail::EscapesRoot) => prelude::ESCAPES_ROOT,
            Err(crate::provider::FsFail::BadEncoding) => prelude::BAD_ENCODING,
        };
        let path = self.text(span, path.to_owned())?;
        let error = self.variant(span, error, Some(path))?;
        self.variant(span, prelude::ERR, Some(error))
    }

    // `catalog.columns(table)` as the prelude's `Result<List<Column>, DbMetaError>`
    fn catalog_columns(&mut self, span: Span, table: &str) -> Eval<Value> {
        let root = self.root.ok_or(Stop::Skipped)?;
        let error = match root.catalog_columns(table) {
            Some(Ok(columns)) => {
                let columns = columns
                    .into_iter()
                    .map(|(name, sql_type)| {
                        let fields = [self.text(span, name)?, self.text(span, sql_type)?];
                        self.alloc(span, 16)?;
                        Ok(Value::Record(prelude::COLUMN, Rc::new(fields)))
                    })
                    .collect::<Eval<Vec<_>>>()?;
                let columns = self.list(span, columns)?;
                return self.variant(span, prelude::OK, Some(columns));
            }
            Some(Err(reason)) => {
                let reason = self.text(span, reason)?;
                self.variant(span, prelude::DB_UNAVAILABLE, Some(reason))?
            }
            None => self.variant(span, prelude::NOT_CONFIGURED, None)?,
        };
        self.variant(span, prelude::ERR, Some(error))
    }

    // `record_from_columns`, `record_from_fields`, or `sum_from_variants` of `items`, a list
    // of a prelude product whose first field is a name; a bad list is the prelude's `fail`
    fn build_type(&self, span: Span, id: SymbolId, items: &[Value]) -> Eval<Value> {
        let pairs = items
            .iter()
            .map(|c| match c {
                Value::Record(_, f) => match &f[..] {
                    [Value::Text(a), b] => Ok((a.to_string(), b)),
                    _ => Err(internal("a builder item without a name")),
                },
                v => Err(internal(&format!("expected a builder item, found {v:?}"))),
            })
            .collect::<Eval<Vec<_>>>()?;
        let ty = |v: &Value| match v {
            Value::TypeExpr(t) => Ok(t.as_ref().clone()),
            v => Err(internal(&format!("expected a `TypeExpr`, found {v:?}"))),
        };
        let built = match id {
            prelude::RECORD_FROM_COLUMNS => {
                let columns = pairs
                    .into_iter()
                    .map(|(n, v)| match v {
                        Value::Text(t) => Ok((n, t.to_string())),
                        v => Err(internal(&format!("expected a sql type, found {v:?}"))),
                    })
                    .collect::<Eval<Vec<_>>>()?;
                crate::provider::record_from_columns(&columns)
            }
            prelude::RECORD_FROM_FIELDS => {
                let fields = pairs
                    .into_iter()
                    .map(|(n, v)| Ok((n, ty(v)?)))
                    .collect::<Eval<Vec<_>>>()?;
                crate::provider::record_from_fields(&fields)
            }
            _ => {
                // A `Nothing` payload is a zero-payload variant
                let variants = pairs
                    .into_iter()
                    .map(|(n, v)| Ok((n, Some(ty(v)?).filter(|t| *t != Type::Nothing))))
                    .collect::<Eval<Vec<_>>>()?;
                crate::provider::sum_from_variants(&variants)
            }
        };
        self.built(span, built)
    }

    // A built `Type`, or the prelude's `fail` at `span`
    fn built<E: Into<String>>(
        &self,
        span: Span,
        built: Result<crate::provider::Generated<Type>, E>,
    ) -> Eval<Value> {
        built
            .map(|g| Value::Type(Rc::new(g)))
            .map_err(|message| Stop::Exception {
                message: message.into(),
                at: self.at(span),
            })
    }

    // The next script element, or `L041`
    fn pop(&mut self, span: Span, resource: &str) -> Eval<Value> {
        self.script.pop_front().ok_or_else(|| Stop::Script {
            resource: resource.to_owned(),
            at: self.at(span),
        })
    }

    fn int_in(
        &mut self,
        span: Span,
        source: &TirExpr,
        lo: i64,
        hi: i64,
        env: &mut Env,
    ) -> Eval<Value> {
        let parsed = match self.eval(source, env)? {
            Value::Int(n) => Some(i128::from(n)),
            Value::Text(t) => parse_int(&t),
            v => return Err(internal(&format!("int_in of {v:?}"))),
        };
        let value = parsed.map(|n| i64::try_from(n).ok().filter(|n| (lo..=hi).contains(n)));
        match value {
            Some(Some(n)) => self.variant(span, prelude::OK, Some(Value::Int(n))),
            Some(None) => {
                let error = Value::Variant(prelude::OUT_OF_RANGE, None);
                self.variant(span, prelude::ERR, Some(error))
            }
            None => {
                let error = Value::Variant(prelude::NOT_AN_INTEGER, None);
                self.variant(span, prelude::ERR, Some(error))
            }
        }
    }

    fn call(&mut self, span: Span, id: SymbolId, args: Vec<Value>) -> Eval<Value> {
        let text = |v: &Value| match v {
            Value::Text(t) => Ok(t.clone()),
            v => Err(internal(&format!("expected text, found {v:?}"))),
        };
        let int = |v: &Value| match v {
            Value::Int(n) => Ok(*n),
            v => Err(internal(&format!("expected an integer, found {v:?}"))),
        };
        let list = |v: &Value| match v {
            Value::List(items) => Ok(items.clone()),
            v => Err(internal(&format!("expected a list, found {v:?}"))),
        };
        let arg = |i: usize| {
            args.get(i)
                .ok_or_else(|| internal("a prelude call is missing an argument"))
        };
        match id {
            prelude::TRIM => {
                let t = text(arg(0)?)?;
                self.text(span, t.trim_matches([' ', '\t', '\n', '\r']).to_owned())
            }
            prelude::LOWER => {
                let t = text(arg(0)?)?;
                self.text(span, t.to_ascii_lowercase())
            }
            prelude::SPLIT => {
                let (t, separator) = (text(arg(0)?)?, text(arg(1)?)?);
                if separator.is_empty() {
                    return Err(self.fault("L046", span));
                }
                let parts = t
                    .split(&*separator)
                    .map(|part| self.text(span, part.to_owned()))
                    .collect::<Eval<Vec<_>>>()?;
                self.list(span, parts)
            }
            prelude::JOIN => {
                let (left, right) = (list(arg(0)?)?, list(arg(1)?)?);
                self.list(span, left.iter().chain(right.iter()).cloned().collect())
            }
            prelude::MAX => Ok(Value::Int(int(arg(0)?)?.max(int(arg(1)?)?))),
            prelude::LENGTH => Ok(Value::Int(
                i64::try_from(list(arg(0)?)?.len()).unwrap_or(i64::MAX),
            )),
            prelude::RECORD_FROM_COLUMNS
            | prelude::RECORD_FROM_FIELDS
            | prelude::SUM_FROM_VARIANTS => self.build_type(span, id, &list(arg(0)?)?),
            prelude::TYPE_FROM_TEXT => {
                let t = text(arg(0)?)?;
                let text = crate::provider::type_text(&t).ok_or_else(|| Stop::Exception {
                    message: "bad type text".to_owned(),
                    at: self.at(span),
                })?;
                self.alloc(span, text.len())?;
                Ok(Value::TypeExpr(Rc::new(Type::Pending(text))))
            }
            prelude::TYPES_FROM_OPENAPI => {
                let spec = text(arg(0)?)?;
                // The tree and the module are proportional to the document
                self.alloc(span, 8 * spec.len())?;
                self.built(span, crate::provider::types_from_openapi(&spec))
            }
            prelude::SCHEMA => match arg(0)? {
                Value::Type(module) => {
                    let name = text(arg(1)?)?;
                    self.built(span, crate::provider::schema(module, &name))
                }
                v => Err(internal(&format!("expected a `Type`, found {v:?}"))),
            },
            _ => self.call_fn(span, id, args),
        }
    }

    fn call_fn(&mut self, span: Span, id: SymbolId, args: Vec<Value>) -> Eval<Value> {
        let &(m, f) = self.functions.get(&id).ok_or(Stop::Missing(id))?;
        if self.depth >= DEPTH {
            return Err(Stop::Depth(self.at(span)));
        }
        let TirBody::Stmts(body) = &f.body else {
            return self.primitive(f, &args);
        };
        let mut env: Env = f.params.iter().copied().zip(args).collect();
        let caller = self.module;
        self.module = m;
        self.depth += 1;
        let result = self.block(body, &mut env);
        self.depth -= 1;
        self.module = caller;
        match result {
            Err(Stop::Return(v)) => Ok(v),
            Ok(()) => Err(internal("a function fell off its end")),
            Err(stop) => Err(stop),
        }
    }

    // `money.percent`, the one allowlisted primitive (lingua1.md, Examples): an exact
    // product, floored, plus one when rounding `half_up` leaves a remainder of 50 or more
    fn primitive(&self, f: &TirFn, args: &[Value]) -> Eval<Value> {
        let symbol = &self.symbols[f.id as usize];
        let (Some(Value::Int(part)), Some(Value::Int(of)), Some(Value::Variant(round, _))) =
            (args.first(), args.get(1), args.get(2))
        else {
            return Err(internal("`percent` called with the wrong arguments"));
        };
        if (symbol.module.as_str(), symbol.name.as_str()) != ("money", "percent") {
            return Err(internal("a primitive other than `money.percent`"));
        }
        let product = i128::from(*part) * i128::from(*of);
        let (q, r) = (product.div_euclid(100), product.rem_euclid(100));
        let half_up = self.symbols[*round as usize].name == "half_up";
        let result = if half_up && r >= 50 { q + 1 } else { q };
        i64::try_from(result)
            .map(Value::Int)
            .map_err(|_| internal("`percent` out of range"))
    }

    fn block(&mut self, stmts: &[TirStmt], env: &mut Env) -> Eval<()> {
        for stmt in stmts {
            self.tick()?;
            self.stmt(stmt, env)?;
        }
        Ok(())
    }

    fn stmt(&mut self, stmt: &TirStmt, env: &mut Env) -> Eval<()> {
        match stmt {
            TirStmt::Let(id, e) | TirStmt::Set(id, e) => {
                let v = self.eval(e, env)?;
                env.insert(*id, v);
            }
            TirStmt::Return(e) => return Err(Stop::Return(self.eval(e, env)?)),
            TirStmt::Assert {
                cond,
                message,
                span,
            } => {
                if self.eval(cond, env)? != Value::Bool(true) {
                    return Err(Stop::Exception {
                        message: message.clone(),
                        at: self.at(*span),
                    });
                }
            }
            TirStmt::Fail { message, span } => {
                return Err(Stop::Exception {
                    message: message.clone(),
                    at: self.at(*span),
                });
            }
            TirStmt::If(cond, then, otherwise) => {
                let branch = if self.eval(cond, env)? == Value::Bool(true) {
                    then
                } else {
                    otherwise
                };
                self.block(branch, env)?;
            }
            TirStmt::ForList(id, list, body) => {
                for item in self.items(list, env)?.iter() {
                    env.insert(*id, item.clone());
                    self.block(body, env)?;
                    self.tick()?;
                }
            }
            TirStmt::ForRange(id, low, high, body) => {
                let (low, high) = (self.int(low, env)?, self.int(high, env)?);
                for i in low..high {
                    env.insert(*id, Value::Int(i));
                    self.block(body, env)?;
                    self.tick()?;
                }
            }
            TirStmt::WhileIs {
                scrutinee,
                variant,
                payload,
                body,
            } => loop {
                match env.get(scrutinee) {
                    Some(Value::Variant(v, p)) if v == variant => {
                        if let (Some(id), Some(p)) = (payload, p) {
                            let p = Value::clone(p);
                            env.insert(*id, p);
                        }
                    }
                    Some(_) => break,
                    None => return Err(internal("unbound `while` scrutinee")),
                }
                self.block(body, env)?;
                self.tick()?;
            },
            TirStmt::Match(scrutinee, arms) => {
                self.matching(scrutinee, arms, env)?;
            }
            TirStmt::Expr(e) => {
                self.eval(e, env)?;
            }
        }
        Ok(())
    }

    // The first arm whose pattern matches; a statement arm's value is `nothing`
    fn matching(&mut self, scrutinee: &TirExpr, arms: &[TirArm], env: &mut Env) -> Eval<Value> {
        let value = self.eval(scrutinee, env)?;
        for arm in arms {
            if bind(&arm.pat, &value, env) {
                return match &arm.body {
                    TirArmBody::Expr(e) => self.eval(e, env),
                    TirArmBody::Stmts(stmts) => {
                        self.block(stmts, env)?;
                        Ok(Value::Nothing)
                    }
                };
            }
        }
        Err(internal("no match arm matched"))
    }

    fn render(&self, v: &Value) -> String {
        render(self.symbols, v)
    }
}

// A value as an example report prints it
fn render(symbols: &[Symbol], v: &Value) -> String {
    let name = |id: SymbolId| symbols[id as usize].name.as_str();
    let all = |items: &[Value]| {
        items
            .iter()
            .map(|v| render(symbols, v))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match v {
        Value::Int(n) => n.to_string(),
        Value::Text(t) => quote(t),
        Value::Bool(b) => b.to_string(),
        Value::Nothing => "nothing".to_owned(),
        Value::List(items) => format!("[{}]", all(items)),
        Value::Record(id, fields) => format!("{}({})", name(*id), all(fields)),
        Value::Variant(id, None) => name(*id).to_owned(),
        Value::Variant(id, Some(p)) => format!("{}({})", name(*id), render(symbols, p)),
        Value::Type(generated) => match generated.as_ref() {
            crate::provider::Generated::Record(fields) => {
                format!("type with {} fields", fields.len())
            }
            crate::provider::Generated::Sum(variants) => {
                format!("type with {} variants", variants.len())
            }
            crate::provider::Generated::Module(types) => {
                format!("module with {} types", types.len())
            }
        },
        Value::TypeExpr(ty) => crate::check::types::show(symbols, ty),
        Value::Expr(ast) => {
            crate::ast::quote::clean(&format!("quote({})", crate::ast::print::quote_body(&ast.0)))
        }
    }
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
    diff_at(symbols, fields, "", expected, got)
}

fn diff_at(
    symbols: &[Symbol],
    fields: &Fields,
    path: &str,
    expected: &Value,
    got: &Value,
) -> Option<String> {
    let first = |mut pairs: Vec<(String, (&Value, &Value))>| {
        let i = pairs.iter().position(|(_, (x, y))| x != y)?;
        let (at, (x, y)) = pairs.swap_remove(i);
        diff_at(symbols, fields, &at, x, y)
    };
    match (expected, got) {
        (Value::Record(a, xs), Value::Record(b, ys)) if a == b => {
            let field = |i: usize| {
                fields
                    .get(a)
                    .and_then(|list| list.get(i))
                    .map_or_else(|| i.to_string(), |(name, _)| name.clone())
            };
            first(
                xs.iter()
                    .zip(ys.iter())
                    .enumerate()
                    .map(|(i, pair)| (format!("{path}.{}", field(i)), pair))
                    .collect(),
            )
        }
        (Value::List(xs), Value::List(ys)) if xs.len() != ys.len() => {
            let at = if path.is_empty() {
                String::new()
            } else {
                format!("at {path} ")
            };
            Some(format!(
                "{at}length: expected {}, got {}",
                xs.len(),
                ys.len()
            ))
        }
        (Value::List(xs), Value::List(ys)) => first(
            xs.iter()
                .zip(ys.iter())
                .enumerate()
                .map(|(i, pair)| (format!("{path}[{i}]"), pair))
                .collect(),
        ),
        (Value::Variant(a, Some(x)), Value::Variant(b, Some(y))) if a == b => {
            let name = &symbols[*a as usize].name;
            let at = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}.{name}")
            };
            diff_at(symbols, fields, &at, x, y)
        }
        _ if path.is_empty() || expected == got => None,
        _ => Some(format!(
            "at {path}: expected {}, got {}",
            render(symbols, expected),
            render(symbols, got)
        )),
    }
}

// Whether `ty` holds a pending `type_from_text` value
fn has_pending(ty: &Type) -> bool {
    match ty {
        Type::Pending(_) => true,
        Type::List(t) => has_pending(t),
        Type::Result(t, e) => has_pending(t) || has_pending(e),
        _ => false,
    }
}

// How many nodes `ty` has, and how deep its `<` `>` nest
fn type_size(ty: &Type) -> (usize, usize) {
    match ty {
        Type::List(elem) => {
            let (nodes, depth) = type_size(elem);
            (nodes + 1, depth + 1)
        }
        Type::Result(ok, err) => {
            let (ok, err) = (type_size(ok), type_size(err));
            (ok.0 + err.0 + 1, ok.1.max(err.1) + 1)
        }
        _ => (1, 0),
    }
}

// Tests `value` against `pat`, binding as it goes
fn bind(pat: &TirPat, value: &Value, env: &mut Env) -> bool {
    match (pat, value) {
        (TirPat::Wild, _) => true,
        (TirPat::Bind(id), v) => {
            env.insert(*id, v.clone());
            true
        }
        (TirPat::Variant(id, inner), Value::Variant(v, payload)) if id == v => {
            match (inner, payload) {
                (None, _) => true,
                (Some(inner), Some(payload)) => bind(inner, payload, env),
                (Some(_), None) => false,
            }
        }
        (TirPat::LitInt(n), Value::Int(v)) => n == v,
        (TirPat::LitText(t), Value::Text(v)) => t.as_str() == &**v,
        (TirPat::List(pats), Value::List(items)) => {
            pats.len() == items.len() && pats.iter().zip(items.iter()).all(|(p, v)| bind(p, v, env))
        }
        _ => false,
    }
}

// lingua1.md `int_in` on text: an optional `-` and at least one digit, nothing else. The
// value saturates past `Int` so it reads as out of range.
fn parse_int(text: &str) -> Option<i128> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let cap = i128::from(i64::MAX) + 2;
    let magnitude = digits
        .bytes()
        .fold(0_i128, |n, b| (n * 10 + i128::from(b - b'0')).min(cap));
    Some(if negative { -magnitude } else { magnitude })
}

// The source text `span` covers on its first line
fn snippet(source: &str, span: Span) -> String {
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

impl Machine<'_> {
    fn diagnostic(&self, code: &'static str, at: At, summary: String) -> Diagnostic {
        let file = self.files[at.module];
        Diagnostic::new(code, summary, file.path).at(file.source, at.span)
    }

    // Runs one function example in module `m`; `None` when it passes
    fn example(
        &mut self,
        m: usize,
        f: &TirFn,
        ex: &TirExample,
        fields: &Fields,
    ) -> Option<Diagnostic> {
        self.reset(m, FUEL);
        let mut env = Env::new();
        let result = self.run(f, ex, &mut env);
        let label = &ex.label;
        let arrow = At {
            module: m,
            span: arrow_span(self.files[m].source, ex),
        };
        let summary = match (result, &ex.expect) {
            (Ok(got), TirExpect::Value(e)) => {
                self.module = m;
                match self.eval(e, &mut env) {
                    Ok(want) if want == got => return None,
                    Ok(want) => {
                        let summary = format!(
                            "example \"{label}\" expected {} got {}",
                            self.render(&want),
                            self.render(&got)
                        );
                        let d = self.diagnostic("L043", arrow, summary);
                        return Some(Diagnostic {
                            help: diff_values(self.symbols, fields, &want, &got),
                            ..d
                        });
                    }
                    Err(stop) => return Some(self.stopped(label, arrow, stop)),
                }
            }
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
                return None;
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
    fn package_example(&mut self, m: usize, ex: &TirExample) -> Option<Diagnostic> {
        self.reset(m, FUEL);
        let mut env = Env::new();
        let label = &ex.label;
        let arrow = At {
            module: m,
            span: arrow_span(self.files[m].source, ex),
        };
        let ran = self
            .block(&ex.body, &mut env)
            .and_then(|()| match &ex.expect {
                TirExpect::Value(e) => self.eval(e, &mut env).map(Some),
                TirExpect::Exception { .. } => Ok(None),
            });
        let (code, summary) = match (ran, &ex.expect) {
            (Ok(Some(Value::Bool(true))) | Err(Stop::Missing(_)), _) => return None,
            (Ok(Some(_)), TirExpect::Value(e)) => (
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
            (Ok(None), TirExpect::Value(_)) => {
                return Some(self.stopped(label, arrow, internal("no arrow value")));
            }
        };
        Some(self.diagnostic(code, arrow, summary))
    }

    // The script, the inputs in source order, then the call
    fn run(&mut self, f: &TirFn, ex: &TirExample, env: &mut Env) -> Eval<Value> {
        if let Some(script) = &ex.script {
            let items = self.items(script, env)?;
            self.script = items.iter().cloned().collect();
        }
        let mut inputs = Env::new();
        for (param, e) in &ex.inputs {
            let value = self.eval(e, env)?;
            inputs.insert(*param, value);
        }
        let args = f
            .params
            .iter()
            .map(|p| inputs.remove(p))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| internal("an example input is missing"))?;
        self.call_fn(f.span, f.id, args)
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
                self.diagnostic("L058", at, summary)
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
            Stop::Exception { .. } | Stop::Return(_) | Stop::Missing(_) | Stop::Skipped => self.diagnostic(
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
/// Call it from [`on_big_stack`].
pub(crate) fn run_examples(
    symbols: &[Symbol],
    modules: &[TirModule],
    skip: &HashSet<SymbolId>,
    fields: &Fields,
    runnable: &dyn Fn(&TirModule) -> bool,
) -> Vec<Diagnostic> {
    let mut machine = Machine::new(symbols, modules, skip);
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
                    out.extend(machine.example(m, f, ex, fields));
                }
            }
        }
    }
    for &(m, module) in &run {
        for ex in &module.examples {
            out.extend(machine.package_example(m, ex));
        }
    }
    out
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
/// Provider effects run in the source root of `loaded`. Call it from [`on_big_stack`].
///
/// # Errors
/// A missing function, an effect when `loaded` is `None`, or the root's fault (`L040`,
/// `L042`, `L076`, `L046`), exception (`L058`), or limit (`L047`).
pub(crate) fn fold(
    symbols: &[Symbol],
    files: Vec<File<'_>>,
    functions: Functions<'_>,
    loaded: Option<&crate::check::Loaded>,
    m: usize,
    root: Root<'_>,
    what: &str,
) -> Result<Value, Unfolded> {
    let mut machine = Machine::with(symbols, files, functions);
    machine.root = loaded;
    machine.reset(m, FUEL);
    let (ran, span) = match root {
        Root::Expr(e) => (machine.eval(e, &mut Env::new()), e.span),
        Root::Body(stmts, span) => (
            match machine.block(stmts, &mut Env::new()) {
                Ok(()) => Ok(Value::Nothing),
                Err(Stop::Return(v)) => Ok(v),
                Err(stop) => Err(stop),
            },
            span,
        ),
    };
    match ran {
        Ok(v) => Ok(v),
        Err(Stop::Missing(id)) => Err(Unfolded::Missing(id)),
        Err(Stop::Skipped) => Err(Unfolded::Skipped),
        Err(stop) => Err(Unfolded::Failed(Box::new(machine.comptime_failed(
            what,
            machine.at(span),
            stop,
        )))),
    }
}

/// Runs the function `entry` with no arguments as a comptime root with fuel `100_000`,
/// recording each argument passed to the resource op `submit`. Call it from [`on_big_stack`].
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
    let (m, span) = machine
        .functions
        .get(&entry)
        .map_or((0, NOWHERE), |&(m, f)| (m, f.span));
    machine.reset(m, FUEL);
    machine.sink = Some((submit, Vec::new()));
    match machine.call_fn(span, entry, Vec::new()) {
        Ok(_) => Ok(machine
            .sink
            .take()
            .map_or_default(|(_, submitted)| submitted)),
        Err(stop) => {
            let what = format!("`{}`", symbols[entry as usize].name);
            Err(Box::new(machine.comptime_failed(
                &what,
                machine.at(span),
                stop,
            )))
        }
    }
}

/// Runs `f` on a thread with a stack deep enough for the interpreter's `DEPTH` nested calls.
/// wasm32 has no such thread, so `f` runs on the caller.
pub(crate) fn on_big_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = STACK;
        f()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(STACK)
                .spawn_scoped(scope, f)
                .expect("the interpreter's thread starts")
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
    }
}

/// Runs `main` with no arguments on the interpreter with `fuel` steps, and returns what the
/// native binary would write to stderr; `None` when `main` takes parameters.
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
        stream_logs: false,
    };
    let help = "the playground stops `main` after this many steps so a loop cannot hang the page; a built binary has no fuel cap";
    Some(on_big_stack(|| interpret_main(program, &config, help)).0)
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
    /// `log` writes each line to stderr as it runs.
    pub stream_logs: bool,
}

/// Runs a linked program's `main` on the interpreter as `config` says, passing a `Process`
/// built from the host when `main` takes one. Returns the stderr text not already streamed
/// (the buffered logs, then the exception or fault report) and the exit status: 0 when
/// `main` returns, 1 on an exception or fault.
#[must_use]
pub fn run(program: &crate::tir::TirProgram, config: &RunConfig) -> (String, u8) {
    let help = "`--fuel` stops `main` after this many steps; omit it to run without a cap, like a built binary";
    on_big_stack(|| interpret_main(program, config, help))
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
    let thread = Value::Record(prelude::THREAD, [Value::Int(1), text("main")].into());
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
        .into(),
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

fn interpret_main(
    program: &crate::tir::TirProgram,
    config: &RunConfig,
    fuel_help: &str,
) -> (String, u8) {
    let mut machine = Machine::new(&program.symbols, &program.modules, &HashSet::new());
    machine.live_clock = config.live_clock;
    machine.stream_logs = config.stream_logs;
    let Some(&(m, f)) = machine.functions.get(&program.main) else {
        return ("internal error: the program has no `main`\n".to_owned(), 1);
    };
    let args = if f.params.is_empty() {
        Vec::new()
    } else {
        vec![process(config)]
    };
    let fuel = config.fuel.unwrap_or(u64::MAX);
    machine.reset(m, fuel);
    let result = machine.call_fn(f.span, f.id, args);
    let exit = u8::from(result.is_err());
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
        Err(stop) => format!("{stop:?}\n"),
    };
    let logs: String = machine.logs.iter().map(|l| l.clone() + "\n").collect();
    (logs + &tail, exit)
}

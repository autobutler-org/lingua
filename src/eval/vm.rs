//! The bytecode machine: one value stack holding every frame's slots and operands, and one
//! frame stack, so Lingua recursion uses no Rust stack. `compile.rs` is the instruction set.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{BufRead, Cursor, ErrorKind, Read as _, Write};
use std::rc::Rc;

use super::compile::{Code, NONE, Op, Pat};
use super::coverage::{CoverageTracker, FnCoverage};
use super::profile::Profile;
use super::{
    Ast, At, Charge, DEPTH, Eval, FUEL, File, Functions, HEAP, Items, Stop, Text, Value, internal,
};
use crate::ast::{QuoteBody, Span};
use crate::http::HttpFail;
use crate::tir::{
    CmpOp, HostOp, Symbol, SymbolId, SymbolKind, TirExpr, TirFn, TirModule, TirStmt, Type, prelude,
};

/// Where `stdio.write_stdout` writes.
pub(super) enum Stdout {
    /// An example's output text, compared with its `StdioScript`.
    Text(String),
    /// Among the lines `log` buffered (the playground).
    Logs,
    /// The host's (`lingua run`).
    Host(Box<dyn Write>),
}

/// Files by path.
pub(super) type TextFiles = BTreeMap<Text, Text>;

/// What `fs.read_text` and `fs.write_text` act on.
pub(super) enum Disk {
    /// An example's files, compared with the `after` of its `FsScript`.
    Model(TextFiles),
    /// Nothing: every path is `AccessDenied` (the playground).
    Refused,
    /// The host's (`lingua run`).
    Host,
}

/// Where a call returns to.
struct Frame {
    module: usize,
    pc: usize,
    base: usize,
}

pub(super) struct Machine<'a> {
    pub symbols: &'a [Symbol],
    /// The source root `fs.read` resolves against, and the comptime root's `http_get` calls;
    /// `None` outside a comptime root.
    pub root: Option<(&'a crate::check::Loaded, &'a crate::http::Calls)>,
    /// The last provider operation that failed, and why: the `L058` help.
    pub failed: Option<String>,
    pub files: Vec<File<'a>>,
    code: Code<'a>,
    pub fuel: u64,
    /// Live bytes. Each run has its own counter, which its values' [`Charge`]s share.
    live: Rc<Cell<usize>>,
    /// What each function used, when traced.
    profile: Option<Profile>,
    /// Each running frame's slots, then its operands.
    stack: Vec<Value>,
    /// The callers of the running frame.
    frames: Vec<Frame>,
    /// What is left of each script, by resource name or `clock`.
    pub scripts: HashMap<&'a str, VecDeque<Value>>,
    /// The lines `log` wrote, each with its newline.
    pub logs: String,
    /// What `stdio` has not read yet.
    pub stdin: Box<dyn BufRead>,
    pub stdout: Stdout,
    /// The `stdout` the running example's `StdioScript` expects.
    pub want_stdout: Option<Text>,
    pub disk: Disk,
    /// The files the running example's `FsScript` expects.
    pub want_files: Option<TextFiles>,
    /// The submit op and the values it received, in order. A call of that op records its
    /// argument instead of popping a script.
    pub sink: Option<(SymbolId, Vec<Value>)>,
    /// The module whose code is running.
    module: usize,
    /// The step that entered the last expression, which a statement or back-edge out of fuel
    /// points at: an index into `Code.ticks`.
    last: u32,
    /// `clock.now` reads the host clock instead of popping the script (`lingua run`).
    pub live_clock: bool,
    /// `log` writes stderr as it runs instead of only buffering in `logs` (`lingua run`).
    pub stream_logs: bool,
}

fn expected(what: &str, v: &Value) -> Stop {
    internal(&format!("expected {what}, found {v:?}"))
}

#[inline]
fn int(v: &Value) -> Eval<i64> {
    match v {
        Value::Int(n) => Ok(*n),
        v => Err(expected("an integer", v)),
    }
}

fn text(v: &Value) -> Eval<Text> {
    match v {
        Value::Text(t) => Ok(t.clone()),
        v => Err(expected("text", v)),
    }
}

fn argument(args: &[Value], i: usize) -> Eval<&Value> {
    args.get(i)
        .ok_or_else(|| internal("a prelude call is missing an argument"))
}

// `None` if no list is that long
fn index(v: &Value) -> Eval<Option<usize>> {
    Ok(usize::try_from(int(v)?).ok())
}

fn list(v: &Value) -> Eval<Items> {
    match v {
        Value::List(items) => Ok(items.clone()),
        v => Err(expected("a list", v)),
    }
}

// Text from a server, the OS, or a program, for a diagnostic: nothing in it can start a line or
// a terminal control code
fn printable(text: &str) -> String {
    let escaped = text.chars().map(|c| match c {
        ' '..='~' => c.to_string(),
        c => c.escape_debug().to_string(),
    });
    escaped.collect()
}

impl<'a> Machine<'a> {
    /// The machine for `modules`, without the functions in `skip`.
    pub fn new(symbols: &'a [Symbol], modules: &'a [TirModule], skip: &HashSet<SymbolId>) -> Self {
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

    pub fn with(symbols: &'a [Symbol], files: Vec<File<'a>>, functions: Functions<'a>) -> Self {
        Machine {
            symbols,
            root: None,
            failed: None,
            files,
            code: Code::new(functions),
            fuel: FUEL,
            live: Rc::default(),
            profile: None,
            stack: Vec::new(),
            frames: Vec::new(),
            scripts: HashMap::new(),
            logs: String::new(),
            stdin: Box::new(std::io::empty()),
            stdout: Stdout::Text(String::new()),
            want_stdout: None,
            disk: Disk::Model(TextFiles::new()),
            want_files: None,
            sink: None,
            module: 0,
            last: 0,
            live_clock: false,
            stream_logs: false,
        }
    }

    /// Runs `f` in place of the function with its id. Call it before the first run.
    pub fn replace(&mut self, f: &'a TirFn) {
        self.code.replace(f);
    }

    /// A fresh budget for the next roots.
    pub fn reset(&mut self, fuel: u64) {
        self.fuel = fuel;
        self.live = Rc::default();
        self.profile = None;
        self.scripts.clear();
        self.logs.clear();
        self.stdin = Box::new(std::io::empty());
        self.stdout = Stdout::Text(String::new());
        self.want_stdout = None;
        self.disk = Disk::Model(TextFiles::new());
        self.want_files = None;
    }

    /// Counts what each function uses from here to the next `reset`, when `on`.
    pub fn trace(&mut self, on: bool) {
        self.profile = on.then(|| Profile::new(self.fuel));
    }

    /// The counts since `trace`, as text; empty when not traced.
    pub fn trace_table(&mut self) -> String {
        let Some(profile) = &mut self.profile else {
            return String::new();
        };
        // The function a fault stopped is still running
        profile.settle(self.fuel);
        let ids: Vec<SymbolId> = self.code.fns.iter().map(|f| f.f.id).collect();
        profile.table(self.symbols, &ids)
    }

    /// Marks each branch the runs from here on take. Call it before the first one.
    pub fn track(&mut self) {
        self.code.coverage = Some(CoverageTracker::default());
    }

    /// The branches of `f` and which ones ran since `track`, whether or not `f` did.
    pub fn coverage(&mut self, f: &TirFn) -> Option<FnCoverage> {
        let i = self.code.function(f.id)?;
        let (module, ..) = self.enter(i);
        Some(FnCoverage {
            path: self.files[module].path.to_owned(),
            line: f.span.start.line,
            name: self.symbols[f.id as usize].name.clone(),
            skipped: f.examples.is_empty(),
            branches: self.code.coverage.as_ref()?.of(i, self.symbols),
        })
    }

    /// The bytes this run's live values hold.
    pub fn live(&self) -> usize {
        self.live.get()
    }

    /// Runs `stmts` in module `m`, then returns the value of `value`, or `nothing`; or what
    /// `stmts` returned.
    pub fn eval(
        &mut self,
        m: usize,
        stmts: &'a [TirStmt],
        value: Option<&'a TirExpr>,
    ) -> Eval<Value> {
        let (entry, locals) = self.code.compile_root(stmts, value);
        self.start(m, Vec::new(), locals as usize);
        self.run(entry as usize, 1)
    }

    /// Calls the function `id` with `args`.
    pub fn call(&mut self, id: SymbolId, args: Vec<Value>) -> Eval<Value> {
        let i = self.code.function(id).ok_or(Stop::Missing(id))?;
        let (module, entry, locals) = self.enter(i);
        self.start(module, args, locals);
        let live = self.live();
        if let Some(profile) = &mut self.profile {
            profile.enter(i, false, live);
        }
        self.run(entry, 0)
    }

    // One frame holding `args`
    fn start(&mut self, module: usize, args: Vec<Value>, locals: usize) {
        self.module = module;
        self.frames.clear();
        self.stack = args;
        self.stack.resize(locals, Value::Nothing);
    }

    // The module, first op, and slot count of `fns[i]`, compiled
    fn enter(&mut self, i: u32) -> (usize, usize, usize) {
        if self.code.fns[i as usize].entry == NONE {
            self.code.compile_fn(i);
        }
        let f = &self.code.fns[i as usize];
        (f.module, f.entry as usize, f.locals as usize)
    }

    /// The function `id` and its module's index.
    pub fn function(&mut self, id: SymbolId) -> Option<(usize, &'a TirFn)> {
        let i = self.code.function(id)?;
        let f = &self.code.fns[i as usize];
        Some((f.module, f.f))
    }

    fn at(&self, span: Span) -> At {
        At {
            module: self.module,
            span,
        }
    }

    // `L042` at the first of the steps `start..` there is no fuel for: at its expression, or
    // the last one entered before it
    #[cold]
    fn starved(&self, start: u32) -> Stop {
        let start = start as usize;
        let step = start + usize::try_from(self.fuel).unwrap_or(usize::MAX);
        let span = self.code.ticks[start..=step]
            .iter()
            .rev()
            .find_map(|span| *span)
            .or(self.code.ticks[self.last as usize]);
        self.fault("L042", span.unwrap_or(super::NOWHERE))
    }

    // Counts `bytes` as live for the rest of the run. A block's go through `charge`.
    fn alloc(&mut self, span: Span, bytes: usize) -> Eval<()> {
        let live = self.live().saturating_add(bytes);
        self.live.set(live);
        if let Some(profile) = &mut self.profile {
            profile.alloc(bytes, live);
        }
        if live > HEAP {
            return Err(Stop::Heap(self.at(span)));
        }
        Ok(())
    }

    // Counts `bytes` as live until the charge drops
    fn charge(&mut self, span: Span, bytes: usize) -> Eval<Option<Charge>> {
        self.alloc(span, bytes)?;
        Ok(Some(Charge {
            bytes,
            live: self.live.clone(),
        }))
    }

    fn text(&mut self, span: Span, text: String) -> Eval<Value> {
        let charge = self.charge(span, 8 + text.len().next_multiple_of(8))?;
        Ok(Value::Text(Text::new(text, charge)))
    }

    fn list(&mut self, span: Span, items: Vec<Value>) -> Eval<Value> {
        let charge = self.charge(span, 8 + 8 * items.len())?;
        Ok(Value::List(Items::new(items, charge)))
    }

    fn variant(&mut self, span: Span, id: SymbolId, payload: Option<Value>) -> Eval<Value> {
        let payload = match payload {
            Some(p) => Some(Items::new(vec![p], self.charge(span, 16)?)),
            None => None,
        };
        Ok(Value::Variant(id, payload))
    }

    fn fault(&self, code: &'static str, span: Span) -> Stop {
        Stop::Fault {
            code,
            at: self.at(span),
        }
    }

    fn pop(&mut self) -> Value {
        self.stack.pop().unwrap_or(Value::Nothing)
    }

    // The index of the first of the top `n` operands
    fn top(&self, n: u32) -> usize {
        self.stack.len().saturating_sub(n as usize)
    }

    // `Op::Take`. `put` out of range leaves the list where it is: `or return` may read it.
    fn take(&mut self, slot: usize, n: u32) {
        let at = self.top(n);
        let miss = match (&self.stack[slot], &self.stack[at..]) {
            (Value::List(items), [_, Value::Int(i), _]) => {
                usize::try_from(*i).map_or(true, |i| i >= items.len())
            }
            _ => false,
        };
        if miss {
            self.stack[at] = self.stack[slot].clone();
        } else {
            self.stack.swap(slot, at);
        }
    }

    #[inline]
    fn arith(&mut self, span: Span, op: impl Fn(i64, i64) -> Option<i64>) -> Eval<()> {
        let [.., Value::Int(a), Value::Int(b)] = self.stack.as_mut_slice() else {
            return Err(internal("arithmetic of non-integers"));
        };
        let Some(n) = op(*a, *b) else {
            return Err(self.fault("L040", span));
        };
        *a = n;
        self.pop();
        Ok(())
    }

    #[inline]
    fn divide(&mut self, span: Span, op: impl Fn(i64, i64) -> Option<i64>) -> Eval<()> {
        if let Some(Value::Int(0)) = self.stack.last() {
            return Err(self.fault("L076", span));
        }
        self.arith(span, op)
    }

    // Runs from `pc` until the first frame returns. `outer` is 1 when that frame is a root,
    // which is not a call and does not count toward `DEPTH`.
    #[allow(clippy::too_many_lines)]
    fn run(&mut self, mut pc: usize, outer: usize) -> Eval<Value> {
        let mut base = 0;
        loop {
            let (op, at) = (self.code.ops[pc], pc);
            pc += 1;
            let value = match op {
                Op::Fuel { n, start, last } => {
                    if self.fuel < u64::from(n) {
                        let stop = self.starved(start);
                        // The steps before the one there is no fuel for did run
                        self.fuel = 0;
                        return Err(stop);
                    }
                    self.fuel -= u64::from(n);
                    if last != NONE {
                        self.last = last;
                    }
                    continue;
                }
                Op::Int(n) => Value::Int(n),
                Op::Bool(b) => Value::Bool(b),
                Op::Nothing => Value::Nothing,
                Op::Const(i) => self.code.pool[i as usize].clone(),
                Op::Load(slot) => self.stack[base + slot as usize].clone(),
                Op::Store(slot) => {
                    self.stack[base + slot as usize] = self.pop();
                    continue;
                }
                Op::Take { slot, n } => {
                    self.take(base + slot as usize, n);
                    continue;
                }
                Op::Pop => {
                    self.pop();
                    continue;
                }
                Op::Field(i) => match &self.pop() {
                    Value::Record(_, fields) => fields
                        .get(i as usize)
                        .cloned()
                        .ok_or_else(|| internal("field index out of range"))?,
                    v => return Err(expected("a record", v)),
                },
                Op::Add => {
                    self.arith(self.code.spans[at], i64::checked_add)?;
                    continue;
                }
                Op::Sub => {
                    self.arith(self.code.spans[at], i64::checked_sub)?;
                    continue;
                }
                Op::Mul => {
                    self.arith(self.code.spans[at], i64::checked_mul)?;
                    continue;
                }
                Op::Div => {
                    self.divide(self.code.spans[at], i64::checked_div)?;
                    continue;
                }
                Op::Rem => {
                    self.divide(self.code.spans[at], i64::checked_rem)?;
                    continue;
                }
                Op::Cmp(op) => {
                    let (b, a) = (self.pop(), self.pop());
                    Value::Bool(compare(op, &a, &b)?)
                }
                Op::Jump(to) => {
                    pc = to as usize;
                    continue;
                }
                Op::JumpUnless(to) => {
                    if !matches!(self.pop(), Value::Bool(true)) {
                        pc = to as usize;
                    }
                    continue;
                }
                Op::JumpUnlessVariant { slot, id, to } => {
                    if !matches!(&self.stack[base + slot as usize], Value::Variant(v, _) if *v == id)
                    {
                        pc = to as usize;
                    }
                    continue;
                }
                Op::Payload { slot, into } => {
                    if let Value::Variant(_, Some(p)) = &self.stack[base + slot as usize] {
                        self.stack[base + into as usize] = p[0].clone();
                    }
                    continue;
                }
                Op::Match { slot, pat, to } => {
                    let value = self.stack[base + slot as usize].clone();
                    let pat = &self.code.pats[pat as usize];
                    if !bind(pat, &value, &mut self.stack[base..]) {
                        pc = to as usize;
                    }
                    continue;
                }
                Op::RangeNext { state, slot, to } => {
                    let state = base + state as usize;
                    let (i, high) = (int(&self.stack[state])?, int(&self.stack[state + 1])?);
                    if i < high {
                        self.stack[state] = Value::Int(i + 1);
                        self.stack[base + slot as usize] = Value::Int(i);
                    } else {
                        pc = to as usize;
                    }
                    continue;
                }
                Op::ListNext { state, slot, to } => {
                    let state = base + state as usize;
                    let i = int(&self.stack[state])?;
                    let Value::List(items) = &self.stack[state + 1] else {
                        return Err(expected("a list", &self.stack[state + 1]));
                    };
                    match usize::try_from(i).ok().and_then(|i| items.get(i)).cloned() {
                        Some(item) => {
                            self.stack[state] = Value::Int(i + 1);
                            self.stack[base + slot as usize] = item;
                        }
                        None => pc = to as usize,
                    }
                    continue;
                }
                Op::Call(i) => {
                    if self.frames.len() + 1 >= DEPTH + outer {
                        return Err(Stop::Depth(self.at(self.code.spans[at])));
                    }
                    let (module, entry, locals) = self.enter(i);
                    let args = self.code.fns[i as usize].f.params.len();
                    let module = std::mem::replace(&mut self.module, module);
                    self.frames.push(Frame { module, pc, base });
                    base = self.stack.len() - args;
                    pc = entry;
                    self.stack.resize(base + locals, Value::Nothing);
                    if let Some(profile) = &mut self.profile {
                        profile.settle(self.fuel);
                        profile.enter(i, false, self.live.get());
                    }
                    continue;
                }
                Op::TailCall(i) => {
                    let (module, entry, locals) = self.enter(i);
                    let args = self.code.fns[i as usize].f.params.len();
                    // The arguments are all evaluated: drop the frame under them
                    let start = self.stack.len() - args;
                    for arg in 0..args {
                        self.stack.swap(base + arg, start + arg);
                    }
                    self.stack.truncate(base + args);
                    self.stack.resize(base + locals, Value::Nothing);
                    (self.module, pc) = (module, entry);
                    if let Some(profile) = &mut self.profile {
                        profile.settle(self.fuel);
                        profile.leave();
                        profile.enter(i, true, self.live.get());
                    }
                    continue;
                }
                Op::Return => {
                    let value = self.pop();
                    self.stack.truncate(base);
                    if let Some(profile) = &mut self.profile {
                        profile.settle(self.fuel);
                        profile.leave();
                        profile.observe(self.live.get());
                    }
                    let Some(frame) = self.frames.pop() else {
                        return Ok(value);
                    };
                    (self.module, pc, base) = (frame.module, frame.pc, frame.base);
                    value
                }
                op => {
                    if let Some(value) = self.build(op, self.code.spans[at])? {
                        value
                    } else {
                        continue;
                    }
                }
            };
            self.stack.push(value);
        }
    }

    // The ops that allocate, have effects, or only run at compile time, which touch no slot
    // and no frame. Returns the value to push.
    #[allow(clippy::too_many_lines)]
    fn build(&mut self, op: Op, span: Span) -> Eval<Option<Value>> {
        let value = match op {
            Op::Cover(id) => {
                if let Some(coverage) = &mut self.code.coverage {
                    coverage.hit(id);
                }
                return Ok(None);
            }
            Op::List(n) => {
                let items = self.stack.split_off(self.top(n));
                self.list(span, items)?
            }
            Op::Record(id, n) => {
                let charge = self.charge(span, 8 * n as usize)?;
                let fields = self.stack.split_off(self.top(n));
                Value::Record(id, Items::new(fields, charge))
            }
            Op::Variant(id, has_payload) => {
                let payload = has_payload.then(|| self.pop());
                self.variant(span, id, payload)?
            }
            Op::Index(checked) => {
                let (i, items) = (self.pop(), self.pop());
                let Value::List(items) = &items else {
                    return Err(expected("a list", &items));
                };
                let i = int(&i)?;
                let item = usize::try_from(i).ok().and_then(|i| items.get(i)).cloned();
                match (item, checked) {
                    (Some(item), false) => item,
                    (None, false) => return Err(internal("a static index was out of range")),
                    (Some(item), true) => self.variant(span, prelude::OK, Some(item))?,
                    (None, true) => self.err(span, prelude::OUT_OF_RANGE)?,
                }
            }
            Op::Neg => {
                let n = int(&self.pop())?.checked_neg();
                Value::Int(n.ok_or_else(|| self.fault("L040", span))?)
            }
            Op::Concat(n) => {
                let mut out = String::new();
                for part in self.stack.drain(self.top(n)..) {
                    match &part {
                        Value::Text(t) => out.push_str(t),
                        Value::Int(n) => out.push_str(&n.to_string()),
                        v => return Err(internal(&format!("a text hole holds {v:?}"))),
                    }
                }
                self.text(span, out)?
            }
            Op::IntIn(range) => self.int_in(span, range)?,
            Op::Prelude(id, n) => {
                let args = self.stack.split_off(self.top(n));
                match id {
                    prelude::APPEND | prelude::PUT => self.updated(span, args)?,
                    _ => self.prelude(span, id, &args)?,
                }
            }
            Op::Primitive(i) => {
                let f = self.code.fns[i as usize].f;
                let args = self.stack.split_off(self.stack.len() - f.params.len());
                self.primitive(f, &args)?
            }
            Op::Resource(op, n) => self.resource(span, op, n)?,
            Op::Host(HostOp::StdioReadLine) => self.read_stdin(span, true)?,
            Op::Host(HostOp::StdioReadAll) => self.read_stdin(span, false)?,
            Op::Host(HostOp::StdioWriteStdout) => {
                let text = text(&self.pop())?;
                self.write_stdout(span, &text)?
            }
            Op::Host(HostOp::FsReadText) => {
                let path = text(&self.pop())?;
                self.read_text(span, &path)?
            }
            Op::Host(HostOp::FsWriteText) => {
                let (text, path) = (text(&self.pop())?, text(&self.pop())?);
                self.write_text(span, path, text)?
            }
            Op::Missing(id) => return Err(Stop::Missing(id)),
            Op::ClockNow if self.live_clock => Value::Int(super::unix_seconds()),
            Op::ClockNow => self.unscript(span, "clock")?,
            Op::FsRead => {
                let path = text(&self.pop())?;
                self.fs_read(span, &path)?
            }
            Op::CatalogColumns => {
                let table = text(&self.pop())?;
                self.catalog_columns(span, &table)?
            }
            Op::Log => {
                let message = text(&self.pop())?;
                if self.stream_logs {
                    // `eprintln!` takes the lock per line, and stderr is unbuffered
                    eprintln!("{}", &*message);
                } else {
                    self.logs.push_str(&message);
                    self.logs.push('\n');
                }
                Value::Nothing
            }
            Op::Assert(_) if self.pop() == Value::Bool(true) => return Ok(None),
            Op::Assert(message) | Op::Fail(message) => {
                return Err(Stop::Exception {
                    message: self.code.messages[message as usize].to_string(),
                    at: self.at(span),
                });
            }
            Op::TypeOperand => {
                let Some(Value::TypeExpr(ty)) = self.stack.last() else {
                    let v = self.pop();
                    return Err(internal(&format!("`unquote` of {v:?} in a type")));
                };
                // ponytail: a type counts to the end of the run, not until it drops; give
                // `Value::TypeExpr` a `Charge` if a comptime loop over types trips `L047`
                self.alloc(span, 16 * type_size(ty).0)?;
                return Ok(None);
            }
            Op::TypeList => {
                let elem = self.type_operand()?;
                self.type_expr(span, Type::List(Box::new(elem)))?
            }
            Op::TypeResult => {
                let (err, ok) = (self.type_operand()?, self.type_operand()?);
                self.type_expr(span, Type::Result(Box::new(ok), Box::new(err)))?
            }
            Op::Quote(template, n) => {
                let holes = self.stack.split_off(self.top(n));
                let values = holes
                    .iter()
                    .map(|h| match h {
                        Value::Expr(ast) => Ok(ast.0.as_ref()),
                        v => Err(internal(&format!("`unquote` of {v:?}"))),
                    })
                    .collect::<Eval<Vec<&QuoteBody>>>()?;
                let mut body = self.code.quotes[template as usize].clone();
                crate::ast::quote::fill(&mut body, &values)
                    .map_err(|_| Stop::Splice(self.at(span)))?;
                Value::Expr(Ast(Rc::new(body)))
            }
            Op::Bug(what) => return Err(internal(&self.code.messages[what as usize])),
            op => return Err(internal(&format!("{op:?} is not a building op"))),
        };
        Ok(Some(value))
    }

    fn resource(&mut self, span: Span, op: SymbolId, n: u32) -> Eval<Value> {
        let values = self.stack.split_off(self.top(n));
        if let Some((_, submitted)) = self.sink.as_mut().filter(|(sink, _)| *sink == op) {
            submitted.extend(values);
            return Ok(Value::Nothing);
        }
        let symbols = self.symbols;
        match symbols.get(op as usize).map(|s| &s.kind) {
            Some(SymbolKind::ResourceOp { resource }) => {
                self.unscript(span, &symbols[*resource as usize].name)
            }
            _ => Err(internal("a resource call of a non-operation")),
        }
    }

    /// Makes `text` the whole of stdin.
    pub fn script_stdin(&mut self, span: Span, text: &str) -> Eval<()> {
        self.alloc(span, text.len())?;
        self.stdin = Box::new(Cursor::new(text.as_bytes().to_vec()));
        Ok(())
    }

    // `stdio.read_line()` when `line`, else `stdio.read_all()`. What it reads is consumed,
    // even when it is not UTF-8
    fn read_stdin(&mut self, span: Span, line: bool) -> Eval<Value> {
        let mut bytes = Vec::new();
        // One byte more than the heap holds, so endless input stops here
        let mut input = (&mut self.stdin).take(HEAP as u64 + 1);
        let read = if line {
            input.read_until(b'\n', &mut bytes)
        } else {
            input.read_to_end(&mut bytes)
        };
        match read {
            Err(error) => return self.io_error(span, &error, "stdin"),
            Ok(0) if line => {
                self.stdin = Box::new(std::io::empty());
                let end = self.variant(span, prelude::END_OF_INPUT, None)?;
                return self.variant(span, prelude::OK, Some(end));
            }
            Ok(n) if n > HEAP => return Err(Stop::Heap(self.at(span))),
            Ok(_) => {}
        }
        if line && bytes.last() == Some(&b'\n') {
            bytes.pop();
        } else {
            // It has ended, even if a terminal would give more
            self.stdin = Box::new(std::io::empty());
        }
        let Ok(text) = String::from_utf8(bytes) else {
            return self.io_err(span, prelude::NOT_UTF8, "stdin");
        };
        let text = self.text(span, text)?;
        let value = if line {
            self.variant(span, prelude::NEXT_LINE, Some(text))?
        } else {
            text
        };
        self.variant(span, prelude::OK, Some(value))
    }

    fn write_stdout(&mut self, span: Span, text: &str) -> Eval<Value> {
        if let Stdout::Host(out) = &mut self.stdout {
            if let Err(error) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
                return self.io_error(span, &error, "stdout");
            }
        } else {
            self.alloc(span, text.len())?;
            match &mut self.stdout {
                Stdout::Text(out) => out.push_str(text),
                _ => self.logs.push_str(text),
            }
        }
        self.variant(span, prelude::OK, Some(Value::Nothing))
    }

    fn read_text(&mut self, span: Span, path: &Text) -> Eval<Value> {
        let text = match &self.disk {
            Disk::Refused => return self.io_err(span, prelude::ACCESS_DENIED, path),
            // The host's paths end at a U+0000, so the rest would be lost
            _ if path.contains('\0') => return self.io_err(span, prelude::PATH_NOT_FOUND, path),
            Disk::Model(files) => match files.get(path) {
                Some(text) => Value::Text(text.clone()),
                None => return self.io_err(span, prelude::PATH_NOT_FOUND, path),
            },
            Disk::Host => {
                let mut bytes = Vec::new();
                // One byte more than the heap holds, so an endless file stops here
                let read = std::fs::File::open(&**path)
                    .and_then(|file| file.take(HEAP as u64 + 1).read_to_end(&mut bytes));
                match read {
                    Err(error) => return self.io_error(span, &error, path),
                    Ok(n) if n > HEAP => return Err(Stop::Heap(self.at(span))),
                    Ok(_) => {}
                }
                let Ok(text) = String::from_utf8(bytes) else {
                    return self.io_err(span, prelude::NOT_UTF8, path);
                };
                self.text(span, text)?
            }
        };
        self.variant(span, prelude::OK, Some(text))
    }

    fn write_text(&mut self, span: Span, path: Text, text: Text) -> Eval<Value> {
        match &mut self.disk {
            Disk::Refused => return self.io_err(span, prelude::ACCESS_DENIED, &path),
            _ if path.contains('\0') => return self.io_err(span, prelude::PATH_NOT_FOUND, &path),
            Disk::Model(files) => {
                files.insert(path, text);
            }
            Disk::Host => {
                if let Err(error) = std::fs::write(&*path, &*text) {
                    return self.io_error(span, &error, &path);
                }
            }
        }
        self.variant(span, prelude::OK, Some(Value::Nothing))
    }

    // `Err` of the `IoError` for the host's `error`
    fn io_error(&mut self, span: Span, error: &std::io::Error, subject: &str) -> Eval<Value> {
        let id = match error.kind() {
            ErrorKind::NotFound => prelude::PATH_NOT_FOUND,
            ErrorKind::PermissionDenied => prelude::ACCESS_DENIED,
            _ => prelude::IO_FAILED,
        };
        self.io_err(span, id, subject)
    }

    fn io_err(&mut self, span: Span, id: SymbolId, subject: &str) -> Eval<Value> {
        let subject = self.text(span, subject.to_owned())?;
        let error = self.variant(span, id, Some(subject))?;
        self.variant(span, prelude::ERR, Some(error))
    }

    // An operand `Op::TypeOperand` has charged
    fn type_operand(&mut self) -> Eval<Type> {
        match &self.pop() {
            Value::TypeExpr(ty) => Ok(ty.as_ref().clone()),
            v => Err(internal(&format!("`unquote` of {v:?} in a type"))),
        }
    }

    // `Err(error)` for a variant with no payload
    fn err(&mut self, span: Span, error: SymbolId) -> Eval<Value> {
        self.variant(span, prelude::ERR, Some(Value::Variant(error, None)))
    }

    fn int_in(&mut self, span: Span, range: u32) -> Eval<Value> {
        let (lo, hi) = self.code.ranges[range as usize];
        let parsed = match &self.pop() {
            Value::Int(n) => Some(i128::from(*n)),
            Value::Text(t) => parse_int(t),
            v => return Err(internal(&format!("int_in of {v:?}"))),
        };
        match parsed.map(|n| i64::try_from(n).ok().filter(|n| (lo..=hi).contains(n))) {
            Some(Some(n)) => self.variant(span, prelude::OK, Some(Value::Int(n))),
            Some(None) => self.err(span, prelude::OUT_OF_RANGE),
            None => self.err(span, prelude::NOT_AN_INTEGER),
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

    // `catalog.columns(table)` as the prelude's `Result<List<Column>, DbMetaError>`
    fn catalog_columns(&mut self, span: Span, table: &str) -> Eval<Value> {
        let (root, _) = self.root.ok_or(Stop::Skipped)?;
        let error = match root.catalog_columns(table) {
            Some(Ok(columns)) => {
                let columns = columns
                    .into_iter()
                    .map(|(name, sql_type)| {
                        let fields = [self.text(span, name)?, self.text(span, sql_type)?];
                        let fields = Items::new(fields.into(), self.charge(span, 16)?);
                        Ok(Value::Record(prelude::COLUMN, fields))
                    })
                    .collect::<Eval<Vec<_>>>()?;
                let columns = self.list(span, columns)?;
                return self.variant(span, prelude::OK, Some(columns));
            }
            Some(Err(reason)) => {
                self.failed = Some(format!("catalog.columns: {reason}"));
                let reason = self.text(span, reason)?;
                self.variant(span, prelude::DB_UNAVAILABLE, Some(reason))?
            }
            None => {
                self.failed =
                    Some("catalog.columns: `[db] url` is not set in lingua.toml".to_owned());
                self.variant(span, prelude::NOT_CONFIGURED, None)?
            }
        };
        self.variant(span, prelude::ERR, Some(error))
    }

    // `fs.read(path)` as the prelude's `Result<Text, FsError>`
    fn fs_read(&mut self, span: Span, path: &str) -> Eval<Value> {
        let (root, _) = self.root.ok_or(Stop::Skipped)?;
        let (error, reason) = match root.fs_read(path) {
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
            Err(crate::provider::FsFail::NotFound) => (prelude::NOT_FOUND, "not found"),
            Err(crate::provider::FsFail::EscapesRoot) => {
                (prelude::ESCAPES_ROOT, "outside the source root")
            }
            Err(crate::provider::FsFail::BadEncoding) => (prelude::BAD_ENCODING, "not UTF-8"),
        };
        self.failed = Some(format!("fs.read: {reason}: {}", printable(path)));
        let path = self.text(span, path.to_owned())?;
        let error = self.variant(span, error, Some(path))?;
        self.variant(span, prelude::ERR, Some(error))
    }

    // `http_get(url)` as the prelude's `Result<Text, NetError>`
    fn http_get(&mut self, span: Span, url: &str) -> Eval<Value> {
        let (root, calls) = self.root.ok_or(Stop::Skipped)?;
        let limit = |what: &str| {
            let summary = format!("`http_get(\"{}\")`: {what}", printable(url));
            Err(Stop::Limit(self.at(span), summary))
        };
        let error = match root.http_get(url, calls) {
            Ok(body) => {
                let body = self.text(span, body)?;
                return self.variant(span, prelude::OK, Some(body));
            }
            Err(HttpFail::TooBig) => return limit("the body is over the 1 MiB limit"),
            Err(HttpFail::TooManyCalls) => {
                return limit("more than 100 calls in one comptime root");
            }
            Err(HttpFail::Unavailable { reason, detail }) => {
                self.failed = Some(format!("http_get: {reason}: {}", printable(&detail)));
                let reason = self.text(span, reason.to_owned())?;
                self.variant(span, prelude::NET_UNAVAILABLE, Some(reason))?
            }
            Err(HttpFail::Status(code)) => {
                self.failed = Some(format!("http_get: status {code}"));
                self.variant(span, prelude::BAD_STATUS, Some(Value::Int(code.into())))?
            }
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
    fn unscript(&mut self, span: Span, resource: &str) -> Eval<Value> {
        let script = self.scripts.get_mut(resource);
        script
            .and_then(VecDeque::pop_front)
            .ok_or_else(|| Stop::Script {
                resource: resource.to_owned(),
                at: self.at(span),
            })
    }

    // `append` or `put` of `args`. A list that nothing else holds is updated where it is, and
    // is charged for room for twice its length when it has to grow.
    fn updated(&mut self, span: Span, args: Vec<Value>) -> Eval<Value> {
        let mut args = args.into_iter();
        let (Some(Value::List(mut items)), Some(second)) = (args.next(), args.next()) else {
            return Err(internal("an update of something other than a list"));
        };
        let len = items.len();
        let Some(item) = args.next() else {
            if items.room().is_some_and(|room| room <= len) {
                let charge = self.charge(span, 8 + 8 * (2 * len).max(4))?;
                items.recharge(charge);
            }
            return if let Some(owned) = items.owned() {
                owned.push(second);
                Ok(Value::List(items))
            } else {
                self.list(span, items.iter().cloned().chain([second]).collect())
            };
        };
        let Some(at) = index(&second)?.filter(|at| *at < len) else {
            return self.err(span, prelude::OUT_OF_RANGE);
        };
        let list = if let Some(owned) = items.owned() {
            owned[at] = item;
            Value::List(items)
        } else {
            let mut items = items.to_vec();
            items[at] = item;
            self.list(span, items)?
        };
        self.variant(span, prelude::OK, Some(list))
    }

    // `slice`, `reverse`, or `repeat` of `args`
    fn list_function(&mut self, span: Span, id: SymbolId, args: &[Value]) -> Eval<Value> {
        let arg = |i: usize| argument(args, i);
        match id {
            prelude::SLICE => {
                let items = list(arg(0)?)?;
                let (low, high) = (index(arg(1)?)?, index(arg(2)?)?);
                match low.zip(high).and_then(|(low, high)| items.get(low..high)) {
                    Some(part) => {
                        let part = self.list(span, part.to_vec())?;
                        self.variant(span, prelude::OK, Some(part))
                    }
                    None => self.err(span, prelude::OUT_OF_RANGE),
                }
            }
            prelude::REVERSE => {
                let items = list(arg(0)?)?;
                self.list(span, items.iter().rev().cloned().collect())
            }
            _ => {
                // Charged before it is built, because the count can be anything
                let count = index(arg(1)?)?.unwrap_or(usize::MAX);
                let charge = self.charge(span, count.saturating_mul(8).saturating_add(8))?;
                let items = vec![arg(0)?.clone(); count];
                Ok(Value::List(Items::new(items, charge)))
            }
        }
    }

    // A prelude function of `args`
    fn prelude(&mut self, span: Span, id: SymbolId, args: &[Value]) -> Eval<Value> {
        let arg = |i: usize| argument(args, i);
        match id {
            prelude::HTTP_GET => {
                let url = text(arg(0)?)?;
                self.http_get(span, &url)
            }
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
            prelude::CONTAINS => Ok(Value::Bool(text(arg(0)?)?.contains(&*text(arg(1)?)?))),
            prelude::STARTS_WITH => Ok(Value::Bool(text(arg(0)?)?.starts_with(&*text(arg(1)?)?))),
            prelude::ENDS_WITH => Ok(Value::Bool(text(arg(0)?)?.ends_with(&*text(arg(1)?)?))),
            prelude::REPLACE => {
                let (t, old, new) = (text(arg(0)?)?, text(arg(1)?)?, text(arg(2)?)?);
                if old.is_empty() {
                    return Err(self.fault("L046", span));
                }
                // The result can be the product of two texts, so it is charged before it is built
                let count = t.matches(&*old).count();
                let len = (t.len() - count * old.len()).saturating_add(count * new.len());
                let charge = self.charge(span, 8 + len.next_multiple_of(8))?;
                Ok(Value::Text(Text::new(t.replace(&*old, &new), charge)))
            }
            prelude::CHARS => {
                let t = text(arg(0)?)?;
                let chars = t
                    .chars()
                    .map(|c| self.text(span, c.to_string()))
                    .collect::<Eval<Vec<_>>>()?;
                self.list(span, chars)
            }
            prelude::BYTES => {
                let t = text(arg(0)?)?;
                self.list(span, t.bytes().map(|b| Value::Int(b.into())).collect())
            }
            prelude::JOIN => {
                let (left, right) = (list(arg(0)?)?, list(arg(1)?)?);
                self.list(span, left.iter().chain(right.iter()).cloned().collect())
            }
            prelude::SLICE | prelude::REVERSE | prelude::REPEAT => {
                self.list_function(span, id, args)
            }
            prelude::MAX => Ok(Value::Int(int(arg(0)?)?.max(int(arg(1)?)?))),
            prelude::MIN => Ok(Value::Int(int(arg(0)?)?.min(int(arg(1)?)?))),
            prelude::ABS => {
                let n = int(arg(0)?)?.checked_abs();
                Ok(Value::Int(n.ok_or_else(|| self.fault("L040", span))?))
            }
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
                v => Err(expected("a `Type`", v)),
            },
            _ => Err(internal(
                "a call of a prelude symbol that is not a function",
            )),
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
}

#[inline]
fn compare(op: CmpOp, a: &Value, b: &Value) -> Eval<bool> {
    let ordering = match (a, b) {
        _ if op == CmpOp::Eq => return Ok(a == b),
        _ if op == CmpOp::Ne => return Ok(a != b),
        (Value::Int(a), Value::Int(b)) => a.cmp(b),
        _ => return Err(internal("an ordering of non-integers")),
    };
    Ok(match op {
        CmpOp::Lt => ordering.is_lt(),
        CmpOp::Le => ordering.is_le(),
        CmpOp::Gt => ordering.is_gt(),
        _ => ordering.is_ge(),
    })
}

// Tests `value` against `pat`, binding into the frame's `slots` as it goes
fn bind(pat: &Pat, value: &Value, slots: &mut [Value]) -> bool {
    match (pat, value) {
        (Pat::Wild, _) => true,
        (Pat::Bind(slot), v) => {
            slots[*slot as usize] = v.clone();
            true
        }
        (Pat::Variant(id, inner), Value::Variant(v, payload)) if id == v => {
            match (inner, payload) {
                (None, _) => true,
                (Some(inner), Some(payload)) => bind(inner, &payload[0], slots),
                (Some(_), None) => false,
            }
        }
        (Pat::Int(n), Value::Int(v)) => n == v,
        (Pat::Text(t), Value::Text(v)) => *t == &**v,
        (Pat::List(pats), Value::List(items)) => {
            pats.len() == items.len()
                && pats
                    .iter()
                    .zip(items.iter())
                    .all(|(p, v)| bind(p, v, slots))
        }
        _ => false,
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

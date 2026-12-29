//! LIR to a standalone WebAssembly 1.0 module (docs/build.md, wasm32). There is no `Prog`
//! step: wasm has structured code and its own locals, so one writer goes from LIR to bytes.
//!
//! The host supplies `env.log(ptr, len)`, one logged line without its newline;
//! `env.fault(ptr, len)`, a complete report, after which the module traps; and
//! `env.clock_now() -> i64`, Unix seconds. The module exports `memory` and `main`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use crate::build::Profile;
use crate::build::lir::{
    BinOp, Block, BlockId, ChkOp, CmpOp, Inst, Lines, LirFn, LirProgram, RoData, SiteId, Term,
    VReg, site_symbol, text_block,
};
use crate::build::runtime;

const I32: u8 = 0x7f;
const I64: u8 = 0x7e;
/// Where read-only data starts. The word at address 0, where an unset `rt.argp` points, is
/// never written, so it reads as an `argc` of 0.
const DATA_BASE: u32 = 0x1000;
/// The free list of unmapped regions of each size `1 << i`, at `8 * i`. Only release builds
/// unmap, and they map powers of two.
const REGIONS: u32 = 0x800;
const PAGE: u32 = 64 << 10;
/// Estimated bytes of host stack that Lingua frames may use before `L077`. Engines give wasm
/// about 1 MiB.
const STACK_BYTES: i32 = 512 << 10;
/// What a frame takes besides its locals and arguments, estimated high.
const FRAME_BYTES: u32 = 96;
/// The most locals engines accept in one function.
const MAX_LOCALS: u32 = 50_000;

/// The imports, in index order.
const IMPORTS: [(&str, &[u8], &[u8]); 3] = [
    ("log", &[I32, I32], &[]),
    ("fault", &[I32, I32], &[]),
    ("clock_now", &[], &[I64]),
];
const LOG: u32 = 0;
const FAULT: u32 = 1;
const CLOCK_NOW: u32 = 2;

const SMULH: &str = "rt.smulh";

fn internal(what: &str) -> String {
    format!("internal error: {what}")
}

fn count(len: usize) -> Result<u32, String> {
    u32::try_from(len).map_err(|_| internal("the wasm module is past 4 GiB"))
}

fn uleb(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(value.to_le_bytes()[0] | 0x80);
        value >>= 7;
    }
    out.push(value.to_le_bytes()[0]);
}

fn sleb(out: &mut Vec<u8>, mut value: i64) {
    loop {
        let low = value.to_le_bytes()[0] & 0x7f;
        value >>= 7;
        // The last byte's bit 6 is the sign
        if value == -i64::from(low >> 6) {
            out.push(low);
            return;
        }
        out.push(low | 0x80);
    }
}

fn sized(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), String> {
    uleb(out, count(bytes.len())?);
    out.extend(bytes);
    Ok(())
}

/// One function's instructions, as bytes and as the text `lingua asm --target wasm32` prints.
#[derive(Default)]
struct Code {
    bytes: Vec<u8>,
    text: String,
}

impl Code {
    fn line(&mut self, text: &str) {
        let _ = writeln!(self.text, "  {text}");
    }

    fn op(&mut self, name: &str, code: u8) {
        self.bytes.push(code);
        self.line(name);
    }

    fn indexed(&mut self, name: &str, code: u8, index: u32) {
        self.bytes.push(code);
        uleb(&mut self.bytes, index);
        self.line(&format!("{name} {index}"));
    }

    fn get(&mut self, local: u32) {
        self.indexed("local.get", 0x20, local);
    }

    fn set(&mut self, local: u32) {
        self.indexed("local.set", 0x21, local);
    }

    fn tee(&mut self, local: u32) {
        self.indexed("local.tee", 0x22, local);
    }

    fn br(&mut self, depth: u32) {
        self.indexed("br", 0x0c, depth);
    }

    fn br_if(&mut self, depth: u32) {
        self.indexed("br_if", 0x0d, depth);
    }

    fn call(&mut self, name: &str, index: u32) {
        self.bytes.push(0x10);
        uleb(&mut self.bytes, index);
        self.line(&format!("call ${name}"));
    }

    fn i32(&mut self, n: i32) {
        self.bytes.push(0x41);
        sleb(&mut self.bytes, n.into());
        self.line(&format!("i32.const {n}"));
    }

    fn i64(&mut self, n: i64) {
        self.bytes.push(0x42);
        sleb(&mut self.bytes, n);
        self.line(&format!("i64.const {n}"));
    }

    // `align` is a base-2 hint: an address that breaks it still works
    fn memory(&mut self, name: &str, code: u8, align: u8, offset: u32) {
        self.bytes.extend([code, align]);
        uleb(&mut self.bytes, offset);
        self.line(&format!("{name} offset={offset}"));
    }

    // A `block`, `loop`, or `if` with no result
    fn open(&mut self, name: &str, code: u8) {
        self.bytes.extend([code, 0x40]);
        self.line(name);
    }

    fn if_(&mut self) {
        self.open("if", 0x04);
    }

    fn end(&mut self) {
        self.op("end", 0x0b);
    }

    fn unreachable(&mut self) {
        self.op("unreachable", 0x00);
    }

    fn wrap(&mut self) {
        self.op("i32.wrap_i64", 0xa7);
    }

    // `stack += delta`, the one global: the estimated bytes left
    fn stack(&mut self, op: &str, code: u8, bytes: i32) {
        self.indexed("global.get", 0x23, 0);
        self.i32(bytes);
        self.op(op, code);
        self.indexed("global.set", 0x24, 0);
    }
}

// `rt.smulh(a, b)`: the high word of the signed product, from 32-bit halves. With
// `t = a1 * b0 + (a0 * b0 >>> 32)`, it is
// `a1 * b1 + (t >> 32) + ((a0 * b1 + (t & 0xffffffff)) >> 32)`.
fn smulh() -> Code {
    let mut code = Code::default();
    let low = |code: &mut Code, local| {
        code.get(local);
        code.i64(0xffff_ffff);
        code.op("i64.and", 0x83);
    };
    let high = |code: &mut Code, local| {
        code.get(local);
        code.i64(32);
        code.op("i64.shr_s", 0x87);
    };
    let (a, b, t) = (0, 1, 2);
    high(&mut code, a);
    low(&mut code, b);
    code.op("i64.mul", 0x7e);
    low(&mut code, a);
    low(&mut code, b);
    code.op("i64.mul", 0x7e);
    code.i64(32);
    code.op("i64.shr_u", 0x88);
    code.op("i64.add", 0x7c);
    code.set(t);
    high(&mut code, a);
    high(&mut code, b);
    code.op("i64.mul", 0x7e);
    high(&mut code, t);
    code.op("i64.add", 0x7c);
    low(&mut code, a);
    high(&mut code, b);
    code.op("i64.mul", 0x7e);
    low(&mut code, t);
    code.op("i64.add", 0x7c);
    code.i64(32);
    code.op("i64.shr_s", 0x87);
    code.op("i64.add", 0x7c);
    code
}

// `rt.sys_mmap(size)`: a region `rt.sys_munmap` gave back, or new pages
fn mmap() -> Code {
    let (size, class, region) = (0, 1, 2);
    let mut code = Code::default();
    region_class(&mut code, size);
    code.tee(class);
    code.wrap();
    code.memory("i64.load", 0x29, 3, REGIONS);
    code.tee(region);
    code.i64(0);
    code.op("i64.ne", 0x52);
    code.if_();
    code.get(class);
    code.wrap();
    code.get(region);
    code.wrap();
    code.memory("i64.load", 0x29, 3, 0);
    code.memory("i64.store", 0x37, 3, REGIONS);
    code.get(region);
    code.op("return", 0x0f);
    code.end();
    // `memory.grow` returns the old size in pages, or -1. A size it cannot express is 0 too
    let pages = |code: &mut Code| {
        code.get(size);
        code.i64(16);
        code.op("i64.shr_u", 0x88);
    };
    pages(&mut code);
    code.i64(0xffff);
    code.op("i64.gt_u", 0x56);
    code.if_();
    code.i64(0);
    code.op("return", 0x0f);
    code.end();
    pages(&mut code);
    code.wrap();
    code.indexed("memory.grow", 0x40, 0);
    code.op("i64.extend_i32_s", 0xac);
    code.set(region);
    code.i64(0);
    code.get(region);
    code.i64(16);
    code.op("i64.shl", 0x86);
    code.get(region);
    code.i64(-1);
    code.op("i64.eq", 0x51);
    code.op("select", 0x1b);
    code
}

// `rt.sys_munmap(ptr, size)`. Linear memory never shrinks, so the region goes on a free list
fn munmap() -> Code {
    let (ptr, size) = (0, 1);
    let mut code = Code::default();
    region_class(&mut code, size);
    code.set(size);
    code.get(ptr);
    code.wrap();
    code.get(size);
    code.wrap();
    code.memory("i64.load", 0x29, 3, REGIONS);
    code.memory("i64.store", 0x37, 3, 0);
    code.get(size);
    code.wrap();
    code.get(ptr);
    code.memory("i64.store", 0x37, 3, REGIONS);
    code.i64(0);
    code
}

// The offset in `REGIONS` of the list for a size
fn region_class(code: &mut Code, size: u32) {
    code.get(size);
    code.op("i64.ctz", 0x7a);
    code.i64(3);
    code.op("i64.shl", 0x86);
}

/// The runtime routines the host interface replaces, and `rt.smulh`, which wasm has no
/// instruction for. Each has its parameter count, how many locals it declares, and its code.
/// All return a word, as every LIR function does here.
fn host_functions() -> Vec<(&'static str, u32, u32, Code)> {
    // The length and bytes of the Text block in parameter 0, passed to an import
    let pass = |name: &str, import: u32| {
        let mut code = Code::default();
        code.get(0);
        code.wrap();
        code.i32(8);
        code.op("i32.add", 0x6a);
        code.get(0);
        code.wrap();
        code.memory("i32.load", 0x28, 2, 0);
        code.call(name, import);
        code
    };
    let word = |n: i64| {
        let mut code = Code::default();
        code.i64(n);
        code
    };

    let mut log = pass("env.log", LOG);
    log.i64(0);

    // `env.fault` may throw; when it returns, the trap ends the program
    let mut die = pass("env.fault", FAULT);
    die.unreachable();

    let mut clock = Code::default();
    clock.call("env.clock_now", CLOCK_NOW);

    vec![
        ("rt.log", 1, 0, log),
        ("rt.die", 1, 0, die),
        ("rt.clock_now", 0, 0, clock),
        (SMULH, 2, 1, smulh()),
        ("rt.sys_mmap", 1, 2, mmap()),
        ("rt.sys_munmap", 2, 0, munmap()),
        // Only `rt.entry` exits, and then the module's `main` returns. No import carries the code
        ("rt.sys_exit", 1, 0, word(0)),
        ("rt.sys_getpid", 0, 0, word(1)),
        ("rt.sys_gettid", 0, 0, word(1)),
        // No affinity mask, so `rt.ncpu` is 1
        ("rt.sys_getaffinity", 1, 0, word(-1)),
    ]
}

/// `Process.os` and `Process.arch`, as Rust names `wasm32-unknown-unknown`.
fn target_rodata() -> [RoData; 2] {
    [
        text_block("rt.os", "unknown"),
        text_block("rt.arch", "wasm32"),
    ]
}

// Every symbol `function` names, reports and `rt.die` included
fn references(function: &LirFn) -> Vec<String> {
    let mut found = Vec::new();
    let raise = |found: &mut Vec<String>, site: SiteId, index: usize| {
        found.extend([site_symbol(site, index), "rt.die".to_owned()]);
    };
    if let Some(site) = function.stack_site {
        raise(&mut found, site, 0);
    }
    for block in &function.blocks {
        for inst in &block.insts {
            match inst {
                Inst::Addr(_, sym) | Inst::Call(_, sym, _) => found.push(sym.clone()),
                Inst::Bin(BinOp::SMulH, ..) => found.push(SMULH.to_owned()),
                Inst::Chk(op, .., site) => {
                    let division = op.division();
                    if division.is_none_or(|d| d.zero) {
                        raise(&mut found, *site, 0);
                    }
                    if division.is_some_and(|d| d.overflow) {
                        raise(&mut found, *site, 1);
                    }
                }
                Inst::Neg(_, _, site) => raise(&mut found, *site, 0),
                _ => {}
            }
        }
        match &block.term {
            Term::Raise(site, index) => raise(&mut found, *site, *index),
            Term::TailCall(callee, _) => found.push(callee.clone()),
            _ => {}
        }
    }
    found
}

/// What becomes one wasm function.
enum Body<'a> {
    /// The code and how many locals it declares.
    Host(Code, u32),
    Lir(&'a LirFn),
    /// The members of a tail-call group as one function. Its last parameter is the block to
    /// start at.
    Group(LirFn),
    /// A member's entry: its stack check, then a call of its group at `start`.
    Member {
        function: &'a LirFn,
        group: String,
        start: BlockId,
        /// The group function's estimated frame.
        frame: u32,
    },
}

struct Func<'a> {
    name: String,
    params: u32,
    body: Body<'a>,
}

// WebAssembly 1.0 has no tail call, so the functions joined by `TailCall`s become one function
// where a tail call is a jump. They share a parameter count, and a tail call reads nothing but
// the parameters, so the members can share registers.
fn tail_groups<'a>(functions: &[&'a LirFn]) -> Vec<Vec<&'a LirFn>> {
    let mut groups: Vec<Vec<&LirFn>> = Vec::new();
    for &function in functions {
        let callees: Vec<&str> = tail_callees(function).collect();
        // The groups this function calls into or is called from, and itself
        let (joined, rest): (Vec<_>, Vec<_>) = groups.into_iter().partition(|group| {
            group.iter().any(|member| {
                callees.contains(&member.name.as_str())
                    || tail_callees(member).any(|callee| callee == function.name)
            })
        });
        groups = rest;
        groups.push(joined.into_iter().flatten().chain([function]).collect());
    }
    groups.retain(|group| group.iter().any(|f| tail_callees(f).next().is_some()));
    groups
}

fn tail_callees(function: &LirFn) -> impl Iterator<Item = &str> {
    function
        .blocks
        .iter()
        .filter_map(|block| match &block.term {
            Term::TailCall(callee, _) => Some(callee.as_str()),
            _ => None,
        })
}

// The group's function, and each member's first block in it
fn merge<'a>(group: &[&'a LirFn]) -> Result<(LirFn, HashMap<&'a str, BlockId>), String> {
    let mut starts = HashMap::new();
    let mut next = 0;
    for function in group {
        starts.insert(function.name.as_str(), next);
        next += count(function.blocks.len())?;
    }
    let mut blocks: Vec<Block> = Vec::new();
    for function in group {
        let start = starts[function.name.as_str()];
        for block in &function.blocks {
            let mut block = block.clone();
            for target in block.term.targets_mut() {
                *target += start;
            }
            if let Term::TailCall(callee, _) = &block.term {
                let to = starts.get(callee.as_str()).ok_or_else(|| {
                    internal(&format!("tail call of undefined function `{callee}`"))
                })?;
                block.term = Term::Jump(*to);
            }
            blocks.push(block);
        }
    }
    let first = group[0];
    if group.iter().any(|f| f.params != first.params) {
        let name = &first.name;
        return Err(internal(&format!(
            "the tail-call group of `{name}` has two widths"
        )));
    }
    let merged = LirFn {
        name: format!("tail.{}", first.name),
        params: first.params,
        vregs: group.iter().map(|f| f.vregs).max().unwrap_or(0),
        blocks,
        stack_site: None,
        heap: BTreeMap::new(),
        param_ranges: Vec::new(),
        lines: Lines::default(),
    };
    Ok((merged, starts))
}

/// The laid-out module: what is reachable from `rt.entry`, with an index for each function
/// and an address for each data symbol.
struct Module<'a> {
    functions: Vec<Func<'a>>,
    /// Imports take the first indices.
    indices: HashMap<String, u32>,
    addresses: HashMap<String, u32>,
    /// The bytes at [`DATA_BASE`].
    data: Vec<u8>,
    /// Where the zeroed words after `data` end.
    end: u32,
}

impl<'a> Module<'a> {
    fn new(
        program: &'a LirProgram,
        runtime: &'a [LirFn],
        profile: Profile,
    ) -> Result<Module<'a>, String> {
        let host = host_functions();
        let lir: Vec<&LirFn> = program
            .functions
            .iter()
            .chain([&program.entry])
            .chain(runtime)
            .filter(|f| host.iter().all(|(name, ..)| *name != f.name))
            .collect();
        let by_name: HashMap<&str, &LirFn> = lir.iter().map(|f| (f.name.as_str(), *f)).collect();
        let mut reached = HashSet::new();
        let mut pending = vec![program.entry.name.clone()];
        while let Some(name) = pending.pop() {
            if let Some(function) = by_name.get(name.as_str())
                && !reached.contains(&name)
            {
                pending.extend(references(function));
            }
            reached.insert(name);
        }

        let live: Vec<&LirFn> = lir
            .into_iter()
            .filter(|f| reached.contains(&f.name))
            .collect();
        let mut functions = Vec::new();
        let mut members = HashMap::new();
        for group in tail_groups(&live) {
            let (merged, starts) = merge(&group)?;
            let frame = frame_bytes(&merged);
            for (name, start) in starts {
                members.insert(name, (merged.name.clone(), start, frame));
            }
            functions.push(Func {
                name: merged.name.clone(),
                params: merged.params + 1,
                body: Body::Group(merged),
            });
        }
        functions.extend(live.into_iter().map(|function| Func {
            name: function.name.clone(),
            params: function.params,
            body: match members.remove(function.name.as_str()) {
                None => Body::Lir(function),
                Some((group, start, frame)) => Body::Member {
                    function,
                    group,
                    start,
                    frame,
                },
            },
        }));
        functions.extend(
            host.into_iter()
                .filter(|(name, ..)| reached.contains(*name))
                .map(|(name, params, locals, code)| Func {
                    name: name.to_owned(),
                    params,
                    body: Body::Host(code, locals),
                }),
        );

        let mut indices = HashMap::new();
        for (index, function) in functions.iter().enumerate() {
            let index = count(IMPORTS.len() + index)?;
            if indices.insert(function.name.clone(), index).is_some() {
                let name = &function.name;
                return Err(internal(&format!("symbol `{name}` is defined twice")));
            }
        }

        let mut rodata: Vec<RoData> = (program.rodata.iter().cloned())
            .chain(runtime::rodata())
            .chain(target_rodata())
            .filter(|block| reached.contains(&block.name))
            .collect();
        let mut bss = runtime::bss(profile);
        bss.retain(|word| reached.contains(word));
        if profile == Profile::Release {
            runtime::count_data(&mut rodata, &mut bss);
            // Reports stay whole: `env.fault` takes the text in one piece
        }
        let mut data = Vec::new();
        let mut addresses = HashMap::new();
        for block in rodata {
            data.resize(data.len().next_multiple_of(8), 0);
            addresses.insert(block.name, DATA_BASE + count(data.len())?);
            data.extend(block.bytes);
        }
        let mut end = DATA_BASE + count(data.len().next_multiple_of(8))?;
        for word in bss {
            addresses.insert(word, end);
            end += 8;
        }
        Ok(Module {
            functions,
            indices,
            addresses,
            data,
            end,
        })
    }

    fn call(&self, code: &mut Code, name: &str) -> Result<(), String> {
        let index = self
            .indices
            .get(name)
            .ok_or_else(|| internal(&format!("call of undefined function `{name}`")))?;
        code.call(name, *index);
        Ok(())
    }

    fn address(&self, code: &mut Code, symbol: &str) -> Result<(), String> {
        let at = self
            .addresses
            .get(symbol)
            .ok_or_else(|| internal(&format!("undefined data symbol `{symbol}`")))?;
        code.i64((*at).into());
        Ok(())
    }

    fn raise(&self, code: &mut Code, site: SiteId, index: usize) -> Result<(), String> {
        self.address(code, &site_symbol(site, index))?;
        self.call(code, "rt.die")?;
        code.unreachable();
        Ok(())
    }

    // Raises when the condition on the operand stack is not 0
    fn raise_if(&self, code: &mut Code, site: SiteId, index: usize) -> Result<(), String> {
        code.if_();
        self.raise(code, site, index)?;
        code.end();
        Ok(())
    }

    // The prologue's stack check; the epilogue gives `frame` back. A fault ends the program,
    // and `main` resets the count, so only returns need one
    fn enter(&self, code: &mut Code, site: SiteId, frame: i32) -> Result<(), String> {
        code.stack("i32.sub", 0x6b, frame);
        code.indexed("global.get", 0x23, 0);
        code.i32(0);
        code.op("i32.lt_s", 0x48);
        self.raise_if(code, site, 0)
    }

    /// The code of `function` and how many `i64` locals it declares past its parameters.
    fn body(&self, function: &Func) -> Result<(Code, u32), String> {
        let (mut code, locals) = match &function.body {
            Body::Host(host, locals) => (
                Code {
                    bytes: host.bytes.clone(),
                    text: host.text.clone(),
                },
                *locals,
            ),
            Body::Lir(lir) => Emitter::new(self, lir)?.emit(false)?,
            Body::Group(lir) => Emitter::new(self, lir)?.emit(true)?,
            Body::Member {
                function,
                group,
                start,
                frame,
            } => {
                let frame = function
                    .stack_site
                    .map(|site| (site, signed(frame.saturating_add(FRAME_BYTES))));
                let mut code = Code::default();
                if let Some((site, frame)) = frame {
                    self.enter(&mut code, site, frame)?;
                }
                for param in 0..function.params {
                    code.get(param);
                }
                code.i64((*start).into());
                self.call(&mut code, group)?;
                if let Some((_, frame)) = frame {
                    code.stack("i32.add", 0x6a, frame);
                }
                (code, 0)
            }
        };
        code.end();
        Ok((code, locals))
    }
}

// Clamped so that adding one frame to a count that is already negative cannot wrap
fn signed(bytes: u32) -> i32 {
    i32::try_from(bytes).unwrap_or(i32::MAX).min(1 << 30)
}

/// The estimated host stack one call of `function` takes: a word for each local and argument,
/// which is what an engine's baseline tier spills.
fn frame_bytes(function: &LirFn) -> u32 {
    let words = function
        .vregs
        .saturating_add(function.params)
        .saturating_add(2);
    words.saturating_mul(8).saturating_add(FRAME_BYTES)
}

/// Writes one LIR function. Local `params` is the block to run next, and the last local is
/// scratch for the checked operators; every register is a local around them.
struct Emitter<'a> {
    module: &'a Module<'a>,
    function: &'a LirFn,
    /// The stack check's site and the frame it charges.
    frame: Option<(SiteId, i32)>,
    code: Code,
}

impl<'a> Emitter<'a> {
    fn new(module: &'a Module, function: &'a LirFn) -> Result<Emitter<'a>, String> {
        if function.vregs > MAX_LOCALS - 2 {
            return Err(format!(
                "`{}` needs {} wasm locals, and engines accept {MAX_LOCALS}; build it with `--profile release`, or split it into smaller functions",
                function.name,
                function.vregs + 2
            ));
        }
        Ok(Emitter {
            module,
            function,
            frame: function
                .stack_site
                .map(|site| (site, signed(frame_bytes(function)))),
            code: Code::default(),
        })
    }

    fn pc(&self) -> u32 {
        self.function.params
    }

    fn scratch(&self) -> u32 {
        self.function.vregs + 1
    }

    fn local(&self, v: VReg) -> u32 {
        v + u32::from(v >= self.function.params)
    }

    fn get(&mut self, v: VReg) {
        self.code.get(self.local(v));
    }

    fn set(&mut self, v: VReg) {
        self.code.set(self.local(v));
    }

    // Blocks are laid out in order, each after the end of a wasm `block` that a jump forward
    // to it breaks out of. A jump back goes through the dispatch at the head of one loop, so
    // any control-flow graph works, and one without a jump back needs no dispatch
    fn emit(mut self, start_is_param: bool) -> Result<(Code, u32), String> {
        if let Some((site, frame)) = self.frame {
            self.module.enter(&mut self.code, site, frame)?;
        }
        let function = self.function;
        let blocks = count(function.blocks.len())?;
        let back = (0..).zip(&function.blocks).any(|(id, block)| {
            let mut term = block.term.clone();
            term.targets_mut().iter().any(|to| **to <= id)
        });
        let dispatch = start_is_param || back;
        if dispatch {
            self.code.open("loop", 0x03);
        }
        for _ in 0..blocks {
            self.code.open("block", 0x02);
        }
        if dispatch {
            self.code.get(self.pc());
            self.code.wrap();
            self.code.bytes.push(0x0e);
            uleb(&mut self.code.bytes, blocks - 1);
            (0..blocks).for_each(|depth| uleb(&mut self.code.bytes, depth));
            self.code.line(&format!("br_table 0..{}", blocks - 1));
        }
        for (id, block) in (0..).zip(&function.blocks) {
            self.code.end();
            let _ = writeln!(self.code.text, "b{id}:");
            for inst in &block.insts {
                self.inst(inst)?;
            }
            self.term(&block.term, id, blocks)?;
        }
        if dispatch {
            self.code.end();
        }
        // Every block ended by leaving
        self.code.unreachable();
        let declared = function.vregs - function.params + 2 - u32::from(start_is_param);
        Ok((self.code, declared))
    }

    // From block `from`, whose code sits inside the wasm blocks of the ones after it
    fn jump(&mut self, from: BlockId, to: BlockId, blocks: u32, nested: u32) {
        if to > from {
            self.code.br(to - from - 1 + nested);
        } else {
            self.code.i64(to.into());
            self.code.set(self.pc());
            self.code.br(blocks - 1 - from + nested);
        }
    }

    // Jumps when `cond` is not 0, or when it is 0 under `negate`
    fn jump_if(&mut self, cond: VReg, negate: bool, from: BlockId, to: BlockId, blocks: u32) {
        self.get(cond);
        if negate {
            self.code.op("i64.eqz", 0x50);
        } else {
            self.code.i64(0);
            self.code.op("i64.ne", 0x52);
        }
        if to > from {
            self.code.br_if(to - from - 1);
        } else {
            self.code.if_();
            self.jump(from, to, blocks, 1);
            self.code.end();
        }
    }

    fn term(&mut self, term: &Term, id: BlockId, blocks: u32) -> Result<(), String> {
        let next = id + 1;
        match term {
            Term::Jump(to) if *to == next => {}
            Term::Jump(to) => self.jump(id, *to, blocks, 0),
            Term::Branch(cond, then, otherwise) if *then == next => {
                self.jump_if(*cond, true, id, *otherwise, blocks);
            }
            Term::Branch(cond, then, otherwise) => {
                self.jump_if(*cond, false, id, *then, blocks);
                if *otherwise != next {
                    self.jump(id, *otherwise, blocks, 0);
                }
            }
            Term::Ret(value) => {
                if let Some((_, frame)) = self.frame {
                    self.code.stack("i32.add", 0x6a, frame);
                }
                match value {
                    Some(v) => self.get(*v),
                    None => self.code.i64(0),
                }
                self.code.op("return", 0x0f);
            }
            Term::Raise(site, index) => self.module.raise(&mut self.code, *site, *index)?,
            Term::TailCall(callee, _) => {
                return Err(internal(&format!("tail call of `{callee}` was not merged")));
            }
        }
        Ok(())
    }

    // The i32 address `a + off`, and the part of `off` left for the instruction, whose own
    // offset is unsigned
    fn at(&mut self, a: VReg, off: i32) -> u32 {
        self.get(a);
        let offset = u32::try_from(off);
        if offset.is_err() {
            self.code.i64(off.into());
            self.code.op("i64.add", 0x7c);
        }
        self.code.wrap();
        offset.unwrap_or(0)
    }

    fn inst(&mut self, inst: &Inst) -> Result<(), String> {
        match inst {
            Inst::Const(d, n) => {
                self.code.i64(*n);
                self.set(*d);
            }
            Inst::Addr(d, sym) => {
                self.module.address(&mut self.code, sym)?;
                self.set(*d);
            }
            Inst::Move(d, a) => {
                self.get(*a);
                self.set(*d);
            }
            Inst::Load(d, a, off) => {
                let offset = self.at(*a, *off);
                self.code.memory("i64.load", 0x29, 3, offset);
                self.set(*d);
            }
            Inst::Load8(d, a, off) => {
                let offset = self.at(*a, *off);
                self.code.memory("i64.load8_u", 0x31, 0, offset);
                self.set(*d);
            }
            Inst::Store(a, off, b) => {
                let offset = self.at(*a, *off);
                self.get(*b);
                self.code.memory("i64.store", 0x37, 3, offset);
            }
            Inst::Store8(a, off, b) => {
                let offset = self.at(*a, *off);
                self.get(*b);
                self.code.memory("i64.store8", 0x3c, 0, offset);
            }
            Inst::Bin(BinOp::SMulH, d, a, b) => {
                self.get(*a);
                self.get(*b);
                self.module.call(&mut self.code, SMULH)?;
                self.set(*d);
            }
            Inst::Bin(op, d, a, b) => {
                let (name, code) = match op {
                    BinOp::Add => ("i64.add", 0x7c),
                    BinOp::Sub => ("i64.sub", 0x7d),
                    BinOp::Mul => ("i64.mul", 0x7e),
                    BinOp::And => ("i64.and", 0x83),
                    BinOp::Or => ("i64.or", 0x84),
                    BinOp::Shl => ("i64.shl", 0x86),
                    BinOp::Shr => ("i64.shr_u", 0x88),
                    BinOp::UDiv => ("i64.div_u", 0x80),
                    BinOp::URem => ("i64.rem_u", 0x82),
                    BinOp::SDiv => ("i64.div_s", 0x7f),
                    BinOp::SRem => ("i64.rem_s", 0x81),
                    BinOp::Sar => ("i64.shr_s", 0x87),
                    BinOp::SMulH => return Err(internal("`smulh` is a call")),
                };
                self.binary(*a, *b, name, code);
                self.set(*d);
            }
            Inst::Cmp(op, d, a, b) => {
                let (name, code) = match op {
                    CmpOp::Eq => ("i64.eq", 0x51),
                    CmpOp::Ne => ("i64.ne", 0x52),
                    CmpOp::Lt => ("i64.lt_s", 0x53),
                    CmpOp::ULt => ("i64.lt_u", 0x54),
                    CmpOp::Gt => ("i64.gt_s", 0x55),
                    CmpOp::Le => ("i64.le_s", 0x57),
                    CmpOp::Ge => ("i64.ge_s", 0x59),
                };
                self.binary(*a, *b, name, code);
                self.code.op("i64.extend_i32_u", 0xad);
                self.set(*d);
            }
            Inst::Chk(op, d, a, b, site) => self.checked(*op, *d, *a, *b, *site)?,
            Inst::Neg(d, a, site) => {
                self.is(*a, i64::MIN);
                self.module.raise_if(&mut self.code, *site, 0)?;
                self.code.i64(0);
                self.get(*a);
                self.code.op("i64.sub", 0x7d);
                self.set(*d);
            }
            Inst::Call(d, callee, args) => {
                for arg in args {
                    self.get(*arg);
                }
                self.module.call(&mut self.code, callee)?;
                match d {
                    Some(d) => self.set(*d),
                    None => self.code.op("drop", 0x1a),
                }
            }
        }
        Ok(())
    }

    fn binary(&mut self, a: VReg, b: VReg, name: &str, code: u8) {
        self.get(a);
        self.get(b);
        self.code.op(name, code);
    }

    fn is(&mut self, a: VReg, n: i64) {
        self.get(a);
        self.code.i64(n);
        self.code.op("i64.eq", 0x51);
    }

    // a == INT_MIN and b == -1
    fn is_min_by_minus_one(&mut self, a: VReg, b: VReg) {
        self.is(a, i64::MIN);
        self.is(b, -1);
        self.code.op("i32.and", 0x71);
    }

    fn checked(
        &mut self,
        op: ChkOp,
        d: VReg,
        a: VReg,
        b: VReg,
        site: SiteId,
    ) -> Result<(), String> {
        if let Some(division) = op.division() {
            if division.zero {
                self.get(b);
                self.code.op("i64.eqz", 0x50);
                self.module.raise_if(&mut self.code, site, 0)?;
            }
            if division.overflow {
                self.is_min_by_minus_one(a, b);
                self.module.raise_if(&mut self.code, site, 1)?;
            }
            let (name, code) = if division.rem {
                ("i64.rem_s", 0x81)
            } else {
                ("i64.div_s", 0x7f)
            };
            self.binary(a, b, name, code);
            self.set(d);
            return Ok(());
        }
        let scratch = self.scratch();
        match op {
            ChkOp::Add | ChkOp::Sub => {
                let (name, code) = match op {
                    ChkOp::Add => ("i64.add", 0x7c),
                    _ => ("i64.sub", 0x7d),
                };
                // Overflow is a result whose sign differs from `a`'s, and from `b`'s for a sum
                // or from the opposite of `b`'s for a difference
                self.binary(a, b, name, code);
                self.code.tee(scratch);
                self.get(a);
                self.code.op("i64.xor", 0x85);
                if op == ChkOp::Add {
                    self.code.get(scratch);
                } else {
                    self.get(a);
                }
                self.get(b);
                self.code.op("i64.xor", 0x85);
                self.code.op("i64.and", 0x83);
                self.code.i64(0);
                self.code.op("i64.lt_s", 0x53);
                self.module.raise_if(&mut self.code, site, 0)?;
            }
            ChkOp::Mul => self.checked_mul(a, b, site)?,
            _ => unreachable!("a division"),
        }
        self.code.get(scratch);
        self.set(d);
        Ok(())
    }

    // The product, checked by dividing it back unless both factors fit in 32 bits, where it
    // cannot overflow. `INT_MIN * -1` is tested first, because dividing its product traps
    fn checked_mul(&mut self, a: VReg, b: VReg, site: SiteId) -> Result<(), String> {
        let scratch = self.scratch();
        self.binary(a, b, "i64.mul", 0x7e);
        self.code.set(scratch);
        for v in [a, b] {
            self.get(v);
            self.code.i64(1 << 31);
            self.code.op("i64.add", 0x7c);
        }
        self.code.op("i64.or", 0x84);
        self.code.i64(32);
        self.code.op("i64.shr_u", 0x88);
        self.code.i64(0);
        self.code.op("i64.ne", 0x52);
        self.code.if_();
        self.is_min_by_minus_one(a, b);
        self.module.raise_if(&mut self.code, site, 0)?;
        self.get(b);
        self.code.i64(0);
        self.code.op("i64.ne", 0x52);
        self.code.if_();
        self.code.get(scratch);
        self.get(b);
        self.code.op("i64.div_s", 0x7f);
        self.get(a);
        self.code.op("i64.ne", 0x52);
        self.module.raise_if(&mut self.code, site, 0)?;
        self.code.end();
        self.code.end();
        Ok(())
    }
}

/// The instructions of `program`'s user functions, as `lingua asm --target wasm32` prints
/// them. The functions of a tail-call group come first, as one `tail.` function.
///
/// # Errors
/// As [`link`].
pub fn dump(program: &LirProgram, profile: Profile) -> Result<String, String> {
    let runtime = runtime::functions(profile);
    let module = Module::new(program, &runtime, profile)?;
    let mut out = Vec::new();
    for function in &module.functions {
        let user = matches!(function.body, Body::Group(_))
            || program.functions.iter().any(|f| f.name == function.name);
        if !user {
            continue;
        }
        let (code, locals) = module.body(function)?;
        out.push(format!(
            "func ${} params={} locals={locals}\n{}",
            function.name, function.params, code.text
        ));
    }
    Ok(out.join("\n"))
}

fn section(out: &mut Vec<u8>, id: u8, items: &[Vec<u8>]) -> Result<(), String> {
    let mut body = Vec::new();
    uleb(&mut body, count(items.len())?);
    body.extend(items.concat());
    out.push(id);
    sized(out, &body)
}

/// Links `program` into a module. Only what `rt.entry` reaches is in it, for both profiles.
///
/// # Errors
/// An undefined or doubly defined symbol, or a function with more locals than engines accept.
pub fn link(program: &LirProgram, profile: Profile) -> Result<Vec<u8>, String> {
    let runtime = runtime::functions(profile);
    let module = Module::new(program, &runtime, profile)?;

    let mut types: Vec<Vec<u8>> = Vec::new();
    let mut type_of = |params: &[u8], results: &[u8]| -> Result<Vec<u8>, String> {
        let mut ty = vec![0x60];
        sized(&mut ty, params)?;
        sized(&mut ty, results)?;
        let at = types.iter().position(|t| *t == ty).unwrap_or_else(|| {
            types.push(ty);
            types.len() - 1
        });
        let mut index = Vec::new();
        uleb(&mut index, count(at)?);
        Ok(index)
    };

    let mut imports = Vec::new();
    for (name, params, results) in IMPORTS {
        let mut import = Vec::new();
        sized(&mut import, b"env")?;
        sized(&mut import, name.as_bytes())?;
        import.push(0);
        import.extend(type_of(params, results)?);
        imports.push(import);
    }

    let (mut functions, mut bodies) = (Vec::new(), Vec::new());
    let mut define = |ty: Vec<u8>, locals: u32, code: &Code| -> Result<(), String> {
        functions.push(ty);
        let mut body = Vec::new();
        if locals == 0 {
            body.push(0);
        } else {
            body.push(1);
            uleb(&mut body, locals);
            body.push(I64);
        }
        body.extend(&code.bytes);
        let mut item = Vec::new();
        sized(&mut item, &body)?;
        bodies.push(item);
        Ok(())
    };
    for function in &module.functions {
        let (code, locals) = module.body(function)?;
        let params = vec![I64; function.params as usize];
        define(type_of(&params, &[I64])?, locals, &code)?;
    }
    let mut main = Code::default();
    main.i32(STACK_BYTES);
    main.indexed("global.set", 0x24, 0);
    module.call(&mut main, &program.entry.name)?;
    main.op("drop", 0x1a);
    main.end();
    define(type_of(&[], &[])?, 0, &main)?;

    // No maximum, so the heap can grow to 4 GiB
    let mut memory = vec![0];
    uleb(&mut memory, module.end.div_ceil(PAGE));

    let mut stack = vec![I32, 1, 0x41];
    sleb(&mut stack, STACK_BYTES.into());
    stack.push(0x0b);

    let mut exports = Vec::new();
    let main_index = count(IMPORTS.len() + module.functions.len())?;
    for (name, kind, index) in [("memory", 2, 0), ("main", 0, main_index)] {
        let mut export = Vec::new();
        sized(&mut export, name.as_bytes())?;
        export.push(kind);
        uleb(&mut export, index);
        exports.push(export);
    }

    let mut data = vec![0, 0x41];
    sleb(&mut data, DATA_BASE.into());
    data.push(0x0b);
    sized(&mut data, &module.data)?;

    let mut out = b"\0asm\x01\0\0\0".to_vec();
    for (id, items) in [
        (1, &types[..]),
        (2, &imports),
        (3, &functions),
        (5, &[memory]),
        (6, &[stack]),
        (7, &exports),
        (10, &bodies),
        (11, &[data]),
    ] {
        section(&mut out, id, items)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::lir::FnBuilder;

    fn program(functions: Vec<LirFn>, main: &str) -> LirProgram {
        let mut entry = FnBuilder::new("rt.entry", 0, None);
        entry.call_void(main, &[]);
        entry.ret(None);
        LirProgram {
            functions,
            entry: entry.finish(),
            rodata: Vec::new(),
            sites: Vec::new(),
            shapes: Vec::new(),
            host: None,
            imports: Vec::new(),
        }
    }

    #[test]
    fn leb128_is_minimal_and_signed_values_keep_their_sign() {
        let unsigned = |n| {
            let mut out = Vec::new();
            uleb(&mut out, n);
            out
        };
        assert_eq!(unsigned(0), [0]);
        assert_eq!(unsigned(127), [0x7f]);
        assert_eq!(unsigned(128), [0x80, 1]);
        assert_eq!(unsigned(624_485), [0xe5, 0x8e, 0x26]);
        assert_eq!(unsigned(u32::MAX), [0xff, 0xff, 0xff, 0xff, 0x0f]);
        let signed = |n| {
            let mut out = Vec::new();
            sleb(&mut out, n);
            out
        };
        assert_eq!(signed(63), [0x3f]);
        assert_eq!(signed(64), [0xc0, 0]);
        assert_eq!(signed(-1), [0x7f]);
        assert_eq!(signed(-64), [0x40]);
        assert_eq!(signed(-65), [0xbf, 0x7f]);
        assert_eq!(signed(-123_456), [0xc0, 0xbb, 0x78]);
        assert_eq!(signed(i64::MIN), [[0x80; 9].as_slice(), &[0x7f]].concat());
        assert_eq!(signed(i64::MAX), [[0xff; 9].as_slice(), &[0]].concat());
    }

    #[test]
    fn a_jump_back_dispatches_and_a_jump_forward_breaks_out() {
        let mut b = FnBuilder::new("m.main", 0, None);
        let n = b.konst(3);
        b.while_(|_| n, |b| b.add_imm(n, -1));
        b.ret(Some(n));
        assert_eq!(
            dump(&program(vec![b.finish()], "m.main"), Profile::Debug).unwrap(),
            "func $m.main params=0 locals=4
  loop
  block
  block
  block
  block
  local.get 0
  i32.wrap_i64
  br_table 0..3
  end
b0:
  i64.const 3
  local.set 1
  end
b1:
  local.get 1
  i64.eqz
  br_if 1
  end
b2:
  i64.const -1
  local.set 2
  local.get 1
  local.get 2
  i64.add
  local.set 1
  i64.const 1
  local.set 0
  br 1
  end
b3:
  local.get 1
  return
  end
  unreachable
  end
"
        );
    }

    #[test]
    fn functions_joined_by_tail_calls_become_one() {
        let hop = |name: &str, to: &str| {
            let mut b = FnBuilder::new(name, 0, None);
            b.tail_call(to, 1);
            b.finish()
        };
        let mut plain = FnBuilder::new("m.main", 0, None);
        plain.call_void("m.a", &[]);
        plain.ret(None);
        let functions = vec![
            hop("m.a", "m.b"),
            plain.finish(),
            hop("m.b", "m.c"),
            hop("m.c", "m.a"),
            hop("m.dead", "m.a"),
        ];
        let program = program(functions, "m.main");
        let text = dump(&program, Profile::Debug).unwrap();
        let names: Vec<&str> = text
            .lines()
            .filter_map(|line| line.strip_prefix("func $")?.split(' ').next())
            .collect();
        assert_eq!(names, ["tail.m.a", "m.a", "m.main", "m.b", "m.c"]);
        assert!(!text.contains("m.dead"));
    }

    #[test]
    fn an_undefined_symbol_is_an_error() {
        assert_eq!(
            link(&program(Vec::new(), "m.main"), Profile::Debug),
            Err("internal error: call of undefined function `m.main`".to_owned())
        );
    }
}

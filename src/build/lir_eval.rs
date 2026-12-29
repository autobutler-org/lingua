//! A test-only LIR evaluator (docs/build.md, Testing): runs runtime routines and lowered
//! programs on any host, with the system-call shims modeled in Rust.
// ponytail: test-only LIR evaluator; drop it if end-to-end tests come to cover every routine
// on every CI target.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use super::lir::{BinOp, ChkOp, CmpOp, Inst, LirFn, LirProgram, RoData, Term, site_symbol};
use super::target::linux_amd64::OPEN_FLAGS;
use super::{Profile, runtime};

const NULL_PAGE: usize = 0x1000;

/// Why evaluation stopped short of a return.
#[derive(Debug, PartialEq)]
pub enum Stop {
    Exit(i64),
}

// How a function body ended: a return, or a tail call of `callee` with these arguments
enum Exit<'a> {
    Ret(u64),
    Tail(&'a str, Vec<u64>),
}

#[allow(clippy::struct_excessive_bools)]
pub struct Machine<'a> {
    functions: HashMap<&'a str, &'a LirFn>,
    symbols: HashMap<String, u64>,
    mem: Vec<u8>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Each `sys_write` writes at most this many bytes, and every other call fails `EINTR`.
    pub short_writes: Option<usize>,
    writes: usize,
    /// What each write to stdout returns instead.
    pub stdout_fails: Option<i64>,
    /// What each `sys_read` gives: bytes, of which a short buffer leaves the rest for the next, or
    /// a negative error number. No bytes, or nothing left here, is the end of input.
    pub stdin: VecDeque<Result<Vec<u8>, i64>>,
    /// The files by path, in place of the host's.
    pub files: HashMap<Vec<u8>, Vec<u8>>,
    /// What opening a file, reading one, or writing one returns instead.
    pub file_fails: [Option<i64>; 3],
    // The path each descriptor over 2 was opened with, and how much of the file it has read
    opened: HashMap<u64, (Vec<u8>, usize)>,
    /// The open descriptors.
    pub descriptors: BTreeSet<u64>,
    pub open_fails: bool,
    pub sigpipe_ignored: bool,
    pub mmap_fails: bool,
    /// Calls of `rt.alloc` so far.
    pub allocs: usize,
    /// Calls deeper than this fail the callee's stack check, if it has one.
    pub max_depth: usize,
    depth: usize,
    /// The blocks `rt.alloc` returned that `rt.free` has not taken back. `Release` only.
    pub live: HashSet<u64>,
    counted: bool,
    /// Calls of `rt.sys_mmap`, the bytes now mapped, and the most mapped at once.
    pub maps: usize,
    pub mapped: usize,
    pub peak: usize,
    /// Unmapped runs by size, for `rt.sys_mmap` to reuse.
    unmapped: HashMap<usize, Vec<u64>>,
}

impl<'a> Machine<'a> {
    /// A machine holding `functions` (user, and the runtime's for `profile`) and `rodata`, plus
    /// the runtime's rodata, `rt.os`/`rt.arch`, and `.bss`.
    #[must_use]
    pub fn new(functions: &'a [LirFn], rodata: &[RoData], profile: Profile) -> Machine<'a> {
        let mut machine = Machine {
            functions: functions.iter().map(|f| (f.name.as_str(), f)).collect(),
            symbols: HashMap::new(),
            mem: vec![0; NULL_PAGE],
            stdout: Vec::new(),
            stderr: Vec::new(),
            short_writes: None,
            writes: 0,
            stdout_fails: None,
            stdin: VecDeque::new(),
            files: HashMap::new(),
            file_fails: [None; 3],
            opened: HashMap::new(),
            descriptors: [0, 1, 2].into(),
            open_fails: false,
            sigpipe_ignored: false,
            mmap_fails: false,
            allocs: 0,
            max_depth: 1000,
            depth: 0,
            live: HashSet::new(),
            counted: profile == Profile::Release,
            maps: 0,
            mapped: 0,
            peak: 0,
            unmapped: HashMap::new(),
        };
        let target = [
            super::lir::text_block("rt.os", "linux"),
            super::lir::text_block("rt.arch", "x86_64"),
        ];
        let mut rodata: Vec<RoData> = rodata
            .iter()
            .cloned()
            .chain(runtime::rodata())
            .chain(runtime::host::rodata())
            .chain(target)
            .collect();
        let mut bss = runtime::bss(profile);
        bss.extend(runtime::host::BSS.map(str::to_owned));
        if machine.counted {
            runtime::count_data(&mut rodata, &mut bss);
            runtime::compact_reports(&mut rodata);
        }
        for block in rodata {
            let at = machine.place(&block.bytes);
            machine.symbols.insert(block.name, at);
        }
        for name in bss {
            let at = machine.place(&[0; 8]);
            machine.symbols.insert(name, at);
        }
        machine
    }

    fn place(&mut self, bytes: &[u8]) -> u64 {
        let at = self.mem.len().next_multiple_of(8);
        self.mem.resize(at, 0);
        self.mem.extend(bytes);
        at as u64
    }

    /// Lays out `argv` the way the kernel does (`argc`, pointers, NUL, then the strings)
    /// and points `rt.argp` at it.
    pub fn set_argv(&mut self, argv: &[&[u8]]) {
        let strings: Vec<u64> = argv
            .iter()
            .map(|arg| self.place(&[*arg, &[0]].concat()))
            .collect();
        let mut words = vec![argv.len() as u64];
        words.extend(strings);
        words.push(0);
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let at = self.place(&bytes);
        let slot = self.symbols["rt.argp"];
        self.store(slot, at);
    }

    fn index(&self, addr: u64, len: usize) -> usize {
        let at = usize::try_from(addr).unwrap();
        assert!(
            at >= NULL_PAGE && at + len <= self.mem.len(),
            "bad access at {addr:#x}"
        );
        at
    }

    #[must_use]
    pub fn load(&self, addr: u64) -> u64 {
        let at = self.index(addr, 8);
        u64::from_le_bytes(self.mem[at..at + 8].try_into().unwrap())
    }

    pub fn store(&mut self, addr: u64, value: u64) {
        let at = self.index(addr, 8);
        self.mem[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    // `bytes` as an immortal block
    fn place_block(&mut self, bytes: &[u8]) -> u64 {
        self.place(&runtime::IMMORTAL.to_le_bytes());
        self.place(bytes)
    }

    /// A fresh immortal Text block holding `text`.
    pub fn text(&mut self, text: &[u8]) -> u64 {
        let mut bytes = (text.len() as u64).to_le_bytes().to_vec();
        bytes.extend(text);
        self.place_block(&bytes)
    }

    /// The bytes of the Text block at `addr`.
    #[must_use]
    pub fn read_text(&self, addr: u64) -> Vec<u8> {
        let len = usize::try_from(self.load(addr)).unwrap();
        let at = self.index(addr + 8, len);
        self.mem[at..at + len].to_vec()
    }

    /// A fresh immortal list of `words`.
    pub fn list(&mut self, words: &[u64]) -> u64 {
        let bytes: Vec<u8> = std::iter::once(words.len() as u64)
            .chain(words.iter().copied())
            .flat_map(u64::to_le_bytes)
            .collect();
        self.place_block(&bytes)
    }

    /// The words of the list at `addr`.
    #[must_use]
    pub fn read_list(&self, addr: u64) -> Vec<u64> {
        (0..self.load(addr))
            .map(|i| self.load(addr + 8 + 8 * i))
            .collect()
    }

    #[must_use]
    pub fn symbol(&self, name: &str) -> u64 {
        self.symbols[name]
    }

    // As `rt.fault`
    fn raise(&mut self, symbol: &str) -> Stop {
        let report = self.symbols[symbol];
        self.call("rt.die", &[report]).unwrap_err()
    }

    #[allow(clippy::too_many_lines)]
    fn shim(&mut self, name: &str, args: &[u64]) -> Result<u64, Stop> {
        Ok(match name {
            "rt.sys_write" => {
                if let (1, Some(error)) = (args[0], self.stdout_fails) {
                    return Ok(error.cast_unsigned());
                }
                self.writes += 1;
                if self.short_writes.is_some() && self.writes.is_multiple_of(2) {
                    return Ok((-4i64).cast_unsigned());
                }
                let len = usize::try_from(args[2]).unwrap();
                let len = self.short_writes.map_or(len, |most| len.min(most));
                let at = self.index(args[1], len);
                let bytes = self.mem[at..at + len].to_vec();
                match args[0] {
                    1 => self.stdout.extend(bytes),
                    2 => self.stderr.extend(bytes),
                    fd => {
                        if let Some(error) = self.file_fails[2] {
                            return Ok(error.cast_unsigned());
                        }
                        let (path, _) = &self.opened[&fd];
                        self.files.get_mut(path).unwrap().extend(bytes);
                    }
                }
                len as u64
            }
            "rt.sys_read" => {
                if let Some((path, read)) = self.opened.get_mut(&args[0]) {
                    if let Some(error) = self.file_fails[1] {
                        return Ok(error.cast_unsigned());
                    }
                    let rest = &self.files[path][*read..];
                    let bytes = rest[..rest.len().min(usize::try_from(args[2]).unwrap())].to_vec();
                    *read += bytes.len();
                    let at = self.index(args[1], bytes.len());
                    self.mem[at..at + bytes.len()].copy_from_slice(&bytes);
                    return Ok(bytes.len() as u64);
                }
                assert_eq!(args[0], 0, "a read of a descriptor that is not open");
                let mut bytes = match self.stdin.pop_front() {
                    None => return Ok(0),
                    Some(Err(error)) => return Ok(error.cast_unsigned()),
                    Some(Ok(bytes)) => bytes,
                };
                let len = bytes.len().min(usize::try_from(args[2]).unwrap());
                let rest = bytes.split_off(len);
                if !rest.is_empty() {
                    self.stdin.push_front(Ok(rest));
                }
                let at = self.index(args[1], len);
                self.mem[at..at + len].copy_from_slice(&bytes);
                len as u64
            }
            "rt.sys_open" if self.open_fails => (-2i64).cast_unsigned(),
            "rt.sys_open" => {
                let at = self.index(args[0], 1);
                let len = self.mem[at..].iter().position(|&byte| byte == 0).unwrap();
                let path = self.mem[at..at + len].to_vec();
                let file = path != b"/dev/null";
                if file {
                    if let Some(error) = self.file_fails[0] {
                        return Ok(error.cast_unsigned());
                    }
                    assert_eq!(args[2], 0o666);
                    let flags = args[1].cast_signed();
                    if flags == OPEN_FLAGS.write {
                        self.files.insert(path.clone(), Vec::new());
                    } else {
                        assert_eq!(flags, OPEN_FLAGS.read);
                        if !self.files.contains_key(&path) {
                            return Ok((-2i64).cast_unsigned());
                        }
                    }
                }
                let fd = (0..64).find(|fd| !self.descriptors.contains(fd)).unwrap();
                self.descriptors.insert(fd);
                if file {
                    self.opened.insert(fd, (path, 0));
                }
                fd
            }
            "rt.sys_close" => {
                assert!(self.descriptors.remove(&args[0]), "close of {}", args[0]);
                self.opened.remove(&args[0]);
                0
            }
            "rt.sys_ignore_sigpipe" => {
                self.sigpipe_ignored = true;
                0
            }
            "rt.sys_exit" => return Err(Stop::Exit(args[0].cast_signed())),
            "rt.sys_mmap" if self.mmap_fails => 0,
            "rt.sys_mmap" => {
                let size = usize::try_from(args[0]).unwrap();
                self.maps += 1;
                self.mapped += size;
                self.peak = self.peak.max(self.mapped);
                if let Some(at) = self.unmapped.get_mut(&size).and_then(Vec::pop) {
                    return Ok(at);
                }
                let at = self.mem.len().next_multiple_of(0x1000);
                self.mem.resize(at + size, 0);
                at as u64
            }
            "rt.sys_munmap" => {
                let size = usize::try_from(args[1]).unwrap();
                self.mapped -= size;
                self.unmapped.entry(size).or_default().push(args[0]);
                0
            }
            "rt.sys_clock" => {
                self.store(args[0], 1_700_000_000);
                self.store(args[0] + 8, 5);
                0
            }
            "rt.sys_getpid" => 42,
            "rt.sys_gettid" => 43,
            "rt.sys_getaffinity" => {
                self.store(args[0], 0b1011_0000_0001);
                8
            }
            _ => panic!("call of undefined `{name}`"),
        })
    }

    // Holds `rt.free` to one call per live block, and overwrites the block, so that a later
    // read through a stale pointer is a bad access
    fn check_free(&mut self, ptr: u64) {
        assert!(self.live.remove(&ptr), "free of dead block {ptr:#x}");
        let size = usize::try_from(self.load(ptr - 16)).unwrap() - 16;
        let at = self.index(ptr, size);
        self.mem[at..at + size].fill(0xdb);
    }

    /// Calls `name` with `args` under the Lingua ABI.
    ///
    /// # Errors
    /// `Stop::Exit` when the program exits, faults, or raises.
    pub fn call(&mut self, name: &str, args: &[u64]) -> Result<u64, Stop> {
        // A tail call replaces the frame: the callee runs at the same depth, after its check
        let (mut name, mut args) = (name, args.to_vec());
        self.allocs += usize::from(name == "rt.alloc");
        loop {
            let Some(&function) = self.functions.get(name) else {
                return self.shim(name, &args);
            };
            assert_eq!(args.len(), function.params as usize, "arity of {name}");
            if let (Some(site), true) = (function.stack_site, self.depth >= self.max_depth) {
                return Err(self.raise(&site_symbol(site, 0)));
            }
            if self.counted && name == "rt.free" {
                self.check_free(args[0]);
            }
            let allocates = self.counted && name == "rt.alloc";
            self.depth += 1;
            let result = self.run(function, &args);
            self.depth -= 1;
            match result? {
                Exit::Ret(value) => {
                    if allocates {
                        assert!(self.live.insert(value), "live block {value:#x} given out");
                    }
                    return Ok(value);
                }
                Exit::Tail(callee, callee_args) => (name, args) = (callee, callee_args),
            }
        }
    }

    #[allow(clippy::too_many_lines, clippy::many_single_char_names)]
    fn run(&mut self, function: &'a LirFn, args: &[u64]) -> Result<Exit<'a>, Stop> {
        let mut function = function;
        let mut v = vec![0u64; function.vregs as usize];
        v[..args.len()].copy_from_slice(args);
        let mut block = &function.blocks[0];
        loop {
            for inst in &block.insts {
                match inst {
                    Inst::Const(d, n) => v[*d as usize] = n.cast_unsigned(),
                    Inst::Addr(d, sym) => {
                        v[*d as usize] = *self
                            .symbols
                            .get(sym)
                            .unwrap_or_else(|| panic!("undefined symbol `{sym}`"));
                    }
                    Inst::Move(d, a) => v[*d as usize] = v[*a as usize],
                    Inst::Load(d, a, off) => {
                        v[*d as usize] =
                            self.load(v[*a as usize].wrapping_add_signed((*off).into()));
                    }
                    Inst::Store(a, off, b) => {
                        let at = v[*a as usize].wrapping_add_signed((*off).into());
                        self.store(at, v[*b as usize]);
                    }
                    Inst::Load8(d, a, off) => {
                        let at = self.index(v[*a as usize].wrapping_add_signed((*off).into()), 1);
                        v[*d as usize] = u64::from(self.mem[at]);
                    }
                    Inst::Store8(a, off, b) => {
                        let at = self.index(v[*a as usize].wrapping_add_signed((*off).into()), 1);
                        self.mem[at] = v[*b as usize].to_le_bytes()[0];
                    }
                    Inst::Bin(op, d, a, b) => {
                        let (a, b) = (v[*a as usize], v[*b as usize]);
                        v[*d as usize] = match op {
                            BinOp::Add => a.wrapping_add(b),
                            BinOp::Sub => a.wrapping_sub(b),
                            BinOp::Mul => a.wrapping_mul(b),
                            BinOp::And => a & b,
                            BinOp::Or => a | b,
                            BinOp::Shl => a << (b & 63),
                            BinOp::Shr => a >> (b & 63),
                            BinOp::UDiv => a / b,
                            BinOp::URem => a % b,
                            // Panics where a dropped check would have fired
                            BinOp::SDiv => {
                                let (a, b) = (a.cast_signed(), b.cast_signed());
                                a.checked_div(b).unwrap().cast_unsigned()
                            }
                            BinOp::SRem => {
                                let (a, b) = (a.cast_signed(), b.cast_signed());
                                a.checked_rem(b).unwrap().cast_unsigned()
                            }
                            BinOp::SMulH => {
                                let product =
                                    i128::from(a.cast_signed()) * i128::from(b.cast_signed());
                                i64::try_from(product >> 64).unwrap().cast_unsigned()
                            }
                            BinOp::Sar => (a.cast_signed() >> (b & 63)).cast_unsigned(),
                        };
                    }
                    Inst::Chk(op, d, a, b, site) => {
                        let (a, b) = (v[*a as usize].cast_signed(), v[*b as usize].cast_signed());
                        let result = match op {
                            ChkOp::Add => a.checked_add(b).ok_or(0),
                            ChkOp::Sub => a.checked_sub(b).ok_or(0),
                            ChkOp::Mul => a.checked_mul(b).ok_or(0),
                            _ if b == 0 => Err(0),
                            ChkOp::Div | ChkOp::DivZero | ChkOp::DivOver => {
                                a.checked_div(b).ok_or(1)
                            }
                            ChkOp::Rem | ChkOp::RemZero | ChkOp::RemOver => {
                                a.checked_rem(b).ok_or(1)
                            }
                        };
                        if let (Some(division), Err(index)) = (op.division(), result) {
                            let made = [division.zero, division.overflow][index];
                            assert!(made, "a dropped check fires: {a} {op:?} {b}");
                        }
                        match result {
                            Ok(n) => v[*d as usize] = n.cast_unsigned(),
                            Err(index) => return Err(self.raise(&site_symbol(*site, index))),
                        }
                    }
                    Inst::Neg(d, a, site) => match v[*a as usize].cast_signed().checked_neg() {
                        Some(n) => v[*d as usize] = n.cast_unsigned(),
                        None => return Err(self.raise(&site_symbol(*site, 0))),
                    },
                    Inst::Cmp(op, d, a, b) => {
                        let (ua, ub) = (v[*a as usize], v[*b as usize]);
                        let (a, b) = (ua.cast_signed(), ub.cast_signed());
                        v[*d as usize] = u64::from(match op {
                            CmpOp::Eq => a == b,
                            CmpOp::Ne => a != b,
                            CmpOp::Lt => a < b,
                            CmpOp::Le => a <= b,
                            CmpOp::Gt => a > b,
                            CmpOp::Ge => a >= b,
                            CmpOp::ULt => ua < ub,
                        });
                    }
                    Inst::Call(d, f, a) => {
                        let values: Vec<u64> = a.iter().map(|r| v[*r as usize]).collect();
                        let result = self.call(f, &values)?;
                        if let Some(d) = d {
                            v[*d as usize] = result;
                        }
                    }
                }
            }
            block = match block.term {
                Term::Jump(to) => &function.blocks[to as usize],
                Term::Branch(c, then, otherwise) => {
                    &function.blocks[if v[c as usize] == 0 { otherwise } else { then } as usize]
                }
                Term::Ret(value) => return Ok(Exit::Ret(value.map_or(0, |r| v[r as usize]))),
                Term::Raise(site, index) => {
                    return Err(self.raise(&site_symbol(site, index)));
                }
                // A tail call of a function runs it in this frame, at this depth, after the
                // check `call` would make; only a shim goes back through `call`
                Term::TailCall(ref callee, passed) => {
                    let Some(&next) = self.functions.get(callee.as_str()) else {
                        return Ok(Exit::Tail(callee, v[..passed as usize].to_vec()));
                    };
                    assert_eq!(passed, next.params, "arity of {callee}");
                    if let (Some(site), true) = (next.stack_site, self.depth > self.max_depth) {
                        return Err(self.raise(&site_symbol(site, 0)));
                    }
                    function = next;
                    v.truncate(passed as usize);
                    v.resize(function.vregs as usize, 0);
                    &function.blocks[0]
                }
            };
        }
    }
}

/// What a program did, and what it did to the heap.
pub struct Run {
    /// stdout, stderr, and the exit code.
    pub output: (Vec<u8>, Vec<u8>, i64),
    /// Blocks never freed, calls of `rt.sys_mmap`, and the most bytes mapped at once.
    pub live: usize,
    pub maps: usize,
    pub peak: usize,
}

/// Runs a lowered [`Profile::Debug`] program from `rt.entry` with `argv`: the exit code and
/// stderr.
#[must_use]
pub fn run_program(program: &LirProgram, argv: &[&[u8]]) -> (i64, String) {
    let (_, stderr, code) = run_full(program, Profile::Debug, argv, 1000).output;
    (code, String::from_utf8_lossy(&stderr).into_owned())
}

/// Runs a program lowered for `profile` with calls up to `max_depth` deep.
#[must_use]
pub fn run_full(program: &LirProgram, profile: Profile, argv: &[&[u8]], max_depth: usize) -> Run {
    run_with_stdin(program, profile, argv, max_depth, b"")
}

/// As [`run_full`], with `stdin` to read.
#[must_use]
pub fn run_with_stdin(
    program: &LirProgram,
    profile: Profile,
    argv: &[&[u8]],
    max_depth: usize,
    stdin: &[u8],
) -> Run {
    let owned: Vec<LirFn> = program
        .functions
        .iter()
        .chain([&program.entry])
        .cloned()
        .chain(runtime::functions(profile))
        .chain(runtime::host::functions(profile, &OPEN_FLAGS))
        .collect();
    let mut machine = Machine::new(&owned, &program.rodata, profile);
    machine.max_depth = max_depth;
    machine.set_argv(argv);
    machine.stdin.push_back(Ok(stdin.to_vec()));
    let Err(Stop::Exit(code)) = machine.call("rt.entry", &[]) else {
        panic!("rt.entry returned instead of exiting");
    };
    Run {
        output: (machine.stdout, machine.stderr, code),
        live: machine.live.len(),
        maps: machine.maps,
        peak: machine.peak,
    }
}

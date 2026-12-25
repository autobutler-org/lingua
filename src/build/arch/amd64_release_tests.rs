//! `select_release` against `select`: both run in a small machine on the same random functions,
//! each under its own ABI, and must agree on the result, the calls, the faults, and memory.

use super::*;
use crate::build::arch::amd64::{
    BP, SETCS, SETEQ, SETGE, SETGT, SETLE, SETLT, SETNE, dump, encode, select,
};
use crate::build::lir::Abi;

const HEAP: i64 = 0x1000;
const HEAP_SIZE: i64 = 1024;
const SYMBOL: i64 = 0x2000;
const STACK_TOP: i64 = 0x1_0000;
const STACK_SIZE: i64 = 0x4000;
const UNTOUCHED: i64 = -0x4444;

// The registers a function gives back as it got them
fn preserved(abi: Abi) -> &'static [Reg] {
    match abi {
        Abi::Stack => &[BP],
        Abi::Register => &[BP, R12, R13, R14, R15],
    }
}

// Argument `i` for a callee entered with its first stack word at `area`
fn place(abi: Abi, i: usize, area: i64) -> Addr {
    match abi {
        Abi::Register if i < ARGS.len() => reg(ARGS[i]),
        Abi::Register => Addr::Sym {
            name: String::new(),
            off: i32::try_from(area + word(i - ARGS.len())).unwrap(),
        },
        Abi::Stack => Addr::Sym {
            name: String::new(),
            off: i32::try_from(area + word(i)).unwrap(),
        },
    }
}

#[derive(Debug, PartialEq)]
enum Stop {
    Return(i64),
    /// The report `AX` points at.
    Fault(i64),
    /// The parameters the callee sees.
    Tail(Vec<i64>),
}

#[derive(Debug, PartialEq)]
struct Outcome {
    stop: Stop,
    calls: Vec<Vec<i64>>,
    heap: Vec<u8>,
}

// From `a - b`, or only the overflow of an arithmetic result
#[derive(Clone, Copy)]
enum Flags {
    Compare { a: i64, b: i64 },
    Overflow(bool),
    Garbage,
}

struct Machine {
    abi: Abi,
    regs: [i64; 16],
    mem: Vec<u8>,
    flags: Flags,
}

fn at(addr: i64) -> usize {
    usize::try_from(addr).unwrap()
}

// The same address for a name in every run: `data`, then two reports per site
fn symbol(name: &str) -> i64 {
    let mut parts = name.split('.').skip(1).map(|n| n.parse::<i64>().unwrap());
    let report = parts.next().map_or(0, |site| 2 * site + 1) + parts.next().unwrap_or(0);
    SYMBOL + 16 * report
}

impl Machine {
    fn check(&self, addr: i64, len: i64) {
        let heap = addr >= HEAP && addr + len <= HEAP + HEAP_SIZE;
        let symbol = addr >= SYMBOL && addr + len <= STACK_TOP - STACK_SIZE;
        let stack = addr >= self.regs[SP as usize] && addr + len <= STACK_TOP;
        assert!(heap || symbol || stack, "bad access at {addr:#x}");
    }

    fn load(&self, addr: i64) -> i64 {
        self.check(addr, 8);
        i64::from_le_bytes(self.mem[at(addr)..at(addr) + 8].try_into().unwrap())
    }

    fn store(&mut self, addr: i64, value: i64) {
        self.check(addr, 8);
        self.mem[at(addr)..at(addr) + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn effective(&self, addr: &Addr) -> i64 {
        match addr {
            Addr::Mem { base, off } => self.regs[*base as usize].wrapping_add((*off).into()),
            Addr::MemIndex {
                base,
                index,
                scale,
                off,
            } => self.regs[*index as usize]
                .wrapping_mul((*scale).into())
                .wrapping_add(self.regs[*base as usize])
                .wrapping_add((*off).into()),
            Addr::Sym { name, off } if name.is_empty() => (*off).into(),
            Addr::Sym { name, off } => symbol(name) + i64::from(*off),
            _ => panic!("{addr:?}"),
        }
    }

    fn read(&self, addr: &Addr) -> i64 {
        match addr {
            Addr::Reg(r) => self.regs[*r as usize],
            Addr::Imm(n) => *n,
            _ => {
                let addr = self.effective(addr);
                self.load(addr)
            }
        }
    }

    fn write(&mut self, addr: &Addr, value: i64) {
        if let Addr::Reg(r) = addr {
            self.regs[*r as usize] = value;
        } else {
            let addr = self.effective(addr);
            self.store(addr, value);
        }
    }

    fn holds(&self, as_: As) -> bool {
        match (as_, self.flags) {
            (JOS, Flags::Overflow(overflow)) => overflow,
            (JEQ | SETEQ, Flags::Compare { a, b }) => a == b,
            (JNE | SETNE, Flags::Compare { a, b }) => a != b,
            (JLT | SETLT, Flags::Compare { a, b }) => a < b,
            (JLE | SETLE, Flags::Compare { a, b }) => a <= b,
            (JGT | SETGT, Flags::Compare { a, b }) => a > b,
            (JGE | SETGE, Flags::Compare { a, b }) => a >= b,
            (JCS | SETCS, Flags::Compare { a, b }) => a.cast_unsigned() < b.cast_unsigned(),
            (JAE, Flags::Compare { a, b }) => a.cast_unsigned() >= b.cast_unsigned(),
            _ => panic!("a branch reads flags nothing set"),
        }
    }

    // A callee of `args` arguments: clobbers every register it may and its own incoming area
    fn call(&mut self, args: usize, calls: &mut Vec<Vec<i64>>) {
        let sp = self.regs[SP as usize];
        assert_eq!(sp % 16, 0, "misaligned at a call");
        let abi = self.abi;
        let places = || (0..args).map(|i| place(abi, i, sp));
        let passed: Vec<i64> = places().map(|at| self.read(&at)).collect();
        let result = passed.iter().fold(17, |hash: i64, arg| {
            hash.wrapping_mul(31).wrapping_add(*arg)
        });
        for at in places() {
            self.write(&at, -0x5555);
        }
        calls.push(passed);
        for (r, value) in (0..).zip(&mut self.regs) {
            if r != SP && !preserved(abi).contains(&r) {
                *value = -0x6666;
            }
        }
        match abi {
            Abi::Stack => self.store(sp + word(args), result),
            Abi::Register => self.regs[AX as usize] = result,
        }
        self.flags = Flags::Garbage;
    }

    fn alu(&mut self, prog: &Prog) {
        let from = self.read(&prog.from);
        let to = match prog.reg {
            Some(r) => self.regs[r as usize],
            None => self.read(&prog.to),
        };
        let (value, overflow) = match prog.as_ {
            ADDQ => to.overflowing_add(from),
            SUBQ => to.overflowing_sub(from),
            IMULQ => to.overflowing_mul(from),
            ANDQ => (to & from, false),
            ORQ => (to | from, false),
            SHLQ => (to << (from & 63), false),
            SHRQ => ((to.cast_unsigned() >> (from & 63)).cast_signed(), false),
            SARQ => (to >> (from & 63), false),
            _ => panic!("{prog:?}"),
        };
        self.write(&prog.to, value);
        self.flags = Flags::Overflow(overflow);
    }

    // DX:AX by `by`
    fn divide(&mut self, signed: bool, by: i64) {
        let (ax, dx) = (self.regs[AX as usize], self.regs[DX as usize]);
        let (quotient, remainder) = if signed {
            assert_eq!(dx, ax >> 63, "no CQO");
            (ax / by, ax % by)
        } else {
            assert_eq!(dx, 0);
            let (ax, by) = (ax.cast_unsigned(), by.cast_unsigned());
            ((ax / by).cast_signed(), (ax % by).cast_signed())
        };
        self.regs[AX as usize] = quotient;
        self.regs[DX as usize] = remainder;
        self.flags = Flags::Garbage;
    }
}

// Runs `progs` on `args`, or gives up after `STEPS` instructions
#[allow(clippy::too_many_lines)]
fn run(abi: Abi, progs: &[Prog], args: &[i64]) -> Option<Outcome> {
    const STEPS: usize = 4000;
    let mut m = Machine {
        abi,
        regs: [UNTOUCHED; 16],
        mem: vec![0; at(STACK_TOP)],
        flags: Flags::Garbage,
    };
    for i in 0..HEAP_SIZE {
        m.mem[at(HEAP + i)] = u8::try_from(i * 7 % 251).unwrap();
    }
    // Return address, arguments, result
    let sp = STACK_TOP - 8 * 13;
    m.regs[SP as usize] = sp;
    for (i, arg) in args.iter().enumerate() {
        m.write(&place(abi, i, sp + 8), *arg);
    }
    let mut calls = Vec::new();
    let mut pc = 1;
    let mut stop = None;
    for _ in 0..STEPS {
        let prog = &progs[pc];
        pc += 1;
        match (prog.as_, &prog.from, &prog.to) {
            (LABEL, ..) => {}
            (JMP, _, Addr::Sym { name, .. }) if name == "rt.fault" => {
                stop = Some(Stop::Fault(m.regs[AX as usize]));
            }
            (JMP, _, Addr::Sym { .. }) | (RET, ..) => {
                assert_eq!(m.regs[SP as usize], sp);
                for r in preserved(abi) {
                    assert_eq!(m.regs[*r as usize], UNTOUCHED, "{}", dump(progs));
                }
                let places = (0..args.len()).map(|i| place(abi, i, sp + 8));
                stop = Some(match (prog.as_, abi) {
                    (RET, Abi::Stack) => Stop::Return(m.load(sp + word(1 + args.len()))),
                    (RET, Abi::Register) => Stop::Return(m.regs[AX as usize]),
                    _ => Stop::Tail(places.map(|at| m.read(&at)).collect()),
                });
            }
            (as_, Addr::None, Addr::Label(label)) => {
                if as_ == JMP || m.holds(as_) {
                    let target = Addr::Label(*label);
                    pc = progs
                        .iter()
                        .position(|p| p.as_ == LABEL && p.from == target)
                        .unwrap();
                }
            }
            (CALL, _, Addr::Sym { name, .. }) => {
                m.call(name[1..].parse().unwrap(), &mut calls);
            }
            (MOVQ | MOVL, from, to) => {
                let value = m.read(from);
                m.write(to, value);
            }
            (MOVBQZX, from, to) => {
                let value = if let Addr::Reg(r) = from {
                    m.regs[*r as usize]
                } else {
                    let addr = m.effective(from);
                    m.check(addr, 1);
                    m.mem[at(addr)].into()
                };
                m.write(to, value & 0xff);
            }
            (MOVB, from, to) => {
                let addr = m.effective(to);
                m.check(addr, 1);
                m.mem[at(addr)] = m.read(from).to_le_bytes()[0];
            }
            (LEAQ, from, to) => {
                let addr = m.effective(from);
                m.write(to, addr);
            }
            (XORL, from, to) => {
                assert_eq!(from, to);
                m.write(to, 0);
                m.flags = Flags::Garbage;
            }
            (PUSHQ, from, _) => {
                let value = m.read(from);
                m.regs[SP as usize] -= 8;
                m.store(m.regs[SP as usize], value);
            }
            (POPQ, _, to) => {
                let value = m.load(m.regs[SP as usize]);
                m.regs[SP as usize] += 8;
                m.write(to, value);
            }
            // The stack check never fails here
            (CMPQ, Addr::Reg(R11), Addr::Sym { .. }) => m.flags = Flags::Compare { a: 1, b: 0 },
            (CMPQ, a, b) => {
                m.flags = Flags::Compare {
                    a: m.read(a),
                    b: m.read(b),
                }
            }
            (TESTQ, a, b) => {
                assert_eq!(a, b);
                m.flags = Flags::Compare { a: m.read(a), b: 0 };
            }
            (NEGQ, _, to) => {
                let (value, overflow) = m.read(to).overflowing_neg();
                m.write(to, value);
                m.flags = Flags::Overflow(overflow);
            }
            (CQO, ..) => m.regs[DX as usize] = m.regs[AX as usize] >> 63,
            (IDIVQ | DIVQ, from, _) => {
                let by = m.read(from);
                m.divide(prog.as_ == IDIVQ, by);
            }
            (IMULQ, from, Addr::None) => {
                let product = i128::from(m.regs[AX as usize]) * i128::from(m.read(from));
                m.regs[AX as usize] = -0x3333;
                m.regs[DX as usize] = i64::try_from(product >> 64).unwrap();
                m.flags = Flags::Garbage;
            }
            (as_, Addr::None, Addr::Reg(r)) => {
                // SETcc writes the low byte only
                let bit = i64::from(m.holds(as_));
                m.regs[*r as usize] = m.regs[*r as usize] & !0xff | bit;
            }
            _ => m.alu(prog),
        }
        if let Some(stop) = stop.take() {
            return Some(Outcome {
                stop,
                calls,
                heap: m.mem[at(HEAP)..at(HEAP + HEAP_SIZE)].to_vec(),
            });
        }
    }
    None
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        u32::try_from((self.0 >> 8) % u64::from(n)).unwrap()
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(u32::try_from(from.len()).unwrap()) as usize]
    }
}

const NUMBERS: [i64; 16] = [
    0,
    1,
    -1,
    2,
    3,
    8,
    63,
    100_000,
    -100_000,
    i32::MAX as i64,
    i32::MIN as i64,
    u32::MAX as i64,
    1 << 40,
    -(1 << 40),
    i64::MAX,
    i64::MIN,
];

// A function under construction. `v0` is the heap and never changes; `vars` are defined on
// entry and assigned anywhere; `values` have one definition, in this block or the entry block.
struct Builder {
    random: Random,
    params: u32,
    vregs: u32,
    vars: Vec<VReg>,
    values: Vec<VReg>,
    insts: Vec<Inst>,
    sites: SiteId,
}

impl Builder {
    fn any(&mut self) -> VReg {
        let from = if self.random.below(2) == 0 {
            &self.vars
        } else {
            &self.values
        };
        self.random.pick(from)
    }

    // A place for a result: a new value, or now and then a variable
    fn dest(&mut self) -> VReg {
        if self.random.below(4) == 0 {
            return self.random.pick(&self.vars);
        }
        self.vregs += 1;
        self.vregs - 1
    }

    fn push(&mut self, v: VReg, inst: Inst) -> VReg {
        self.insts.push(inst);
        if !self.vars.contains(&v) {
            self.values.push(v);
        }
        v
    }

    fn number(&mut self, n: i64) -> VReg {
        self.vregs += 1;
        self.push(self.vregs - 1, Inst::Const(self.vregs - 1, n))
    }

    fn bin(&mut self, op: BinOp, a: VReg, b: VReg) -> VReg {
        let v = self.dest();
        self.push(v, Inst::Bin(op, v, a, b))
    }

    fn site(&mut self) -> SiteId {
        self.sites += 1;
        self.sites
    }

    // `x + y`, in either order
    fn sum(&mut self, x: VReg, y: VReg) -> VReg {
        if self.random.below(2) == 0 {
            self.bin(BinOp::Add, x, y)
        } else {
            self.bin(BinOp::Add, y, x)
        }
    }

    // `x + n` for a small `n`, which overwrites neither `x` nor `keep`
    fn plus(&mut self, x: VReg, keep: VReg) -> VReg {
        let n = i64::from(self.random.below(16));
        let n = self.number(n);
        let v = loop {
            let v = self.dest();
            if v != x && v != keep {
                break v;
            }
        };
        self.push(v, Inst::Bin(BinOp::Add, v, x, n))
    }

    // A pointer well inside the heap: `heap + (x & 31) << k`, plus constants
    fn pointer(&mut self) -> VReg {
        let mask = self.number(31);
        let x = self.any();
        let i = self.bin(BinOp::And, x, mask);
        let shift = i64::from(self.random.below(4));
        let shift = self.number(shift);
        let scaled = self.bin(BinOp::Shl, i, shift);
        let base = if self.random.below(2) == 0 {
            self.plus(0, scaled)
        } else {
            0
        };
        let mut at = self.sum(base, scaled);
        if self.random.below(3) == 0 {
            at = self.plus(at, at);
        }
        // The sum must not be recomputed from a variable that has changed since
        let var = self.random.pick(&self.vars);
        if var != at {
            let n = self.random.pick(&NUMBERS);
            self.push(var, Inst::Const(var, n));
        }
        at
    }

    fn memory(&mut self) {
        let at = self.pointer();
        let off = i32::try_from(self.random.below(64)).unwrap();
        let value = self.any();
        let v = self.dest();
        match self.random.below(4) {
            0 => drop(self.push(v, Inst::Load(v, at, off))),
            1 => drop(self.push(v, Inst::Load8(v, at, off))),
            2 => self.insts.push(Inst::Store(at, off, value)),
            _ => self.insts.push(Inst::Store8(at, off, value)),
        }
    }

    fn inst(&mut self) {
        let (a, b) = (self.any(), self.any());
        match self.random.below(16) {
            0 | 1 => {
                let n = self.random.pick(&NUMBERS);
                let v = self.dest();
                self.push(v, Inst::Const(v, n));
            }
            2 => {
                let v = self.dest();
                self.push(v, Inst::Addr(v, "data".to_owned()));
            }
            3 => {
                let v = self.dest();
                self.push(v, Inst::Move(v, a));
            }
            4..=6 => {
                let op = self.random.pick(&[
                    BinOp::Add,
                    BinOp::Sub,
                    BinOp::Mul,
                    BinOp::And,
                    BinOp::Or,
                    BinOp::Shl,
                    BinOp::Shr,
                    BinOp::Sar,
                    BinOp::SMulH,
                ]);
                self.bin(op, a, b);
            }
            7 => {
                let by = self.random.pick(&[2, 3, -7, 1 << 40]);
                let by = self.number(by);
                let op = self
                    .random
                    .pick(&[BinOp::UDiv, BinOp::URem, BinOp::SDiv, BinOp::SRem]);
                self.bin(op, a, by);
            }
            8 | 9 => {
                let op =
                    self.random
                        .pick(&[ChkOp::Add, ChkOp::Sub, ChkOp::Mul, ChkOp::Div, ChkOp::Rem]);
                let (v, site) = (self.dest(), self.site());
                self.push(v, Inst::Chk(op, v, a, b, site));
            }
            10 => {
                let (v, site) = (self.dest(), self.site());
                self.push(v, Inst::Neg(v, a, site));
            }
            11 | 12 => {
                let op = self.comparison();
                let v = self.dest();
                self.push(v, Inst::Cmp(op, v, a, b));
            }
            13 => {
                let args: Vec<VReg> = (0..self.random.below(10)).map(|_| self.any()).collect();
                let v = (self.random.below(3) > 0).then(|| self.dest());
                self.insts
                    .push(Inst::Call(v, format!("g{}", args.len()), args));
                if let Some(v) = v.filter(|v| !self.vars.contains(v)) {
                    self.values.push(v);
                }
            }
            _ => self.memory(),
        }
    }

    fn comparison(&mut self) -> CmpOp {
        self.random.pick(&[
            CmpOp::Eq,
            CmpOp::Ne,
            CmpOp::Lt,
            CmpOp::Le,
            CmpOp::Gt,
            CmpOp::Ge,
            CmpOp::ULt,
        ])
    }

    fn term(&mut self, blocks: u32) -> Term {
        match self.random.below(8) {
            0 => Term::Jump(self.random.below(blocks)),
            1 => Term::Ret(Some(self.any())),
            2 => Term::TailCall("t".to_owned(), self.params),
            3 => Term::Raise(self.site(), 0),
            _ => {
                let c = if self.random.below(4) > 0 {
                    let (op, a, b) = (self.comparison(), self.any(), self.any());
                    let v = self.dest();
                    self.push(v, Inst::Cmp(op, v, a, b))
                } else {
                    self.any()
                };
                Term::Branch(c, self.random.below(blocks), self.random.below(blocks))
            }
        }
    }
}

fn function(seed: u64) -> LirFn {
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let vars = 1 + random.below(9);
    // Some with parameters on the stack
    let params = 1 + random.below(9);
    let mut b = Builder {
        random,
        params,
        vregs: params + vars,
        vars: (1..params + vars).collect(),
        values: Vec::new(),
        insts: Vec::new(),
        sites: 0,
    };
    // Defines every variable that is not a parameter
    for v in params..params + vars {
        let n = b.random.pick(&NUMBERS);
        b.insts.push(Inst::Const(v, n));
    }
    let n = b.random.pick(&NUMBERS);
    b.number(n);
    let count = 1 + b.random.below(7);
    let mut entry = Vec::new();
    let blocks = (0..count)
        .map(|id| {
            for _ in 0..b.random.below(9) {
                b.inst();
            }
            let term = b.term(count);
            if id == 0 {
                entry.clone_from(&b.values);
            }
            b.values.clone_from(&entry);
            Block {
                insts: std::mem::take(&mut b.insts),
                term,
            }
        })
        .collect();
    LirFn {
        name: "f".to_owned(),
        params,
        vregs: b.vregs,
        blocks,
        stack_site: seed.is_multiple_of(2).then_some(0),
        heap: std::collections::BTreeMap::new(),
        param_ranges: vec![],
        lines: crate::build::lir::Lines::default(),
    }
}

#[test]
fn release_selection_agrees_with_debug_selection_on_random_functions() {
    let (mut ran, mut leaves, mut saves) = (0, 0, 0);
    for seed in 1..=20_000 {
        let function = function(seed);
        let (debug, release) = (select(&function), select_release(&function));
        assert!(encode(&release).is_ok(), "{:?}", encode(&release));
        let moves_sp = |prog: &Prog| matches!((prog.as_, &prog.to), (SUBQ, Addr::Reg(SP)));
        saves += u32::from(release.iter().any(|prog| prog.as_ == PUSHQ));
        leaves += u32::from(!release.iter().any(|p| p.as_ == PUSHQ || moves_sp(p)));
        let mut random = Random(seed);
        let args: Vec<i64> = std::iter::once(HEAP)
            .chain((1..function.params).map(|_| random.pick(&NUMBERS)))
            .collect();
        // A function that loops too long says nothing
        let Some(want) = run(Abi::Stack, &debug, &args) else {
            continue;
        };
        ran += 1;
        let got = run(Abi::Register, &release, &args);
        assert!(
            got.as_ref() == Some(&want),
            "seed {seed}, args {args:?}\n{}\n{}\nwant {:?} {:?}\ngot {:?}",
            crate::build::lir::dump(std::slice::from_ref(&function), &[]),
            dump(&release),
            want.stop,
            want.calls,
            got.map(|got| (got.stop, got.calls)),
        );
    }
    assert!(
        ran > 10_000 && leaves > 1000 && saves > 1000,
        "{ran} ran, {leaves} leaves, {saves} save registers"
    );
}

fn one_block(params: u32, vregs: u32, insts: Vec<Inst>, term: Term) -> LirFn {
    LirFn {
        name: "f".to_owned(),
        params,
        vregs,
        blocks: vec![Block { insts, term }],
        stack_site: Some(0),
        heap: std::collections::BTreeMap::new(),
        param_ranges: vec![],
        lines: crate::build::lir::Lines::default(),
    }
}

// v0[v1], a list element: shift, add, load
fn element() -> Vec<Inst> {
    vec![
        Inst::Const(2, 3),
        Inst::Bin(BinOp::Shl, 3, 1, 2),
        Inst::Bin(BinOp::Add, 4, 0, 3),
        Inst::Load(5, 4, 8),
    ]
}

#[test]
fn a_leaf_has_no_frame_and_folds_its_addresses_and_constants() {
    let mut insts = element();
    insts.extend([Inst::Const(6, 5), Inst::Chk(ChkOp::Mul, 7, 6, 5, 1)]);
    let function = one_block(2, 8, insts, Term::Ret(Some(7)));
    assert_eq!(
        dump(&select_release(&function)),
        "TEXT f(SB)
  MOVQ  AX, R9
  MOVQ  8(R9, BX, 8), R9
  IMULQ $5, R9, R9
  JOS   L1
  MOVQ  R9, AX
  RET
LABEL L1
  LEAQ  site.1(SB), AX
  JMP   rt.fault(SB)
"
    );
}

#[test]
fn an_address_is_not_folded_past_a_change_to_what_it_reads() {
    let mut insts = element();
    insts.insert(3, Inst::Const(1, 0));
    let function = one_block(2, 6, insts, Term::Ret(Some(5)));
    let text = dump(&select_release(&function));
    assert!(text.contains("  LEAQ  0("), "{text}");
}

#[test]
fn what_is_live_across_a_call_is_in_a_register_the_callee_saves() {
    // v1 = load v0; v2 = g(v1); v3 = v1 + v2, so v1 outlives the call and v2 does not
    let insts = vec![
        Inst::Load(1, 0, 0),
        Inst::Call(Some(2), "g".to_owned(), vec![1]),
        Inst::Bin(BinOp::Add, 3, 1, 2),
    ];
    let function = one_block(1, 4, insts, Term::Ret(Some(3)));
    assert_eq!(
        dump(&select_release(&function)),
        "TEXT f(SB)
  LEAQ  -24(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ R12
  MOVQ  AX, R9
  MOVQ  0(R9), R12
  MOVQ  R12, AX
  CALL  g(SB)
  MOVQ  AX, R9
  ADDQ  R9, R12
  MOVQ  R12, AX
  POPQ  R12
  RET
LABEL L1
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)
"
    );
}

#[test]
fn a_seventh_argument_goes_on_the_stack() {
    let call = Inst::Call(Some(8), "g".to_owned(), vec![1, 0, 2, 3, 4, 5, 6, 7]);
    let function = one_block(8, 9, vec![call], Term::Ret(Some(8)));
    assert_eq!(
        dump(&select_release(&function)),
        "TEXT f(SB)
  LEAQ  -56(SP), R11
  CMPQ  R11, rt.stack_limit(SB)
  JCS   L1
  PUSHQ R12
  PUSHQ R13
  SUBQ  $24, SP
  MOVQ  AX, R9
  MOVQ  CX, R10
  MOVQ  48(SP), R12
  MOVQ  56(SP), R13
  MOVQ  R12, 0(SP)
  MOVQ  R13, 8(SP)
  MOVQ  BX, AX
  MOVQ  R10, CX
  MOVQ  R9, BX
  CALL  g(SB)
  ADDQ  $24, SP
  POPQ  R13
  POPQ  R12
  RET
LABEL L1
  LEAQ  site.0(SB), AX
  JMP   rt.fault(SB)
"
    );
}

#[test]
fn a_tail_call_passes_as_many_registers_as_its_callee_takes() {
    // g(v1, v0, 1) from a function of two parameters
    let insts = vec![
        Inst::Move(3, 0),
        Inst::Move(0, 1),
        Inst::Move(1, 3),
        Inst::Const(2, 1),
    ];
    let function = one_block(2, 4, insts, Term::TailCall("g".to_owned(), 3));
    assert_eq!(
        dump(&select_release(&function)),
        "TEXT f(SB)
  MOVQ  AX, R9
  MOVQ  R9, R10
  MOVQ  BX, R9
  MOVQ  R10, BX
  MOVQ  R9, AX
  MOVL  $1, CX
  JMP   g(SB)
"
    );
}

#[test]
fn a_tail_call_writes_back_only_the_stack_parameters_that_changed() {
    let insts = vec![Inst::Const(8, 1), Inst::Bin(BinOp::Add, 7, 7, 8)];
    let function = one_block(8, 9, insts, Term::TailCall("g".to_owned(), 8));
    let text = dump(&select_release(&function));
    assert!(text.contains("  MOVQ  24(SP), R12\n"), "{text}");
    assert_eq!(text.matches(", 24(SP)\n").count(), 1, "{text}");
    assert!(!text.contains(" 16(SP)"), "{text}");
}

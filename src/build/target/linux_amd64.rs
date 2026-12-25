//! linux/amd64 process entry, the fault stub, the raw system-call shims, and the C shims for
//! `--dynamic`, written as `Prog` lists (docs/build.md, Per-target layer).

use crate::build::arch::amd64::{
    ADDQ, ANDQ, AX, BX, CMPQ, CX, DI, DX, JCS, JEQ, JNE, LEAQ, MOVQ, R8, R9, R10, SHLQ, SHRQ, SI,
    SP, SUBQ, SYSCALL, TESTQ,
};
use crate::build::link::slot;
use crate::build::lir::{RoData, text_block};
use crate::build::prog::{Addr, CALL, JMP, LABEL, Prog, RET, TEXT};
use crate::build::runtime::OOM;

const SYS_WRITE: i64 = 1;
const SYS_MMAP: i64 = 9;
const SYS_MUNMAP: i64 = 11;
const SYS_GETPID: i64 = 39;
const SYS_GETTID: i64 = 186;
const SYS_SCHED_GETAFFINITY: i64 = 204;
const SYS_CLOCK_GETTIME: i64 = 228;
const SYS_EXIT_GROUP: i64 = 231;

// Linux constants, shared with linux/arm64
pub const PROT_READ_WRITE: i64 = 3;
pub const MAP_PRIVATE_ANONYMOUS: i64 = 0x22;
pub const CLOCK_REALTIME: i64 = 0;
pub const AFFINITY_BYTES: i64 = 128;

/// The Lingua stack rt0 maps, and the reserve below `rt.stack_limit` for nosplit routines.
pub const STACK_SIZE: i64 = 64 << 20;
pub const STACK_RESERVE: i64 = 64 << 10;

fn sp(off: i32) -> Addr {
    Addr::Mem { base: SP, off }
}

fn reg(r: u8) -> Addr {
    Addr::Reg(r)
}

fn mov(from: Addr, to: Addr) -> Prog {
    Prog::new(MOVQ, from, to)
}

fn op(as_: crate::build::prog::As, from: Addr, to: Addr) -> Prog {
    Prog::new(as_, from, to)
}

/// `Process.os` and `Process.arch`.
#[must_use]
pub fn rodata() -> Vec<RoData> {
    vec![
        text_block("rt.os", "linux"),
        text_block("rt.arch", "x86_64"),
    ]
}

/// Process entry: save the initial `SP` (at `argc`) in `rt.argp`, map the 64 MiB Lingua
/// stack, set `rt.stack_limit` to its base plus the reserve, switch to its top, and call
/// `rt.entry`, which runs `main` and exits.
///
/// The kernel enters with `SP` 16-byte aligned at `argc`; the stack top is page-aligned, and
/// each call reserves 16 bytes, so `SP` stays aligned at every call.
#[must_use]
pub fn rt0() -> Vec<Prog> {
    vec![
        Prog::new(TEXT, Addr::sym("_rt0_linux_amd64"), Addr::None),
        mov(reg(SP), reg(AX)),
        op(LEAQ, Addr::sym("rt.argp"), reg(CX)),
        mov(reg(AX), Addr::Mem { base: CX, off: 0 }),
        op(SUBQ, Addr::Imm(16), reg(SP)),
        mov(Addr::Imm(STACK_SIZE), reg(AX)),
        mov(reg(AX), sp(0)),
        op(CALL, Addr::None, Addr::sym("rt.sys_mmap")),
        mov(sp(8), reg(AX)),
        op(TESTQ, reg(AX), reg(AX)),
        Prog::new(JEQ, Addr::None, Addr::Label(0)),
        mov(Addr::Imm(STACK_RESERVE), reg(CX)),
        op(ADDQ, reg(AX), reg(CX)),
        op(LEAQ, Addr::sym("rt.stack_limit"), reg(DX)),
        mov(reg(CX), Addr::Mem { base: DX, off: 0 }),
        mov(Addr::Imm(STACK_SIZE), reg(CX)),
        op(ADDQ, reg(CX), reg(AX)),
        mov(reg(AX), reg(SP)),
        op(SUBQ, Addr::Imm(16), reg(SP)),
        op(CALL, Addr::None, Addr::sym("rt.entry")),
        // rt.entry exits; this is never reached
        mov(Addr::Imm(0), reg(DI)),
        mov(Addr::Imm(SYS_EXIT_GROUP), reg(AX)),
        op(SYSCALL, Addr::None, Addr::None),
        Prog::new(LABEL, Addr::Label(0), Addr::None),
        op(LEAQ, Addr::sym(OOM), reg(AX)),
        op(JMP, Addr::None, Addr::sym("rt.fault")),
    ]
}

/// `rt.fault`, entered by `JMP` with a report's address in `AX` from any frame (including a
/// prologue whose stack check failed). It aligns `SP` and calls `rt.die(report)`, which
/// writes the report and exits 1; it runs inside the stack reserve.
#[must_use]
pub fn fault() -> Vec<Prog> {
    vec![
        Prog::new(TEXT, Addr::sym("rt.fault"), Addr::None),
        op(ANDQ, Addr::Imm(-16), reg(SP)),
        op(SUBQ, Addr::Imm(16), reg(SP)),
        mov(reg(AX), sp(0)),
        op(CALL, Addr::None, Addr::sym("rt.die")),
    ]
}

// A shim: Lingua arguments at 8+8i(SP) (no frame) into the syscall registers, `syscall`, and
// the result (if any) into the slot after the arguments. `syscall` clobbers CX and R11, which
// are scratch.
fn shim(name: &str, number: i64, args: &[Addr], result: Option<i32>) -> Vec<Prog> {
    let registers = [DI, SI, DX, R10, R8, R9];
    let mut out = vec![Prog::new(TEXT, Addr::sym(name), Addr::None)];
    out.extend(
        args.iter()
            .zip(registers)
            .map(|(arg, r)| mov(arg.clone(), reg(r))),
    );
    out.extend([
        mov(Addr::Imm(number), reg(AX)),
        op(SYSCALL, Addr::None, Addr::None),
    ]);
    if let Some(slot) = result {
        out.push(mov(reg(AX), sp(slot)));
    }
    out.push(op(RET, Addr::None, Addr::None));
    out
}

/// The raw shims, one function each.
#[must_use]
pub fn shims() -> Vec<Vec<Prog>> {
    let imm = Addr::Imm;
    // rt.sys_mmap(size) -> ptr, or 0 for -4095..-1
    let mut mmap = shim(
        "rt.sys_mmap",
        SYS_MMAP,
        &[
            imm(0),
            sp(8),
            imm(PROT_READ_WRITE),
            imm(MAP_PRIVATE_ANONYMOUS),
            imm(-1),
            imm(0),
        ],
        None,
    );
    mmap.pop();
    mmap.extend([
        mov(imm(-4096), reg(CX)),
        op(CMPQ, reg(CX), reg(AX)),
        Prog::new(JCS, Addr::None, Addr::Label(0)),
        mov(reg(AX), sp(16)),
        op(RET, Addr::None, Addr::None),
        Prog::new(LABEL, Addr::Label(0), Addr::None),
        mov(imm(0), reg(AX)),
        mov(reg(AX), sp(16)),
        op(RET, Addr::None, Addr::None),
    ]);
    vec![
        shim(
            "rt.sys_write",
            SYS_WRITE,
            &[sp(8), sp(16), sp(24)],
            Some(32),
        ),
        shim("rt.sys_exit", SYS_EXIT_GROUP, &[sp(8)], None),
        mmap,
        shim(
            "rt.sys_clock",
            SYS_CLOCK_GETTIME,
            &[imm(CLOCK_REALTIME), sp(8)],
            None,
        ),
        shim("rt.sys_munmap", SYS_MUNMAP, &[sp(8), sp(16)], None),
        shim("rt.sys_getpid", SYS_GETPID, &[], Some(8)),
        shim("rt.sys_gettid", SYS_GETTID, &[], Some(8)),
        shim(
            "rt.sys_getaffinity",
            SYS_SCHED_GETAFFINITY,
            &[imm(0), imm(AFFINITY_BYTES), sp(8)],
            Some(16),
        ),
    ]
}

/// The `libc.so.6` functions the C shims call, one import slot ([`slot`]) each. linux/arm64
/// imports the same ones.
pub const IMPORTS: [&str; 8] = [
    "write",
    "_exit",
    "mmap",
    "munmap",
    "clock_gettime",
    "getpid",
    "gettid",
    "sched_getaffinity",
];

// A C shim: Lingua arguments at 8+8i(SP) into the C argument registers, `SP` saved in BX
// (callee-saved in C, scratch in Lingua) and aligned to 16 for the C ABI, a call through
// `symbol`'s import slot, and `SP` restored. `tail` adapts the result in AX and returns.
fn c_shim(name: &str, symbol: &str, args: &[Addr], tail: Vec<Prog>) -> Vec<Prog> {
    let registers = [DI, SI, DX, CX, R8, R9];
    let mut out = vec![Prog::new(TEXT, Addr::sym(name), Addr::None)];
    out.extend(
        args.iter()
            .zip(registers)
            .map(|(arg, r)| mov(arg.clone(), reg(r))),
    );
    out.extend([
        mov(reg(SP), reg(BX)),
        op(ANDQ, Addr::Imm(-16), reg(SP)),
        mov(Addr::sym(&slot(symbol)), reg(AX)),
        op(CALL, Addr::None, reg(AX)),
        mov(reg(BX), reg(SP)),
    ]);
    out.extend(tail);
    out
}

fn ret() -> Prog {
    op(RET, Addr::None, Addr::None)
}

// Stores AX in the result slot and returns
fn result(slot: i32) -> Vec<Prog> {
    vec![mov(reg(AX), sp(slot)), ret()]
}

// A C `int` in EAX, zero-extended into AX: the upper half is undefined after the call
fn zero_extend_int() -> Vec<Prog> {
    vec![
        mov(Addr::Imm(32), reg(CX)),
        op(SHLQ, reg(CX), reg(AX)),
        op(SHRQ, reg(CX), reg(AX)),
    ]
}

/// The C shims for `--dynamic`: the raw shims' contract, through `libc.so.6`. libc's `-1`
/// becomes the raw shims' failure value. `write`'s `-1` reads as an error other than `EINTR`,
/// which the kernel does not return to a program with no signal handlers.
#[must_use]
pub fn c_shims() -> Vec<Vec<Prog>> {
    let imm = Addr::Imm;
    // MAP_FAILED (-1) is 0
    let mmap = vec![
        op(CMPQ, reg(AX), imm(-1)),
        Prog::new(JNE, Addr::None, Addr::Label(0)),
        mov(imm(0), reg(AX)),
        Prog::new(LABEL, Addr::Label(0), Addr::None),
        mov(reg(AX), sp(16)),
        ret(),
    ];
    // sched_getaffinity returns 0 and zero-fills the rest of the mask, so success is every byte
    let mut affinity = zero_extend_int();
    affinity.extend([
        op(TESTQ, reg(AX), reg(AX)),
        Prog::new(JNE, Addr::None, Addr::Label(0)),
        mov(imm(AFFINITY_BYTES), reg(AX)),
        mov(reg(AX), sp(16)),
        ret(),
        Prog::new(LABEL, Addr::Label(0), Addr::None),
        mov(imm(-1), reg(AX)),
        mov(reg(AX), sp(16)),
        ret(),
    ]);
    let pid = || [zero_extend_int(), result(8)].concat();
    vec![
        c_shim(
            "rt.sys_write",
            "write",
            &[sp(8), sp(16), sp(24)],
            result(32),
        ),
        c_shim("rt.sys_exit", "_exit", &[sp(8)], vec![ret()]),
        c_shim(
            "rt.sys_mmap",
            "mmap",
            &[
                imm(0),
                sp(8),
                imm(PROT_READ_WRITE),
                imm(MAP_PRIVATE_ANONYMOUS),
                imm(-1),
                imm(0),
            ],
            mmap,
        ),
        c_shim(
            "rt.sys_clock",
            "clock_gettime",
            &[imm(CLOCK_REALTIME), sp(8)],
            vec![ret()],
        ),
        c_shim("rt.sys_munmap", "munmap", &[sp(8), sp(16)], vec![ret()]),
        c_shim("rt.sys_getpid", "getpid", &[], pid()),
        c_shim("rt.sys_gettid", "gettid", &[], pid()),
        c_shim(
            "rt.sys_getaffinity",
            "sched_getaffinity",
            &[imm(0), imm(AFFINITY_BYTES), sp(8)],
            affinity,
        ),
    ]
}

//! linux/arm64 process entry, the fault stub, the raw system-call shims, and the C shims for
//! `--dynamic`, written as `Prog` lists (docs/build.md, Per-target layer). None of them
//! names `X18`.

use super::linux_amd64::{
    AFFINITY_BYTES, CLOCK_REALTIME, MAP_PRIVATE_ANONYMOUS, PROT_READ_WRITE, STACK_RESERVE,
    STACK_SIZE,
};
use crate::build::arch::arm64::{
    ADD, BHS, BNE, CBNZ, CBZ, CMN, MOVD, MOVWU, RSP, SUB, SVC, X0, X1, X2, X3, X4, X5, X8, X9, X10,
    X11, X16, X19, X30, address, load_word,
};
use crate::build::link::slot;
use crate::build::lir::{RoData, text_block};
use crate::build::prog::{Addr, As, CALL, JMP, LABEL, Prog, RET, Reg, TEXT};
use crate::build::runtime::OOM;

const SYS_WRITE: i64 = 64;
const SYS_MMAP: i64 = 222;
const SYS_GETPID: i64 = 172;
const SYS_GETTID: i64 = 178;
const SYS_SCHED_GETAFFINITY: i64 = 123;
const SYS_CLOCK_GETTIME: i64 = 113;
const SYS_EXIT_GROUP: i64 = 94;

// `BL` pushes nothing, so a callee with no frame finds argument `i` at `8i(RSP)`
fn sp(off: i32) -> Addr {
    Addr::Mem { base: RSP, off }
}

fn reg(r: Reg) -> Addr {
    Addr::Reg(r)
}

fn mov(from: Addr, to: Addr) -> Prog {
    Prog::new(MOVD, from, to)
}

fn op(as_: As, from: Addr, to: Addr) -> Prog {
    Prog::new(as_, from, to)
}

fn op3(as_: As, from: Addr, n: Reg, to: Reg) -> Prog {
    Prog {
        as_,
        from,
        reg: Some(n),
        to: Addr::Reg(to),
    }
}

fn ret() -> Prog {
    op(RET, Addr::None, Addr::None)
}

fn label(id: u32) -> Prog {
    Prog::new(LABEL, Addr::Label(id), Addr::None)
}

/// `Process.os` and `Process.arch`.
#[must_use]
pub fn rodata() -> Vec<RoData> {
    vec![
        text_block("rt.os", "linux"),
        text_block("rt.arch", "aarch64"),
    ]
}

/// Process entry: save the initial `RSP` (at `argc`) in `rt.argp`, map the 64 MiB Lingua
/// stack, set `rt.stack_limit` to its base plus the reserve, switch to its top, and call
/// `rt.entry`, which runs `main` and exits.
///
/// The kernel enters with `RSP` 16-byte aligned at `argc`, and a dynamic entry's `X0` (the
/// `ld.so` finalizer) is ignored. Every frame is a multiple of 16, so `RSP` stays aligned.
#[must_use]
pub fn rt0() -> Vec<Prog> {
    let mut out = vec![
        Prog::new(TEXT, Addr::sym("_rt0_linux_arm64"), Addr::None),
        mov(reg(RSP), reg(X9)),
    ];
    out.extend(address("rt.argp", X10));
    out.extend([
        mov(reg(X9), Addr::Mem { base: X10, off: 0 }),
        op3(SUB, Addr::Imm(16), RSP, RSP),
        mov(Addr::Imm(STACK_SIZE), reg(X9)),
        mov(reg(X9), sp(0)),
        op(CALL, Addr::None, Addr::sym("rt.sys_mmap")),
        mov(sp(8), reg(X9)),
        op(CBZ, reg(X9), Addr::Label(0)),
        mov(Addr::Imm(STACK_RESERVE), reg(X10)),
        op3(ADD, reg(X9), X10, X10),
    ]);
    out.extend(address("rt.stack_limit", X11));
    out.extend([
        mov(reg(X10), Addr::Mem { base: X11, off: 0 }),
        mov(Addr::Imm(STACK_SIZE), reg(X10)),
        op3(ADD, reg(X10), X9, X9),
        mov(reg(X9), reg(RSP)),
        op3(SUB, Addr::Imm(16), RSP, RSP),
        op(CALL, Addr::None, Addr::sym("rt.entry")),
        // rt.entry exits; this is never reached
        mov(Addr::Imm(0), reg(X0)),
        mov(Addr::Imm(SYS_EXIT_GROUP), reg(X8)),
        op(SVC, Addr::Imm(0), Addr::None),
        label(0),
    ]);
    out.extend(address(OOM, X9));
    out.push(op(JMP, Addr::None, Addr::sym("rt.fault")));
    out
}

/// `rt.fault`, entered by `B` with a report's address in `X9` from any frame (including a
/// prologue whose stack check failed). `RSP` is always 16-byte aligned on arm64, so it
/// reserves the argument area and calls `rt.die(report)`, which writes the report and exits
/// 1; it runs inside the stack reserve.
#[must_use]
pub fn fault() -> Vec<Prog> {
    vec![
        Prog::new(TEXT, Addr::sym("rt.fault"), Addr::None),
        op3(SUB, Addr::Imm(16), RSP, RSP),
        mov(reg(X9), sp(0)),
        op(CALL, Addr::None, Addr::sym("rt.die")),
    ]
}

// A raw shim: Lingua arguments at 8i(RSP) (no frame) into X0-X5, the number in X8, `svc #0`,
// and `tail`, which adapts the result in X0 and returns
fn shim(name: &str, number: i64, args: &[Addr], tail: Vec<Prog>) -> Vec<Prog> {
    let mut out = vec![Prog::new(TEXT, Addr::sym(name), Addr::None)];
    out.extend(
        args.iter()
            .zip([X0, X1, X2, X3, X4, X5])
            .map(|(arg, r)| mov(arg.clone(), reg(r))),
    );
    out.extend([
        mov(Addr::Imm(number), reg(X8)),
        op(SVC, Addr::Imm(0), Addr::None),
    ]);
    out.extend(tail);
    out
}

// Stores X0 in the result slot and returns
fn result(slot: i32) -> Vec<Prog> {
    vec![mov(reg(X0), sp(slot)), ret()]
}

fn mmap_args() -> [Addr; 6] {
    let imm = Addr::Imm;
    [
        imm(0),
        sp(0),
        imm(PROT_READ_WRITE),
        imm(MAP_PRIVATE_ANONYMOUS),
        imm(-1),
        imm(0),
    ]
}

/// The raw shims, one function each.
#[must_use]
pub fn shims() -> Vec<Vec<Prog>> {
    let imm = Addr::Imm;
    // rt.sys_mmap(size) -> ptr, or 0 for -4095..-1: X0 + 4095 carries exactly for those
    let mmap = vec![
        op(CMN, imm(4095), reg(X0)),
        Prog::new(BHS, Addr::None, Addr::Label(0)),
        mov(reg(X0), sp(8)),
        ret(),
        label(0),
        mov(imm(0), reg(X0)),
        mov(reg(X0), sp(8)),
        ret(),
    ];
    vec![
        shim(
            "rt.sys_write",
            SYS_WRITE,
            &[sp(0), sp(8), sp(16)],
            result(24),
        ),
        shim("rt.sys_exit", SYS_EXIT_GROUP, &[sp(0)], vec![ret()]),
        shim("rt.sys_mmap", SYS_MMAP, &mmap_args(), mmap),
        shim(
            "rt.sys_clock",
            SYS_CLOCK_GETTIME,
            &[imm(CLOCK_REALTIME), sp(0)],
            vec![ret()],
        ),
        shim("rt.sys_getpid", SYS_GETPID, &[], result(0)),
        shim("rt.sys_gettid", SYS_GETTID, &[], result(0)),
        shim(
            "rt.sys_getaffinity",
            SYS_SCHED_GETAFFINITY,
            &[imm(0), imm(AFFINITY_BYTES), sp(0)],
            result(8),
        ),
    ]
}

// A C shim: Lingua arguments at 8i(RSP) into X0-X5, the link register saved in X19
// (callee-saved in C, scratch in Lingua), a call through `symbol`'s import slot in X16, and
// the link register restored. `tail` adapts the result in X0 and returns. `RSP` is already
// 16-byte aligned, and C writes only below it.
fn c_shim(name: &str, symbol: &str, args: &[Addr], tail: Vec<Prog>) -> Vec<Prog> {
    let got = slot(symbol);
    let mut out = vec![Prog::new(TEXT, Addr::sym(name), Addr::None)];
    out.extend(
        args.iter()
            .zip([X0, X1, X2, X3, X4, X5])
            .map(|(arg, r)| mov(arg.clone(), reg(r))),
    );
    out.push(mov(reg(X30), reg(X19)));
    out.extend(load_word(&got, X16));
    out.extend([op(CALL, Addr::None, reg(X16)), mov(reg(X19), reg(X30))]);
    out.extend(tail);
    out
}

/// The C shims for `--dynamic`: the raw shims' contract, through `libc.so.6`. libc's `-1`
/// becomes the raw shims' failure value, and a C `int` result is zero-extended, because the
/// upper half of `X0` is undefined.
#[must_use]
pub fn c_shims() -> Vec<Vec<Prog>> {
    let imm = Addr::Imm;
    // MAP_FAILED (-1) is 0
    let mmap = vec![
        op(CMN, imm(1), reg(X0)),
        Prog::new(BNE, Addr::None, Addr::Label(0)),
        mov(imm(0), reg(X0)),
        label(0),
        mov(reg(X0), sp(8)),
        ret(),
    ];
    // sched_getaffinity returns 0 and zero-fills the rest of the mask, so success is every byte
    let affinity = vec![
        op(MOVWU, reg(X0), reg(X0)),
        op(CBNZ, reg(X0), Addr::Label(0)),
        mov(imm(AFFINITY_BYTES), reg(X0)),
        mov(reg(X0), sp(8)),
        ret(),
        label(0),
        mov(imm(-1), reg(X0)),
        mov(reg(X0), sp(8)),
        ret(),
    ];
    let pid = || [vec![op(MOVWU, reg(X0), reg(X0))], result(0)].concat();
    vec![
        c_shim("rt.sys_write", "write", &[sp(0), sp(8), sp(16)], result(24)),
        c_shim("rt.sys_exit", "_exit", &[sp(0)], vec![ret()]),
        c_shim("rt.sys_mmap", "mmap", &mmap_args(), mmap),
        c_shim(
            "rt.sys_clock",
            "clock_gettime",
            &[imm(CLOCK_REALTIME), sp(0)],
            vec![ret()],
        ),
        c_shim("rt.sys_getpid", "getpid", &[], pid()),
        c_shim("rt.sys_gettid", "gettid", &[], pid()),
        c_shim(
            "rt.sys_getaffinity",
            "sched_getaffinity",
            &[imm(0), imm(AFFINITY_BYTES), sp(0)],
            affinity,
        ),
    ]
}

//! linux/arm64 process entry, the fault stub, the raw system-call shims, and the C shims for
//! `--dynamic` (over `c_arm64`), written as `Prog` lists (docs/build.md, Per-target layer).
//! None of them names `X18`.

use super::c_arm64::{
    c_shim, common_shims, int_result, label, mmap_args, mov, op, op3, open_result, reg, result,
    ret, sp,
};
use super::linux_amd64::{
    ADAPTER_STACK, AFFINITY_BYTES, AT_FDCWD, CLOCK_REALTIME, ERRNO, IGNORE_ACTION,
    MAP_PRIVATE_ANONYMOUS, SIGPIPE, SIGSET_BYTES, STACK_RESERVE, STACK_SIZE, ignore_action,
};
use crate::build::arch::arm64::{
    ADD, BHS, BLO, CBNZ, CBZ, CMN, CMP, MOVWU, RSP, SUB, SVC, X0, X1, X2, X3, X4, X5, X8, X9, X10,
    X11, X16, X19, X30, address, load_word,
};
use crate::build::lir::{RoData, text_block};
use crate::build::prog::{Addr, CALL, JMP, Prog, TEXT};
use crate::build::runtime::OOM;

const SYS_READ: i64 = 63;
const SYS_WRITE: i64 = 64;
const SYS_OPENAT: i64 = 56;
const SYS_CLOSE: i64 = 57;
const SYS_RT_SIGACTION: i64 = 134;
const SYS_MMAP: i64 = 222;
const SYS_MUNMAP: i64 = 215;
const SYS_GETPID: i64 = 172;
const SYS_GETTID: i64 = 178;
const SYS_SCHED_GETAFFINITY: i64 = 123;
const SYS_CLOCK_GETTIME: i64 = 113;
const SYS_EXIT_GROUP: i64 = 94;

/// `Process.os` and `Process.arch`, and with `sigaction` what the raw `rt.sys_ignore_sigpipe` needs.
#[must_use]
pub fn rodata(sigaction: bool) -> Vec<RoData> {
    let mut rodata = vec![
        text_block("rt.os", "linux"),
        text_block("rt.arch", "aarch64"),
    ];
    rodata.extend(sigaction.then(ignore_action));
    rodata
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

/// The raw shims, one function each, with those of `runtime::host` if `host`.
#[must_use]
pub fn shims(host: bool) -> Vec<Vec<Prog>> {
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
    let mut shims = vec![
        shim(
            "rt.sys_write",
            SYS_WRITE,
            &[sp(0), sp(8), sp(16)],
            result(24),
        ),
        shim("rt.sys_exit", SYS_EXIT_GROUP, &[sp(0)], vec![ret()]),
        shim(
            "rt.sys_mmap",
            SYS_MMAP,
            &mmap_args(MAP_PRIVATE_ANONYMOUS),
            mmap,
        ),
        shim(
            "rt.sys_clock",
            SYS_CLOCK_GETTIME,
            &[imm(CLOCK_REALTIME), sp(0)],
            vec![ret()],
        ),
        shim("rt.sys_munmap", SYS_MUNMAP, &[sp(0), sp(8)], vec![ret()]),
        shim("rt.sys_getpid", SYS_GETPID, &[], result(0)),
        shim("rt.sys_gettid", SYS_GETTID, &[], result(0)),
        shim(
            "rt.sys_getaffinity",
            SYS_SCHED_GETAFFINITY,
            &[imm(0), imm(AFFINITY_BYTES), sp(0)],
            result(8),
        ),
    ];
    if host {
        // rt_sigaction(SIGPIPE, action, 0, size)
        let mut sigpipe = vec![Prog::new(
            TEXT,
            Addr::sym("rt.sys_ignore_sigpipe"),
            Addr::None,
        )];
        sigpipe.extend(address(IGNORE_ACTION, X1));
        sigpipe.extend([
            mov(imm(SIGPIPE), reg(X0)),
            mov(imm(0), reg(X2)),
            mov(imm(SIGSET_BYTES), reg(X3)),
            mov(imm(SYS_RT_SIGACTION), reg(X8)),
            op(SVC, imm(0), Addr::None),
            ret(),
        ]);
        shims.extend([
            shim("rt.sys_read", SYS_READ, &[sp(0), sp(8), sp(16)], result(24)),
            shim(
                "rt.sys_open",
                SYS_OPENAT,
                &[imm(AT_FDCWD), sp(0), sp(8), sp(16)],
                result(24),
            ),
            shim("rt.sys_close", SYS_CLOSE, &[sp(0)], vec![ret()]),
            sigpipe,
        ]);
    }
    shims
}

/// The C shims for `--dynamic`: the raw shims' contract, through `libc.so.6`, with
/// those of `runtime::host` if `host`.
#[must_use]
pub fn c_shims(host: bool) -> Vec<Vec<Prog>> {
    let imm = Addr::Imm;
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
    let mut shims = common_shims("", MAP_PRIVATE_ANONYMOUS, host.then_some(ERRNO));
    shims.extend(host.then(|| {
        c_shim(
            "rt.sys_open",
            "open",
            &[sp(0), sp(8), sp(16)],
            open_result(ERRNO),
        )
    }));
    shims.extend([
        c_shim("rt.sys_gettid", "gettid", &[], int_result(0)),
        c_shim(
            "rt.sys_getaffinity",
            "sched_getaffinity",
            &[imm(0), imm(AFFINITY_BYTES), sp(0)],
            affinity,
        ),
    ]);
    shims
}

/// The shims of a program with a host adapter, as linux/amd64's.
#[must_use]
pub fn adapter_shims() -> Vec<Vec<Prog>> {
    let mut call = vec![Prog::new(TEXT, Addr::sym("rt.host_call"), Addr::None)];
    call.extend(load_word("rt.stack_limit", X9));
    call.extend([
        op3(SUB, Addr::Imm(ADAPTER_STACK), RSP, X10),
        op(CMP, reg(X9), reg(X10)),
        Prog::new(BLO, Addr::None, Addr::Label(0)),
        mov(sp(0), reg(X16)),
        mov(Addr::Mem { base: X16, off: 0 }, reg(X16)),
        mov(sp(8), reg(X0)),
        mov(sp(16), reg(X1)),
        mov(reg(X30), reg(X19)),
        op(CALL, Addr::None, reg(X16)),
        mov(reg(X19), reg(X30)),
        ret(),
        label(0),
        mov(sp(24), reg(X9)),
        op(JMP, Addr::None, Addr::sym("rt.fault")),
    ]);
    vec![call, c_shim("rt.host_exit", "exit", &[sp(0)], vec![ret()])]
}

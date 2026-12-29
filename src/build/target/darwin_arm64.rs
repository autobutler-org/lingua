//! darwin/arm64 process entry and the shims only darwin needs, written as `Prog` lists
//! (docs/build.md, Per-target layer). Every kernel service goes through `libSystem`. The fault
//! stub is linux/arm64's, which makes no system call. Nothing here names `X18`, which darwin
//! reserves.

use super::c_arm64::{
    c_shim, call_c, common_shims, label, mov, op, op3, open_result, reg, ret, sp,
};
use super::linux_amd64::{AFFINITY_BYTES, STACK_RESERVE, STACK_SIZE};
use crate::build::arch::arm64::{
    ADD, BLT, CBNZ, CBZ, CMP, LSL, MOVBU, MOVD, MOVWU, RSP, SUB, X0, X1, X2, X3, X4, X9, X10, X11,
    address,
};
use crate::build::lir::{RoData, text_block};
use crate::build::prog::{Addr, CALL, JMP, Prog, TEXT};
use crate::build::runtime::OOM;
use crate::build::runtime::host::OpenFlags;

/// `MAP_PRIVATE | MAP_ANON`.
const MAP_PRIVATE_ANON: i64 = 0x1002;
/// `O_CLOEXEC`, and to write also `O_WRONLY`, `O_CREAT`, and `O_TRUNC`.
pub const OPEN_FLAGS: OpenFlags = OpenFlags {
    read: 0x100_0000,
    write: 0x100_0000 | 0x1 | 0x200 | 0x400,
};
const ACTIVE_CPU: &str = "rt.activecpu";

/// The `libSystem` functions the shims call, one import slot each.
pub const IMPORTS: [&str; 8] = [
    "_write",
    "__exit",
    "_mmap",
    "_munmap",
    "_clock_gettime",
    "_getpid",
    "_pthread_threadid_np",
    "_sysctlbyname",
];

/// What the shims of `runtime::host` call besides [`IMPORTS`].
pub const HOST_IMPORTS: [&str; 5] = ["_read", "_open", "_close", "_signal", ERRNO];
/// What the shims of a program with a host adapter call besides those.
pub const ADAPTER_IMPORTS: [&str; 1] = ["_exit"];
const ERRNO: &str = "___error";

/// `Process.os` and `Process.arch`, and the `sysctl` name of the CPU count.
#[must_use]
pub fn rodata() -> Vec<RoData> {
    vec![
        text_block("rt.os", "macos"),
        text_block("rt.arch", "aarch64"),
        RoData {
            name: ACTIVE_CPU.to_owned(),
            bytes: b"hw.activecpu\0".to_vec(),
        },
    ]
}

/// Process entry, which `dyld` calls as `main(argc, argv)`: map the 64 MiB Lingua stack, set
/// `rt.stack_limit` to its base plus the reserve, copy `argc` and then `argv` to its top with
/// their address in `rt.argp` (the block a Linux kernel leaves at the entry `RSP`), switch to
/// it, and call `rt.entry`, which runs `main` and exits.
///
/// `dyld` calls with `RSP` 16-byte aligned, and every adjustment is a multiple of 16.
#[must_use]
pub fn rt0() -> Vec<Prog> {
    let word = |base| Addr::Mem { base, off: 0 };
    let (copy, copied, oom) = (0, 1, 2);
    let mut out = vec![
        Prog::new(TEXT, Addr::sym("_main"), Addr::None),
        op3(SUB, Addr::Imm(32), RSP, RSP),
        mov(reg(X0), sp(16)),
        mov(reg(X1), sp(24)),
        mov(Addr::Imm(STACK_SIZE), reg(X9)),
        mov(reg(X9), sp(0)),
        op(CALL, Addr::None, Addr::sym("rt.sys_mmap")),
        mov(sp(8), reg(X9)),
        op(CBZ, reg(X9), Addr::Label(oom)),
        mov(Addr::Imm(STACK_RESERVE), reg(X10)),
        op3(ADD, reg(X9), X10, X10),
    ];
    out.extend(address("rt.stack_limit", X11));
    out.extend([
        mov(reg(X10), word(X11)),
        mov(sp(16), reg(X0)),
        mov(sp(24), reg(X1)),
        // X9 = the stack top less 16 bytes for each of argc and argv: room to spare, and aligned
        mov(Addr::Imm(STACK_SIZE), reg(X10)),
        op3(ADD, reg(X10), X9, X9),
        op3(ADD, Addr::Imm(1), X0, X10),
        mov(Addr::Imm(4), reg(X11)),
        op3(LSL, reg(X11), X10, X10),
        op3(SUB, reg(X10), X9, X9),
        mov(reg(X9), reg(RSP)),
        mov(reg(X0), word(X9)),
    ]);
    out.extend(address("rt.argp", X11));
    out.extend([
        mov(reg(X9), word(X11)),
        label(copy),
        op(CBZ, reg(X0), Addr::Label(copied)),
        op3(ADD, Addr::Imm(8), X9, X9),
        mov(word(X1), reg(X10)),
        mov(reg(X10), word(X9)),
        op3(ADD, Addr::Imm(8), X1, X1),
        op3(SUB, Addr::Imm(1), X0, X0),
        op(JMP, Addr::None, Addr::Label(copy)),
        label(copied),
        op3(SUB, Addr::Imm(16), RSP, RSP),
        op(CALL, Addr::None, Addr::sym("rt.entry")),
        // rt.entry exits; this is never reached
        mov(Addr::Imm(0), reg(X0)),
        mov(reg(X0), sp(0)),
        op(CALL, Addr::None, Addr::sym("rt.sys_exit")),
        label(oom),
    ]);
    out.extend(address(OOM, X9));
    out.push(op(JMP, Addr::None, Addr::sym("rt.fault")));
    out
}

// rt.sys_getaffinity(buf) -> bytes or negative. darwin has no affinity mask, only a count, and
// `rt.ncpu` counts mask bits, so this writes one byte of 1 for each active CPU, up to the
// buffer's size. The result slot holds sysctlbyname's length argument during the call.
fn affinity() -> Vec<Prog> {
    let (failed, clamped, fill, filled) = (0, 1, 2, 3);
    let mut out = vec![Prog::new(TEXT, Addr::sym("rt.sys_getaffinity"), Addr::None)];
    out.extend(address(ACTIVE_CPU, X0));
    out.extend([
        mov(sp(0), reg(X1)),
        mov(Addr::Imm(4), reg(X2)), // sizeof(int)
        mov(reg(X2), sp(8)),
        op3(ADD, Addr::Imm(8), RSP, X2),
        mov(Addr::Imm(0), reg(X3)),
        mov(Addr::Imm(0), reg(X4)),
    ]);
    out.extend(call_c("_sysctlbyname"));
    out.extend([
        op(MOVWU, reg(X0), reg(X0)),
        op(CBNZ, reg(X0), Addr::Label(failed)),
        mov(sp(0), reg(X9)),
        op(MOVD, Addr::Mem { base: X9, off: 0 }, reg(X10)),
        op(MOVWU, reg(X10), reg(X10)),
        mov(Addr::Imm(AFFINITY_BYTES), reg(X11)),
        op(CMP, reg(X11), reg(X10)),
        Prog::new(BLT, Addr::None, Addr::Label(clamped)),
        mov(reg(X11), reg(X10)),
        label(clamped),
        mov(reg(X10), sp(8)),
        mov(Addr::Imm(1), reg(X11)),
        label(fill),
        op(CBZ, reg(X10), Addr::Label(filled)),
        op(MOVBU, reg(X11), Addr::Mem { base: X9, off: 0 }),
        op3(ADD, Addr::Imm(1), X9, X9),
        op3(SUB, Addr::Imm(1), X10, X10),
        op(JMP, Addr::None, Addr::Label(fill)),
        label(filled),
        ret(),
        label(failed),
        mov(Addr::Imm(-1), reg(X0)),
        mov(reg(X0), sp(8)),
        ret(),
    ]);
    out
}

// rt.sys_open(path, flags, mode) -> fd. `open` is variadic, and darwin passes `mode`, a variadic
// argument, on the stack: here at 0(RSP), over `path`, which is in its register by then.
fn open() -> Vec<Prog> {
    let mut out = vec![
        Prog::new(TEXT, Addr::sym("rt.sys_open"), Addr::None),
        mov(sp(0), reg(X0)),
        mov(sp(8), reg(X1)),
        mov(sp(16), reg(X2)),
        mov(reg(X2), sp(0)),
    ];
    out.extend(call_c("_open"));
    out.extend(open_result(ERRNO));
    out
}

/// The shims, one function each, with those of `runtime::host` if `host`.
#[must_use]
pub fn shims(host: bool) -> Vec<Vec<Prog>> {
    let mut shims = common_shims("_", MAP_PRIVATE_ANON, host.then_some(ERRNO));
    shims.extend(host.then(open));
    shims.extend([
        // pthread_threadid_np(0, buf) writes the calling thread's 64-bit id straight into the
        // result slot
        c_shim(
            "rt.sys_gettid",
            "_pthread_threadid_np",
            &[Addr::Imm(0), reg(RSP)],
            vec![ret()],
        ),
        affinity(),
    ]);
    shims
}

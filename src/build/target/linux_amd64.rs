//! linux/amd64 process entry, the fault stub, the raw system-call shims, and the C shims for
//! `--dynamic`, written as `Prog` lists (docs/build.md, Per-target layer).

use crate::build::arch::amd64::{
    ADDQ, ANDQ, ARGS, AX, BX, CMPQ, CX, DI, DX, JCS, JEQ, JNE, LEAQ, MOVQ, NEGQ, R8, R9, R10, R11,
    SARQ, SHLQ, SHRQ, SI, SP, SUBQ, SYSCALL, TESTQ,
};
use crate::build::link::slot;
use crate::build::lir::{Abi, RoData, text_block};
use crate::build::prog::{Addr, CALL, JMP, LABEL, Prog, RET, TEXT};
use crate::build::runtime::OOM;
use crate::build::runtime::host::OpenFlags;

/// What a host adapter may use of the stack.
pub const ADAPTER_STACK: i64 = 1 << 20;

const SYS_READ: i64 = 0;
const SYS_WRITE: i64 = 1;
const SYS_CLOSE: i64 = 3;
const SYS_MMAP: i64 = 9;
const SYS_MUNMAP: i64 = 11;
const SYS_RT_SIGACTION: i64 = 13;
const SYS_GETPID: i64 = 39;
const SYS_GETTID: i64 = 186;
const SYS_SCHED_GETAFFINITY: i64 = 204;
const SYS_CLOCK_GETTIME: i64 = 228;
const SYS_EXIT_GROUP: i64 = 231;
const SYS_OPENAT: i64 = 257;

// Linux constants, shared with linux/arm64
pub const PROT_READ_WRITE: i64 = 3;
pub const MAP_PRIVATE_ANONYMOUS: i64 = 0x22;
pub const CLOCK_REALTIME: i64 = 0;
pub const AFFINITY_BYTES: i64 = 128;
pub const AT_FDCWD: i64 = -100;
/// `O_CLOEXEC`, and to write also `O_WRONLY`, `O_CREAT`, and `O_TRUNC`.
pub const OPEN_FLAGS: OpenFlags = OpenFlags {
    read: 0x8_0000,
    write: 0x8_0000 | 0x1 | 0x40 | 0x200,
};
pub const SIGSET_BYTES: i64 = 8;
/// The same on darwin.
pub const SIGPIPE: i64 = 13;
/// The same on darwin.
pub const SIG_IGN: i64 = 1;
/// The kernel's `struct sigaction` that ignores a signal.
pub const IGNORE_ACTION: &str = "rt.ignore_action";

/// The Lingua stack rt0 maps, and the reserve below `rt.stack_limit` for nosplit routines.
pub const STACK_SIZE: i64 = 64 << 20;
pub const STACK_RESERVE: i64 = 64 << 10;

fn sp(off: i32) -> Addr {
    Addr::Mem { base: SP, off }
}

// Argument `i` of a shim, which has no frame: at `8 + 8i(SP)`, or in its register
fn arg(abi: Abi, i: u8) -> Addr {
    match abi {
        Abi::Stack => sp(8 + 8 * i32::from(i)),
        Abi::Register => reg(ARGS[usize::from(i)]),
    }
}

// Returns `AX` from a shim of `args` arguments: in the slot after them, or as it is
fn result(abi: Abi, args: i32) -> Vec<Prog> {
    let slot = (abi == Abi::Stack).then(|| mov(reg(AX), sp(8 + 8 * args)));
    slot.into_iter().chain([ret()]).collect()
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

/// `Process.os` and `Process.arch`, and with `sigaction` what the raw `rt.sys_ignore_sigpipe` needs.
#[must_use]
pub fn rodata(sigaction: bool) -> Vec<RoData> {
    let mut rodata = vec![
        text_block("rt.os", "linux"),
        text_block("rt.arch", "x86_64"),
    ];
    rodata.extend(sigaction.then(ignore_action));
    rodata
}

/// [`IGNORE_ACTION`]: the handler, then the flags, the restorer, and the mask, all 0.
#[must_use]
pub fn ignore_action() -> RoData {
    RoData {
        name: IGNORE_ACTION.to_owned(),
        bytes: [SIG_IGN, 0, 0, 0].map(i64::to_le_bytes).concat(),
    }
}

/// Process entry: save the initial `SP` (at `argc`) in `rt.argp`, map the 64 MiB Lingua
/// stack, set `rt.stack_limit` to its base plus the reserve, switch to its top, and call
/// `rt.entry`, which runs `main` and exits.
///
/// The kernel enters with `SP` 16-byte aligned at `argc`; the stack top is page-aligned, and
/// each call reserves 16 bytes, so `SP` stays aligned at every call.
#[must_use]
pub fn rt0(abi: Abi) -> Vec<Prog> {
    let mut out = vec![
        Prog::new(TEXT, Addr::sym("_rt0_linux_amd64"), Addr::None),
        mov(reg(SP), reg(AX)),
        op(LEAQ, Addr::sym("rt.argp"), reg(CX)),
        mov(reg(AX), Addr::Mem { base: CX, off: 0 }),
        op(SUBQ, Addr::Imm(16), reg(SP)),
        mov(Addr::Imm(STACK_SIZE), reg(AX)),
    ];
    let map = op(CALL, Addr::None, Addr::sym("rt.sys_mmap"));
    out.extend(match abi {
        Abi::Stack => vec![mov(reg(AX), sp(0)), map, mov(sp(8), reg(AX))],
        Abi::Register => vec![map],
    });
    out.extend([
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
    ]);
    out
}

/// `rt.fault`, entered by `JMP` with a report's address in `AX` from any frame (including a
/// prologue whose stack check failed). It aligns `SP` and calls `rt.die(report)`, which
/// writes the report and exits 1; it runs inside the stack reserve.
#[must_use]
pub fn fault(abi: Abi) -> Vec<Prog> {
    let mut out = vec![
        Prog::new(TEXT, Addr::sym("rt.fault"), Addr::None),
        op(ANDQ, Addr::Imm(-16), reg(SP)),
    ];
    // `Abi::Register` passes the report in `AX` too
    if abi == Abi::Stack {
        out.extend([op(SUBQ, Addr::Imm(16), reg(SP)), mov(reg(AX), sp(0))]);
    }
    out.push(op(CALL, Addr::None, Addr::sym("rt.die")));
    out
}

// A shim: Lingua arguments into the syscall registers, `syscall`, and `tail`, which returns the
// result. `syscall` clobbers CX and R11, which no Lingua function relies on across a call, and
// leaves the callee-saved registers alone. Moving the arguments in order never overwrites a
// later one: of `ARGS`, only the fourth on are syscall registers, and no shim has as many.
fn shim(name: &str, number: i64, args: &[Addr], tail: Vec<Prog>) -> Vec<Prog> {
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
    out.extend(tail);
    out
}

/// The raw shims, one function each, with those of `runtime::host` if `host`.
#[must_use]
pub fn shims(abi: Abi, host: bool) -> Vec<Vec<Prog>> {
    let imm = Addr::Imm;
    let arg = |i| arg(abi, i);
    // rt.sys_mmap(size) -> ptr, or 0 for -4095..-1
    let mut mapped = vec![
        mov(imm(-4096), reg(CX)),
        op(CMPQ, reg(CX), reg(AX)),
        Prog::new(JCS, Addr::None, Addr::Label(0)),
    ];
    mapped.extend(result(abi, 1));
    mapped.extend([
        Prog::new(LABEL, Addr::Label(0), Addr::None),
        mov(imm(0), reg(AX)),
    ]);
    mapped.extend(result(abi, 1));
    let mmap = shim(
        "rt.sys_mmap",
        SYS_MMAP,
        &[
            imm(0),
            arg(0),
            imm(PROT_READ_WRITE),
            imm(MAP_PRIVATE_ANONYMOUS),
            imm(-1),
            imm(0),
        ],
        mapped,
    );
    let mut shims = vec![
        shim(
            "rt.sys_write",
            SYS_WRITE,
            &[arg(0), arg(1), arg(2)],
            result(abi, 3),
        ),
        shim("rt.sys_exit", SYS_EXIT_GROUP, &[arg(0)], vec![ret()]),
        mmap,
        shim(
            "rt.sys_clock",
            SYS_CLOCK_GETTIME,
            &[imm(CLOCK_REALTIME), arg(0)],
            vec![ret()],
        ),
        shim("rt.sys_munmap", SYS_MUNMAP, &[arg(0), arg(1)], vec![ret()]),
        shim("rt.sys_getpid", SYS_GETPID, &[], result(abi, 0)),
        shim("rt.sys_gettid", SYS_GETTID, &[], result(abi, 0)),
        shim(
            "rt.sys_getaffinity",
            SYS_SCHED_GETAFFINITY,
            &[imm(0), imm(AFFINITY_BYTES), arg(0)],
            result(abi, 1),
        ),
    ];
    if host {
        // rt_sigaction(SIGPIPE, action, 0, size)
        let mut sigpipe = shim(
            "rt.sys_ignore_sigpipe",
            SYS_RT_SIGACTION,
            &[imm(SIGPIPE), imm(0), imm(0), imm(SIGSET_BYTES)],
            vec![ret()],
        );
        // In place of the second argument's 0
        sigpipe[2] = op(LEAQ, Addr::sym(IGNORE_ACTION), reg(SI));
        shims.extend([
            shim(
                "rt.sys_read",
                SYS_READ,
                &[arg(0), arg(1), arg(2)],
                result(abi, 3),
            ),
            shim(
                "rt.sys_open",
                SYS_OPENAT,
                &[imm(AT_FDCWD), arg(0), arg(1), arg(2)],
                result(abi, 3),
            ),
            shim("rt.sys_close", SYS_CLOSE, &[arg(0)], vec![ret()]),
            sigpipe,
        ]);
    }
    shims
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

/// What the C shims of `runtime::host` call besides [`IMPORTS`].
pub const HOST_IMPORTS: [&str; 5] = ["read", "open", "close", "signal", ERRNO];
/// What the shims of a program with a host adapter call besides those.
pub const ADAPTER_IMPORTS: [&str; 1] = ["exit"];
/// Returns the address of `errno`.
pub const ERRNO: &str = "__errno_location";

// A C shim: Lingua arguments into the C argument registers, in an order that suits them as in
// `shim`, `SP` saved in BX (callee-saved in C, not in Lingua) and aligned to 16 for the C ABI, a
// call through `symbol`'s import slot, and `SP` restored. C also keeps every register that Lingua
// functions rely on across a call. `tail` adapts the result in AX and returns.
fn c_shim(name: &str, symbol: &str, args: &[Addr], tail: Vec<Prog>) -> Vec<Prog> {
    let registers = [DI, SI, DX, CX, R8, R9];
    let mut out = vec![Prog::new(TEXT, Addr::sym(name), Addr::None)];
    out.extend(
        args.iter()
            .zip(registers)
            .map(|(arg, r)| mov(arg.clone(), reg(r))),
    );
    out.push(mov(reg(SP), reg(BX)));
    out.extend(call_c(symbol));
    out.extend(tail);
    out
}

// The call itself, once `SP` is in BX and the C arguments are in their registers
fn call_c(symbol: &str) -> [Prog; 4] {
    [
        op(ANDQ, Addr::Imm(-16), reg(SP)),
        mov(Addr::sym(&slot(symbol)), reg(AX)),
        op(CALL, Addr::None, reg(AX)),
        mov(reg(BX), reg(SP)),
    ]
}

// A tail that makes C's `-1` the negative `errno`, and returns. C kept BX, so `SP` is still in it
fn errno_result(abi: Abi, args: i32) -> Vec<Prog> {
    let mut out = vec![
        op(CMPQ, reg(AX), Addr::Imm(-1)),
        Prog::new(JNE, Addr::None, Addr::Label(0)),
    ];
    out.extend(call_c(ERRNO));
    out.push(mov(Addr::Mem { base: AX, off: 0 }, reg(AX)));
    out.extend(zero_extend_int());
    out.extend([
        op(NEGQ, Addr::None, reg(AX)),
        Prog::new(LABEL, Addr::Label(0), Addr::None),
    ]);
    out.extend(result(abi, args));
    out
}

fn ret() -> Prog {
    op(RET, Addr::None, Addr::None)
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
/// becomes the raw shims' failure value. If `host`, there are those of `runtime::host` too, and
/// `write` gives the error number. Without, its `-1` reads as an error other than `EINTR`, which
/// the kernel does not return to a program with no signal handlers.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn c_shims(abi: Abi, host: bool) -> Vec<Vec<Prog>> {
    let imm = Addr::Imm;
    let arg = |i| arg(abi, i);
    // MAP_FAILED (-1) is 0
    let mut mmap = vec![
        op(CMPQ, reg(AX), imm(-1)),
        Prog::new(JNE, Addr::None, Addr::Label(0)),
        mov(imm(0), reg(AX)),
        Prog::new(LABEL, Addr::Label(0), Addr::None),
    ];
    mmap.extend(result(abi, 1));
    // sched_getaffinity returns 0 and zero-fills the rest of the mask, so success is every byte
    let mut affinity = zero_extend_int();
    affinity.extend([
        op(TESTQ, reg(AX), reg(AX)),
        Prog::new(JNE, Addr::None, Addr::Label(0)),
        mov(imm(AFFINITY_BYTES), reg(AX)),
    ]);
    affinity.extend(result(abi, 1));
    affinity.extend([
        Prog::new(LABEL, Addr::Label(0), Addr::None),
        mov(imm(-1), reg(AX)),
    ]);
    affinity.extend(result(abi, 1));
    let pid = || [zero_extend_int(), result(abi, 0)].concat();
    let written = if host {
        errno_result(abi, 3)
    } else {
        result(abi, 3)
    };
    let mut shims = vec![
        c_shim("rt.sys_write", "write", &[arg(0), arg(1), arg(2)], written),
        c_shim("rt.sys_exit", "_exit", &[arg(0)], vec![ret()]),
        c_shim(
            "rt.sys_mmap",
            "mmap",
            &[
                imm(0),
                arg(0),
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
            &[imm(CLOCK_REALTIME), arg(0)],
            vec![ret()],
        ),
        c_shim("rt.sys_munmap", "munmap", &[arg(0), arg(1)], vec![ret()]),
        c_shim("rt.sys_getpid", "getpid", &[], pid()),
        c_shim("rt.sys_gettid", "gettid", &[], pid()),
        c_shim(
            "rt.sys_getaffinity",
            "sched_getaffinity",
            &[imm(0), imm(AFFINITY_BYTES), arg(0)],
            affinity,
        ),
    ];
    if host {
        // The upper half of an `int` result is undefined
        let mut fd = vec![
            mov(imm(32), reg(CX)),
            op(SHLQ, reg(CX), reg(AX)),
            op(SARQ, reg(CX), reg(AX)),
        ];
        fd.extend(errno_result(abi, 3));
        shims.extend([
            c_shim(
                "rt.sys_read",
                "read",
                &[arg(0), arg(1), arg(2)],
                errno_result(abi, 3),
            ),
            c_shim("rt.sys_open", "open", &[arg(0), arg(1), arg(2)], fd),
            c_shim("rt.sys_close", "close", &[arg(0)], vec![ret()]),
            c_shim(
                "rt.sys_ignore_sigpipe",
                "signal",
                &[imm(SIGPIPE), imm(SIG_IGN)],
                vec![ret()],
            ),
        ]);
    }
    shims
}

/// The shims of a program with a host adapter. `rt.host_call(slot, a, b, report)` calls the C
/// function in the import slot at `slot` with two pointers, or faults with `report` when less than
/// [`ADAPTER_STACK`] is left. `rt.host_exit(code)` flushes C stdio, which `rt.sys_exit` does not.
#[must_use]
pub fn adapter_shims(abi: Abi) -> Vec<Vec<Prog>> {
    let below = Addr::Mem {
        base: SP,
        off: i32::try_from(-ADAPTER_STACK).unwrap_or(i32::MIN),
    };
    vec![
        vec![
            Prog::new(TEXT, Addr::sym("rt.host_call"), Addr::None),
            op(LEAQ, below, reg(R11)),
            op(CMPQ, reg(R11), Addr::sym("rt.stack_limit")),
            Prog::new(JCS, Addr::None, Addr::Label(0)),
            mov(arg(abi, 0), reg(AX)),
            mov(Addr::Mem { base: AX, off: 0 }, reg(AX)),
            // In a register, the report is where `a` goes
            mov(arg(abi, 1), reg(DI)),
            mov(arg(abi, 2), reg(SI)),
            mov(reg(SP), reg(BX)),
            op(ANDQ, Addr::Imm(-16), reg(SP)),
            op(CALL, Addr::None, reg(AX)),
            mov(reg(BX), reg(SP)),
            ret(),
            Prog::new(LABEL, Addr::Label(0), Addr::None),
            mov(arg(abi, 3), reg(AX)),
            op(JMP, Addr::None, Addr::sym("rt.fault")),
        ],
        c_shim("rt.host_exit", "exit", &[arg(abi, 0)], vec![ret()]),
    ]
}

//! The arm64 C shims, shared by linux/arm64 `--dynamic` and darwin/arm64, and the `Prog`
//! constructors every arm64 target uses (docs/build.md, Per-target layer). The call sequence
//! is AAPCS64, which both systems follow for these non-variadic functions; the caller supplies
//! the symbol names and constants.

use super::linux_amd64::{ADAPTER_STACK, CLOCK_REALTIME, PROT_READ_WRITE, SIG_IGN, SIGPIPE};
use crate::build::arch::arm64::{
    ASR, BLO, BNE, CMN, CMP, LSL, MOVD, MOVWU, RSP, SUB, X0, X1, X2, X3, X4, X5, X9, X10, X16, X19,
    X30, load_word,
};
use crate::build::link::slot;
use crate::build::prog::{Addr, As, CALL, JMP, LABEL, Prog, RET, Reg, TEXT};

// `BL` pushes nothing, so a callee with no frame finds argument `i` at `8i(RSP)`
pub(super) fn sp(off: i32) -> Addr {
    Addr::Mem { base: RSP, off }
}

pub(super) fn reg(r: Reg) -> Addr {
    Addr::Reg(r)
}

pub(super) fn mov(from: Addr, to: Addr) -> Prog {
    Prog::new(MOVD, from, to)
}

pub(super) fn op(as_: As, from: Addr, to: Addr) -> Prog {
    Prog::new(as_, from, to)
}

pub(super) fn op3(as_: As, from: Addr, n: Reg, to: Reg) -> Prog {
    Prog {
        as_,
        from,
        reg: Some(n),
        to: Addr::Reg(to),
        loc: None,
    }
}

pub(super) fn ret() -> Prog {
    op(RET, Addr::None, Addr::None)
}

pub(super) fn label(id: u32) -> Prog {
    Prog::new(LABEL, Addr::Label(id), Addr::None)
}

// Stores X0 in the result slot and returns
pub(super) fn result(slot: i32) -> Vec<Prog> {
    vec![mov(reg(X0), sp(slot)), ret()]
}

// Stores a C `int` in the result slot, zero-extended because the upper half of X0 is
// undefined, and returns
pub(super) fn int_result(slot: i32) -> Vec<Prog> {
    [vec![op(MOVWU, reg(X0), reg(X0))], result(slot)].concat()
}

// The arguments of `rt.sys_mmap(size)`'s `mmap`; `flags` is the OS's private anonymous mapping
pub(super) fn mmap_args(flags: i64) -> [Addr; 6] {
    let imm = Addr::Imm;
    [
        imm(0),
        sp(0),
        imm(PROT_READ_WRITE),
        imm(flags),
        imm(-1),
        imm(0),
    ]
}

// A C shim: Lingua arguments at 8i(RSP) into X0-X5, the link register saved in X19
// (callee-saved in C, scratch in Lingua), a call through `symbol`'s import slot in X16, and
// the link register restored. `tail` adapts the result in X0 and returns. `RSP` is already
// 16-byte aligned, and C writes only below it. An `Addr::Reg(RSP)` argument passes the address
// of the first word of the argument area.
pub(super) fn c_shim(name: &str, symbol: &str, args: &[Addr], tail: Vec<Prog>) -> Vec<Prog> {
    let mut out = vec![Prog::new(TEXT, Addr::sym(name), Addr::None)];
    out.extend(
        args.iter()
            .zip([X0, X1, X2, X3, X4, X5])
            .map(|(arg, r)| mov(arg.clone(), reg(r))),
    );
    out.extend(call_c(symbol));
    out.extend(tail);
    out
}

// The call itself, once the C arguments are in their registers
pub(super) fn call_c(symbol: &str) -> Vec<Prog> {
    let mut out = vec![mov(reg(X30), reg(X19))];
    out.extend(load_word(&slot(symbol), X16));
    out.extend([op(CALL, Addr::None, reg(X16)), mov(reg(X19), reg(X30))]);
    out
}

// A tail that makes C's `-1` the negative `errno`, whose address `errno` returns, stores the result,
// and returns
fn errno_result(errno: &str, slot: i32) -> Vec<Prog> {
    let mut out = vec![
        op(CMN, Addr::Imm(1), reg(X0)),
        Prog::new(BNE, Addr::None, Addr::Label(0)),
    ];
    out.extend(call_c(errno));
    out.extend([
        mov(Addr::Mem { base: X0, off: 0 }, reg(X0)),
        op(MOVWU, reg(X0), reg(X0)),
        mov(Addr::Imm(0), reg(X1)),
        op3(SUB, reg(X0), X1, X0),
        label(0),
    ]);
    out.extend(result(slot));
    out
}

// The tail of `rt.sys_open`: a C `int`, whose upper half is undefined, or the negative `errno`
pub(super) fn open_result(errno: &str) -> Vec<Prog> {
    let mut out = vec![
        mov(Addr::Imm(32), reg(X1)),
        op3(LSL, reg(X1), X0, X0),
        op3(ASR, reg(X1), X0, X0),
    ];
    out.extend(errno_result(errno, 24));
    out
}

/// The shims that differ between systems only in `prefix`, the C symbol prefix, and
/// `map_flags`: every one but `rt.sys_gettid`, `rt.sys_getaffinity`, and `rt.sys_open`. A C failure
/// of `-1` becomes the raw shims' failure value. `errno` is the function that returns its
/// address, for a program that uses `runtime::host`: its shims are here too then, and `write`
/// gives the error number.
#[must_use]
pub fn common_shims(prefix: &str, map_flags: i64, errno: Option<&str>) -> Vec<Vec<Prog>> {
    let symbol = |name: &str| format!("{prefix}{name}");
    // MAP_FAILED (-1) is 0
    let mmap = vec![
        op(CMN, Addr::Imm(1), reg(X0)),
        Prog::new(BNE, Addr::None, Addr::Label(0)),
        mov(Addr::Imm(0), reg(X0)),
        label(0),
        mov(reg(X0), sp(8)),
        ret(),
    ];
    let mut shims = vec![
        c_shim(
            "rt.sys_write",
            &symbol("write"),
            &[sp(0), sp(8), sp(16)],
            errno.map_or_else(|| result(24), |errno| errno_result(errno, 24)),
        ),
        c_shim("rt.sys_exit", &symbol("_exit"), &[sp(0)], vec![ret()]),
        c_shim("rt.sys_mmap", &symbol("mmap"), &mmap_args(map_flags), mmap),
        c_shim(
            "rt.sys_clock",
            &symbol("clock_gettime"),
            &[Addr::Imm(CLOCK_REALTIME), sp(0)],
            vec![ret()],
        ),
        c_shim(
            "rt.sys_munmap",
            &symbol("munmap"),
            &[sp(0), sp(8)],
            vec![ret()],
        ),
        c_shim("rt.sys_getpid", &symbol("getpid"), &[], int_result(0)),
    ];
    if let Some(errno) = errno {
        shims.extend([
            c_shim(
                "rt.sys_read",
                &symbol("read"),
                &[sp(0), sp(8), sp(16)],
                errno_result(errno, 24),
            ),
            c_shim("rt.sys_close", &symbol("close"), &[sp(0)], vec![ret()]),
            c_shim(
                "rt.sys_ignore_sigpipe",
                &symbol("signal"),
                &[Addr::Imm(SIGPIPE), Addr::Imm(SIG_IGN)],
                vec![ret()],
            ),
        ]);
    }
    shims
}

/// The shims of a program with a host adapter, as linux/amd64's. `prefix` is the C symbol prefix.
#[must_use]
pub fn adapter_shims(prefix: &str) -> Vec<Vec<Prog>> {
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
    vec![
        call,
        c_shim(
            "rt.host_exit",
            &format!("{prefix}exit"),
            &[sp(0)],
            vec![ret()],
        ),
    ]
}

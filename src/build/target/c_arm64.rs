//! The arm64 C shims, shared by linux/arm64 `--dynamic` and darwin/arm64, and the `Prog`
//! constructors every arm64 target uses (docs/build.md, Per-target layer). The call sequence
//! is AAPCS64, which both systems follow for these non-variadic functions; the caller supplies
//! the symbol names and constants.

use super::linux_amd64::{CLOCK_REALTIME, PROT_READ_WRITE};
use crate::build::arch::arm64::{
    BNE, CMN, MOVD, MOVWU, RSP, X0, X1, X2, X3, X4, X5, X16, X19, X30, load_word,
};
use crate::build::link::slot;
use crate::build::prog::{Addr, As, CALL, LABEL, Prog, RET, Reg, TEXT};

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

/// The shims that differ between systems only in `prefix`, the C symbol prefix, and
/// `map_flags`: every one but `rt.sys_gettid` and `rt.sys_getaffinity`. A C failure of `-1`
/// becomes the raw shims' failure value.
#[must_use]
pub fn common_shims(prefix: &str, map_flags: i64) -> Vec<Vec<Prog>> {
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
    vec![
        c_shim(
            "rt.sys_write",
            &symbol("write"),
            &[sp(0), sp(8), sp(16)],
            result(24),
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
    ]
}

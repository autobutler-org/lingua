//! LIR optimization for [`Profile::Release`](super::Profile::Release). Debug never runs it.
//!
//! Each function is given its reference counting, simplified to a fixed point, and loses the
//! checks its ranges prove redundant. Then small functions are inlined, their callers simplified
//! and range-checked again, and constant divisors reduced. `tests.rs` is the differential oracle
//! each pass must keep green.
//! The passes rely on two facts about lowered LIR: no path reads a register before defining
//! it, and a `TailCall` reads its arguments,
//! whose registers keep their numbers.

mod cfg;
mod constprop;
mod dce;
mod div;
mod inline;
mod range;
mod rc;
pub(super) mod regalloc;
mod sroa;

use super::lir::{LirFn, LirProgram};

const ROUNDS: usize = 3;

/// Rewrites `program` in place without changing what it prints or how it exits. Only the
/// depth at which recursion faults `L077` may differ, since frames change size.
pub fn optimize(program: &mut LirProgram) {
    // First: it relies on the form lowering gives the code
    rc::run(program);
    let words = sroa::words(&program.rodata);
    let simplify_all = |functions: &mut Vec<LirFn>| {
        for function in functions {
            simplify(function, &words);
        }
    };
    simplify_all(&mut program.functions);
    simplify(&mut program.entry, &words);
    // Before inlining, while the parameters still have the ranges of their types
    for function in &mut program.functions {
        range::run(function, &program.sites);
    }
    simplify_all(&mut program.functions);
    for _ in 0..ROUNDS {
        // `entry` keeps its call: `main`'s prologue holds the stack check
        if !inline::run(&mut program.functions) {
            break;
        }
        simplify_all(&mut program.functions);
    }
    // Last, since the longer code would keep functions from being inlined
    for function in &mut program.functions {
        range::run(function, &program.sites);
        div::run(function, &program.sites);
        simplify(function, &words);
    }
}

fn simplify(function: &mut LirFn, words: &sroa::Words) {
    // First, so that no unreachable definition counts against a register
    cfg::run(function);
    for _ in 0..ROUNDS {
        let before = function.clone();
        sroa::run(function, words);
        constprop::run(function);
        cfg::run(function);
        dce::run(function);
        if *function == before {
            break;
        }
    }
}

#[cfg(test)]
mod tests;

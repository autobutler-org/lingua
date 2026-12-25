//! LIR optimization for [`Profile::Release`](super::Profile::Release). Debug never runs it.
//!
//! Each function is simplified to a fixed point, loses the checks its ranges prove redundant,
//! and is given its heap watermark. Then small functions are inlined, their callers simplified
//! and range-checked again, and constant divisors reduced. `tests.rs` is the differential oracle
//! each pass must keep green.
//! The passes rely on two facts about lowered LIR: no path reads a register before defining
//! it, and a `TailCall` reads the parameters.

mod arena;
mod cfg;
mod constprop;
mod dce;
mod div;
mod inline;
mod range;
pub(super) mod regalloc;
mod sroa;

use super::lir::{LirFn, LirProgram};

const ROUNDS: usize = 3;

/// Rewrites `program` in place without changing what it prints or how it exits. Only the
/// depth at which recursion faults `L077` may differ, since frames change size.
pub fn optimize(program: &mut LirProgram) {
    let words = sroa::words(&program.rodata);
    let simplify_all = |functions: &mut Vec<LirFn>| {
        for function in functions {
            simplify(function, &words);
        }
    };
    simplify_all(&mut program.functions);
    simplify(&mut program.entry, &words);
    // Before inlining, while the parameters still have the ranges of their types, and before the
    // watermark adds an entry block
    for function in &mut program.functions {
        range::run(function, &program.sites);
    }
    // Before inlining, so that a function inlined into a loop still resets on every iteration
    arena::run(program);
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

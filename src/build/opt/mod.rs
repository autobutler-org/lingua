//! LIR optimization for [`Profile::Release`](super::Profile::Release). Debug never runs it.
//!
//! Each function is given its reference counting and simplified to a fixed point, then small
//! functions are inlined and their callers simplified again. `tests.rs` is the differential oracle each pass must keep green.
//! The passes rely on two facts about lowered LIR: no path reads a register before defining
//! it, and a `TailCall` reads the parameters.

mod cfg;
mod constprop;
mod dce;
mod inline;
mod rc;

use super::lir::{LirFn, LirProgram};

const ROUNDS: usize = 3;

/// Rewrites `program` in place without changing what it prints or how it exits. Only the
/// depth at which recursion faults `L077` may differ, since frames change size.
pub fn optimize(program: &mut LirProgram) {
    // First: it relies on the form lowering gives the code
    rc::run(program);
    program.functions.iter_mut().for_each(simplify);
    simplify(&mut program.entry);
    for _ in 0..ROUNDS {
        // `entry` keeps its call: `main`'s prologue holds the stack check
        if !inline::run(&mut program.functions) {
            break;
        }
        program.functions.iter_mut().for_each(simplify);
    }
}

fn simplify(function: &mut LirFn) {
    // First, so that no unreachable definition counts against a register
    cfg::run(function);
    for _ in 0..ROUNDS {
        let before = function.clone();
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

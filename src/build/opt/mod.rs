//! LIR optimization for [`Profile::Release`](super::Profile::Release). Debug never runs it.
//!
//! `tests.rs` is the differential oracle each pass must keep green.

mod arena;

use super::lir::LirProgram;

/// Rewrites `program` in place without changing what it prints or how it exits.
pub fn optimize(program: &mut LirProgram) {
    arena::run(program);
}

#[cfg(test)]
mod tests;

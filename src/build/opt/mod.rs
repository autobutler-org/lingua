//! LIR optimization for [`Profile::Release`](super::Profile::Release). Debug never runs it.
//!
//! No pass transforms anything yet: `optimize` is the identity, so release images match debug
//! ones. `tests.rs` is the differential oracle each pass must keep green.

use super::lir::LirProgram;

/// Rewrites `program` in place without changing what it prints or how it exits.
pub fn optimize(program: &mut LirProgram) {
    let _ = program;
}

#[cfg(test)]
mod tests;

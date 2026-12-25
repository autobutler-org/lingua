//! Strength reduction of unchecked signed division by a positive constant: shifts and masks
//! for a power of two, else a multiplication by the reciprocal (Granlund and Montgomery,
//! *Division by Invariant Integers using Multiplication*).

use super::range::{self, Emit, Interval};
use crate::build::lir::{BinOp, Inst, LirFn, Site, VReg};

pub fn run(function: &mut LirFn, sites: &[Site]) {
    range::rewrite(function, sites, reduce);
}

#[allow(clippy::many_single_char_names)]
fn reduce(inst: &Inst, x: Interval, y: Interval, emit: &mut Emit) -> bool {
    let (rem, v, a) = match *inst {
        Inst::Bin(BinOp::SDiv, v, a, _) => (false, v, a),
        Inst::Bin(BinOp::SRem, v, a, _) => (true, v, a),
        _ => return false,
    };
    let Some(d) = y.constant().filter(|d| *d > 0) else {
        return false;
    };
    if by_natural_power(rem, v, a, (x, y), emit) {
        return true;
    }
    if d.count_ones() == 1 {
        // Shifting rounds down, so add `d - 1` to a negative dividend to round toward 0
        let sign = emit.bin_imm(BinOp::Sar, a, 63);
        let bias = emit.bin_imm(BinOp::And, sign, d - 1);
        let biased = emit.bin(BinOp::Add, a, bias);
        if rem {
            let multiple = emit.bin_imm(BinOp::And, biased, -d);
            emit.push(Inst::Bin(BinOp::Sub, v, a, multiple));
        } else {
            let k = emit.konst(d.trailing_zeros().into());
            emit.push(Inst::Bin(BinOp::Sar, v, biased, k));
        }
        return true;
    }
    let (multiplier, shift) = magic(d);
    let mut q = emit.bin_imm(BinOp::SMulH, a, multiplier);
    if multiplier < 0 {
        // The multiplier is `2^64` more than the word that holds it
        q = emit.bin(BinOp::Add, q, a);
    }
    if shift > 0 {
        q = emit.bin_imm(BinOp::Sar, q, shift);
    }
    if x.lo < 0 {
        // The quotient so far is rounded down; add 1 for a negative dividend
        let negative = emit.bin_imm(BinOp::Shr, a, 63);
        q = emit.bin(BinOp::Add, q, negative);
    }
    if rem {
        let multiple = emit.bin_imm(BinOp::Mul, q, d);
        emit.push(Inst::Bin(BinOp::Sub, v, a, multiple));
    } else {
        emit.push(Inst::Move(v, q));
    }
    true
}

/// `v = a / b` (`a % b` if `rem`) as one shift (or mask), when `a` is never negative and `b` is
/// a constant power of two. Emits nothing and returns false otherwise.
#[allow(clippy::many_single_char_names)]
pub fn by_natural_power(
    rem: bool,
    v: VReg,
    a: VReg,
    (x, y): (Interval, Interval),
    emit: &mut Emit,
) -> bool {
    let Some(d) = y
        .constant()
        .filter(|d| x.lo >= 0 && *d > 0 && d.count_ones() == 1)
    else {
        return false;
    };
    let (op, n) = if rem {
        (BinOp::And, d - 1)
    } else {
        (BinOp::Shr, d.trailing_zeros().into())
    };
    let n = emit.konst(n);
    emit.push(Inst::Bin(op, v, a, n));
    true
}

// `(m, s)` where `a / d` is `a * m / 2^(64 + s)` rounded down, plus 1 if `a < 0`, for every `a`
// and a `d >= 2`. `m < 2^64` is wrapped into a word. The shift is the least whose rounding error
// is too small to matter for the largest dividend (Warren, *Hacker's Delight*, 10-1).
fn magic(d: i64) -> (i64, i64) {
    let d = u128::from(d.unsigned_abs());
    // The largest dividend with remainder `d - 1`
    let worst = (1u128 << 63) - 1 - (1u128 << 63) % d;
    let mut shift = 0;
    loop {
        let power = 1u128 << (64 + shift);
        let short = d - power % d;
        if power > worst * short {
            let multiplier = (power + short) / d;
            return (
                u64::try_from(multiplier).unwrap_or(u64::MAX).cast_signed(),
                shift,
            );
        }
        shift += 1;
    }
}

#[cfg(test)]
#[path = "div_tests.rs"]
mod tests;

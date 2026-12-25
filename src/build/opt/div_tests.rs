//! The reduced divisions, run in the evaluator against Rust's own.

use super::*;
use crate::build::Profile;
use crate::build::lir::{FnBuilder, dump};
use crate::build::lir_eval::Machine;

// `f(a)`, `a / d` or `a % d`, after the pass, with `a` in `range`
fn reduced(rem: bool, d: i64, range: Option<(i64, i64)>) -> LirFn {
    let mut b = FnBuilder::new("f", 1, None);
    let k = b.konst(d);
    let v = b.bin(if rem { BinOp::SRem } else { BinOp::SDiv }, 0, k);
    b.ret(Some(v));
    let mut function = LirFn {
        param_ranges: vec![range],
        ..b.finish()
    };
    run(&mut function, &[]);
    function
}

fn dividends() -> Vec<i64> {
    let mut all: Vec<i64> = (-1000..=1000).collect();
    for n in 0..1100 {
        all.extend([i64::MIN + n, i64::MAX - n]);
    }
    for k in 10..63 {
        for n in [-1, 0, 1] {
            all.extend([(1i64 << k) + n, -(1i64 << k) + n]);
        }
    }
    all
}

const DIVISORS: [i64; 20] = [
    1,
    2,
    3,
    4,
    5,
    6,
    7,
    9,
    10,
    16,
    25,
    100,
    125,
    625,
    1000,
    1_000_000_007,
    1 << 62,
    (1 << 62) + 1,
    i64::MAX - 1,
    i64::MAX,
];

#[test]
fn a_constant_divisor_needs_no_division_and_gives_the_same_result() {
    for d in DIVISORS {
        for range in [None, Some((0, i64::MAX))] {
            for rem in [false, true] {
                let functions = [reduced(rem, d, range)];
                let text = dump(&functions, &[]);
                assert!(!text.contains("sdiv") && !text.contains("srem"), "{text}");
                let mut machine = Machine::new(&functions, &[], Profile::Release);
                for a in dividends() {
                    if range.is_some() && a < 0 {
                        continue;
                    }
                    let want = if rem { a % d } else { a / d };
                    let got = machine.call("f", &[a.cast_unsigned()]).unwrap();
                    assert_eq!(got.cast_signed(), want, "{a} by {d}, rem {rem}\n{text}");
                }
            }
        }
    }
}

#[test]
fn magic_numbers_match_the_published_table() {
    // Hacker's Delight, table 10-1, 64-bit signed
    assert_eq!(magic(3), (0x5555_5555_5555_5556, 0));
    assert_eq!(magic(5), (0x6666_6666_6666_6667, 1));
    assert_eq!(magic(7), (0x4924_9249_2492_4925, 1));
    assert_eq!(magic(10), (0x6666_6666_6666_6667, 2));
    // A multiplier past `i64::MAX` wraps and needs the add
    assert!(DIVISORS.iter().any(|&d| d > 1 && magic(d).0 < 0));
}

#[test]
fn a_natural_dividend_takes_one_instruction() {
    let natural = Some((0, 100));
    let shift = dump(&[reduced(false, 8, natural)], &[]);
    assert!(
        shift.contains("v3 = const 3\n  v2 = shr v0, v3\n"),
        "{shift}"
    );
    let mask = dump(&[reduced(true, 8, natural)], &[]);
    assert!(mask.contains("v3 = const 7\n  v2 = and v0, v3\n"), "{mask}");
}

#[test]
fn a_divisor_that_is_negative_or_unknown_stays() {
    assert!(dump(&[reduced(false, -3, None)], &[]).contains("sdiv"));
    let mut b = FnBuilder::new("f", 2, None);
    let v = b.bin(BinOp::SRem, 0, 1);
    b.ret(Some(v));
    let mut function = b.finish();
    run(&mut function, &[]);
    assert!(dump(&[function], &[]).contains("srem v0, v1"));
}

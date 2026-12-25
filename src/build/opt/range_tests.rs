use super::*;
use crate::build::lir::{FnBuilder, dump};

const MIN: i64 = i64::MIN;
const MAX: i64 = i64::MAX;

fn r(lo: i64, hi: i64) -> Interval {
    Interval::new(lo, hi)
}

// The dump after the pass of a function whose parameters have `ranges`
fn ranged(ranges: &[(i64, i64)], build: impl FnOnce(&mut FnBuilder)) -> String {
    let mut b = FnBuilder::new("f", u32::try_from(ranges.len()).unwrap(), None);
    build(&mut b);
    let mut function = LirFn {
        param_ranges: ranges.iter().copied().map(Some).collect(),
        ..b.finish()
    };
    run(&mut function, &[]);
    dump(&[function], &[])
}

// The first instruction of `v0 op v1` after the pass, for operands in these ranges
fn reduced(op: ChkOp, a: (i64, i64), b: (i64, i64)) -> String {
    let text = ranged(&[a, b], |f| {
        let v = f.chk(op, 0, 1, 5);
        f.ret(Some(v));
    });
    text.lines().nth(2).unwrap().trim().to_owned()
}

#[test]
fn every_transfer_function_covers_every_result() {
    const SMALL: i64 = 5;
    let intervals: Vec<Interval> = (-SMALL..=SMALL)
        .flat_map(|lo| (lo..=SMALL).map(move |hi| r(lo, hi)))
        .collect();
    let bins = [
        BinOp::Add,
        BinOp::Sub,
        BinOp::Mul,
        BinOp::And,
        BinOp::Or,
        BinOp::Shl,
        BinOp::Shr,
        BinOp::UDiv,
        BinOp::URem,
        BinOp::SDiv,
        BinOp::SRem,
        BinOp::SMulH,
        BinOp::Sar,
    ];
    let eval = |op, a: i64, b: i64| {
        let (x, y) = (a.cast_unsigned(), b.cast_unsigned());
        Some(match op {
            BinOp::Add => a + b,
            BinOp::Sub => a - b,
            BinOp::Mul => a * b,
            BinOp::And => a & b,
            BinOp::Or => a | b,
            BinOp::Shl => a << (b & 63),
            BinOp::Shr => (x >> (y & 63)).cast_signed(),
            BinOp::UDiv => x.checked_div(y)?.cast_signed(),
            BinOp::URem => x.checked_rem(y)?.cast_signed(),
            BinOp::SDiv => a.checked_div(b)?,
            BinOp::SRem => a.checked_rem(b)?,
            BinOp::SMulH => (a * b) >> 63,
            BinOp::Sar => a >> (b & 63),
        })
    };
    let tests = [
        CmpOp::Eq,
        CmpOp::Ne,
        CmpOp::Lt,
        CmpOp::Le,
        CmpOp::Gt,
        CmpOp::Ge,
        CmpOp::ULt,
    ];
    let holds = |op, a: i64, b: i64| match op {
        CmpOp::Eq => a == b,
        CmpOp::Ne => a != b,
        CmpOp::Lt => a < b,
        CmpOp::Le => a <= b,
        CmpOp::Gt => a > b,
        CmpOp::Ge => a >= b,
        CmpOp::ULt => a.cast_unsigned() < b.cast_unsigned(),
    };
    for &a in &intervals {
        for &b in &intervals {
            let results = bins.map(|op| unchecked(op, a, b));
            let refined = tests.map(|op| compared(op, a, b));
            for x in a.lo..=a.hi {
                for y in b.lo..=b.hi {
                    for (op, result) in bins.into_iter().zip(results) {
                        if let Some(n) = eval(op, x, y) {
                            assert!(result.contains(n), "{x} {op:?} {y} in {a:?} {b:?}");
                        }
                    }
                    for (op, refined) in tests.into_iter().zip(refined) {
                        let kept = refined.is_some_and(|(a, b)| a.contains(x) && b.contains(y));
                        assert!(kept || !holds(op, x, y), "{x} {op:?} {y} in {a:?} {b:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn transfer_functions_hold_at_the_extremes() {
    let top = Interval::TOP;
    assert_eq!(quotient(top, r(-1, -1)), r(-MAX, MAX));
    assert_eq!(quotient(top, r(0, 0)), top);
    assert_eq!(remainder(top, r(2, 2)), r(-1, 1));
    assert_eq!(remainder(top, r(MIN, MIN)), r(-MAX, MAX));
    assert_eq!(remainder(top, r(0, 0)), r(0, 0));
    assert_eq!(remainder(r(0, 9), r(MIN, MAX)), r(0, 9));
    // Wrapped, so nothing is known; checked, so the result is in range
    assert_eq!(unchecked(BinOp::Add, r(0, MAX), r(0, 1)), top);
    assert_eq!(
        Interval::checked(exact(ChkOp::Add, r(0, MAX), r(1, 1))),
        r(1, MAX)
    );
    assert_eq!(unchecked(BinOp::Shr, top, r(1, 1)), r(0, MAX));
    assert_eq!(compared(CmpOp::Lt, top, r(MIN, MIN)), None);
    assert_eq!(compared(CmpOp::Gt, top, r(MAX, MAX)), None);
    assert_eq!(compared(CmpOp::ULt, top, r(0, 8)), Some((r(0, 7), r(0, 8))));
}

#[test]
fn arithmetic_that_fits_loses_its_check() {
    let percent = (1, 100);
    let cents = (0, MAX);
    assert_eq!(reduced(ChkOp::Mul, percent, percent), "v2 = mul v0, v1");
    assert_eq!(reduced(ChkOp::Sub, cents, cents), "v2 = sub v0, v1");
    assert_eq!(reduced(ChkOp::Add, (0, MAX - 1), (1, 1)), "v2 = add v0, v1");
    assert_eq!(
        reduced(ChkOp::Add, cents, (1, 1)),
        "v2 = add.chk v0, v1 @site.5"
    );
    assert_eq!(
        reduced(ChkOp::Mul, cents, percent),
        "v2 = mul.chk v0, v1 @site.5"
    );
    assert_eq!(
        reduced(ChkOp::Sub, (MIN, 0), (1, 1)),
        "v2 = sub.chk v0, v1 @site.5"
    );
}

#[test]
fn each_division_check_goes_on_its_own() {
    let any = (MIN, MAX);
    for (a, b, want) in [
        (any, any, "div.chk v0, v1 @site.5"),
        (any, (1, MAX), "sdiv v0, v1"),
        (any, (2, 3), "sdiv v0, v1"),
        (any, (MIN, -2), "sdiv v0, v1"),
        ((MIN + 1, MAX), (-1, -1), "sdiv v0, v1"),
        ((0, MAX), any, "div.zero.chk v0, v1 @site.5"),
        (any, (0, MAX), "div.zero.chk v0, v1 @site.5"),
        (any, (MIN, -1), "div.over.chk v0, v1 @site.5"),
    ] {
        assert_eq!(reduced(ChkOp::Div, a, b), format!("v2 = {want}"));
        assert_eq!(
            reduced(ChkOp::Rem, a, b),
            format!("v2 = {want}").replace("div", "rem")
        );
    }
    // A dropped check stays dropped when less is known, as after inlining
    assert_eq!(
        reduced(ChkOp::DivZero, any, any),
        "v2 = div.zero.chk v0, v1 @site.5"
    );
    assert_eq!(reduced(ChkOp::DivZero, any, (1, MAX)), "v2 = sdiv v0, v1");
}

#[test]
fn a_negation_keeps_its_check_only_when_it_may_be_of_int_min() {
    let neg = |b: &mut FnBuilder| {
        let v = b.neg(0, 5);
        b.ret(Some(v));
    };
    let safe = ranged(&[(MIN + 1, MAX)], neg);
    assert!(safe.contains("v2 = const 0\n  v1 = sub v2, v0\n"), "{safe}");
    assert!(ranged(&[(MIN, 0)], neg).contains("neg.chk v0"));
}

#[test]
fn a_site_bounds_its_operands_by_their_types() {
    let mut b = FnBuilder::new("f", 1, None);
    let (x, y) = (b.load(0, 8), b.load(0, 16));
    let v = b.chk(ChkOp::Sub, x, y, 0);
    b.ret(Some(v));
    let mut function = b.finish();
    let site = |operands| Site {
        at: String::new(),
        reports: vec![],
        operands,
    };
    run(&mut function, &[site(vec![])]);
    assert!(dump(std::slice::from_ref(&function), &[]).contains("sub.chk"));
    run(&mut function, &[site(vec![(0, MAX), (0, MAX)])]);
    assert!(dump(&[function], &[]).contains("v3 = sub v1, v2"));
}

#[test]
fn a_branch_refines_both_sides_and_a_reassignment_forgets_the_test() {
    // if v0 >= 0 { v0 % 2 } else { v0 % 2 }, then a stale test
    let any = (MIN, MAX);
    let text = ranged(&[any, any], |b| {
        let natural = b.cmp_imm(CmpOp::Ge, 0, 0);
        let two = b.konst(2);
        b.if_else(
            natural,
            |b| {
                let v = b.chk(ChkOp::Rem, 0, two, 1);
                b.ret(Some(v));
            },
            |b| {
                let one = b.konst(1);
                let v = b.chk(ChkOp::Add, 0, one, 2);
                b.ret(Some(v));
            },
        );
    });
    assert!(text.contains("= and v0, "), "{text}");
    assert!(text.contains("= add v0, "), "{text}");

    let stale = ranged(&[any, any], |b| {
        let small = b.cmp_imm(CmpOp::Lt, 0, 10);
        b.mov(0, 1);
        b.if_(small, |b| {
            let one = b.konst(1);
            let v = b.chk(ChkOp::Add, 0, one, 2);
            b.ret(Some(v));
        });
        b.ret(None);
    });
    assert!(stale.contains("add.chk"), "{stale}");

    // factor != 0 leaves 1.. of 0..
    let nonzero = ranged(&[any, (0, MAX)], |b| {
        let factor = b.cmp_imm(CmpOp::Ne, 1, 0);
        b.if_(factor, |b| {
            let v = b.chk(ChkOp::Div, 0, 1, 1);
            b.ret(Some(v));
        });
        b.ret(None);
    });
    assert!(nonzero.contains("= sdiv v0, v1"), "{nonzero}");
}

#[test]
fn a_loop_widens_the_bound_that_moves_and_keeps_the_one_that_does_not() {
    // for i in 0..v0 { store i + 1; store i - 1; total += i }
    let text = ranged(&[(MIN, MAX), (MIN, MAX)], |b| {
        let zero = b.konst(0);
        let one = b.konst(1);
        let (i, total) = (b.fresh(), b.fresh());
        b.mov(i, zero);
        b.mov(total, zero);
        b.while_(
            |b| b.cmp(CmpOp::Lt, i, 0),
            |b| {
                let next = b.chk(ChkOp::Add, i, one, 1);
                b.store(1, 0, next);
                let last = b.chk(ChkOp::Sub, i, one, 2);
                b.store(1, 8, last);
                let sum = b.chk(ChkOp::Add, total, i, 3);
                b.mov(total, sum);
                b.add_imm(i, 1);
            },
        );
        b.ret(Some(total));
    });
    assert!(!text.contains("@site.1"), "{text}");
    assert!(!text.contains("@site.2"), "{text}");
    assert!(text.contains("add.chk v5, v4 @site.3"), "{text}");
}

#[test]
fn a_self_tail_call_enters_with_the_parameters_types() {
    // f(n: 0.., k: any) = if n == 0 { k } else { f(n - 1, k + n) }
    let text = ranged(&[(0, MAX), (MIN, MAX)], |b| {
        let done = b.cmp_imm(CmpOp::Eq, 0, 0);
        b.if_(done, |b| b.ret(Some(1)));
        let one = b.konst(1);
        let n = b.chk(ChkOp::Sub, 0, one, 1);
        let k = b.chk(ChkOp::Add, 1, 0, 2);
        b.mov(0, n);
        b.mov(1, k);
        b.jump(0);
    });
    assert!(!text.contains("@site.1"), "{text}");
    assert!(text.contains("@site.2"), "{text}");
}

#[test]
fn an_impossible_branch_is_left_alone() {
    let text = ranged(&[(1, 5)], |b| {
        let never = b.cmp_imm(CmpOp::Lt, 0, 0);
        b.if_(never, |b| {
            let v = b.chk(ChkOp::Add, 0, 0, 9);
            b.ret(Some(v));
        });
        b.ret(None);
    });
    assert!(text.contains("add.chk v0, v0 @site.9"), "{text}");
}

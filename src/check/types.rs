//! Integer ranges, elimination (`S <: T`), and how types print in diagnostics
//! (docs/lingua1.md, Types > Ranges, Elimination and introduction, Arithmetic).

use crate::ast::BinOp;
use crate::tir::{CmpOp, Range, Symbol, SymbolKind, TirExpr, TirKind, Type, TypeKind};

pub const FULL: Range = Range {
    lo: i64::MIN,
    hi: i64::MAX,
};

/// The anonymous type of a range: `Int` for the full range, else a bound.
pub fn of_range(r: Range) -> Type {
    if r == FULL {
        Type::Int
    } else {
        Type::Bound { lo: r.lo, hi: r.hi }
    }
}

pub fn contains(outer: Range, inner: Range) -> bool {
    outer.lo <= inner.lo && inner.hi <= outer.hi
}

/// The newtype behind a nominal, if `ty` is one.
fn newtype<'a>(symbols: &'a [Symbol], ty: &Type) -> Option<(&'a Type, Option<Range>)> {
    match ty {
        Type::Nominal(id) => match &symbols[*id as usize].kind {
            SymbolKind::Type(TypeKind::Newtype { base, range }) => Some((base, *range)),
            _ => None,
        },
        _ => None,
    }
}

/// The static range of an integer type (`Int`, a bound, or an integer nominal).
pub fn range(symbols: &[Symbol], ty: &Type) -> Option<Range> {
    match ty {
        Type::Int => Some(FULL),
        Type::Bound { lo, hi } => Some(Range { lo: *lo, hi: *hi }),
        _ => match newtype(symbols, ty) {
            Some((Type::Int, range)) => Some(range.unwrap_or(FULL)),
            _ => None,
        },
    }
}

pub fn is_int(symbols: &[Symbol], ty: &Type) -> bool {
    range(symbols, ty).is_some()
}

pub fn is_nominal_int(symbols: &[Symbol], ty: &Type) -> bool {
    matches!(newtype(symbols, ty), Some((Type::Int, _)))
}

pub fn is_nominal_text(symbols: &[Symbol], ty: &Type) -> bool {
    matches!(newtype(symbols, ty), Some((Type::Text, _)))
}

/// `Text` or a nominal text type.
pub fn is_textual(symbols: &[Symbol], ty: &Type) -> bool {
    *ty == Type::Text || is_nominal_text(symbols, ty)
}

/// `S <: T`: identity, an integer type into `Int` or a wider anonymous bound, and nominal
/// text into `Text`. Never into a nominal.
pub fn subtype(symbols: &[Symbol], s: &Type, t: &Type) -> bool {
    if s == t {
        return true;
    }
    match t {
        Type::Int => is_int(symbols, s),
        Type::Bound { lo, hi } => {
            range(symbols, s).is_some_and(|r| contains(Range { lo: *lo, hi: *hi }, r))
        }
        Type::Text => is_nominal_text(symbols, s),
        _ => false,
    }
}

/// A range in a diagnostic: `1 through 100`, `at least 0`, or `50` for a single value.
pub fn range_text(r: Range) -> String {
    match (r.lo, r.hi) {
        (lo, hi) if lo == hi => lo.to_string(),
        (i64::MIN, i64::MAX) => "any `Int`".into(),
        (lo, i64::MAX) => format!("at least {lo}"),
        (i64::MIN, hi) => format!("at most {hi}"),
        (lo, hi) => format!("{lo} through {hi}"),
    }
}

fn bound_text(lo: i64, hi: i64) -> String {
    if hi == i64::MAX {
        format!("Int at least {lo}")
    } else {
        format!("Int in {lo} through {hi}")
    }
}

/// The type as source spells it: `Cents`, `List<Line>`, `Int in 1 through 100`.
pub fn show(symbols: &[Symbol], ty: &Type) -> String {
    match ty {
        Type::Int => "Int".into(),
        Type::Text => "Text".into(),
        Type::Bool => "Bool".into(),
        Type::Nothing => "Nothing".into(),
        Type::Nominal(id) => symbols[*id as usize].name.clone(),
        Type::List(t) => format!("List<{}>", show(symbols, t)),
        Type::Result(t, e) => format!("Result<{}, {}>", show(symbols, t), show(symbols, e)),
        Type::Bound { lo, hi } => bound_text(*lo, *hi),
        Type::ExprAst => "Expr".into(),
        Type::TypeAst => "Type".into(),
        Type::TypeExprAst => "TypeExpr".into(),
        Type::Pending(text) => text.clone(),
    }
}

/// Whether `ty` exists only at compile time: `Expr`, `Type`, `TypeExpr`, `SumVariant`, or
/// `RecordField`, alone or inside a list or a result (docs/lingua1.md, Sorts of types).
pub fn comptime_only(ty: &Type) -> bool {
    use crate::tir::prelude::{RECORD_FIELD, SUM_VARIANT};
    match ty {
        Type::ExprAst | Type::TypeAst | Type::TypeExprAst => true,
        Type::Nominal(id) => matches!(*id, SUM_VARIANT | RECORD_FIELD),
        Type::List(t) => comptime_only(t),
        Type::Result(t, e) => comptime_only(t) || comptime_only(e),
        _ => false,
    }
}

/// Folds integer arithmetic for a comptime bound; `None` on overflow or a zero divisor.
pub fn fold(op: BinOp, a: i64, b: i64) -> Option<i64> {
    match op {
        BinOp::Add => a.checked_add(b),
        BinOp::Sub => a.checked_sub(b),
        BinOp::Mul => a.checked_mul(b),
        BinOp::Div => a.checked_div(b),
        BinOp::Rem => a.checked_rem(b),
        _ => None,
    }
}

/// The static result of `+ - * / %` from the operand ranges.
pub fn arith(op: BinOp, a: Range, b: Range) -> Type {
    let natural = |r: Range| r.lo >= 0;
    match op {
        BinOp::Add | BinOp::Mul if natural(a) && natural(b) => of_range(Range {
            lo: 0,
            hi: i64::MAX,
        }),
        BinOp::Div if b.lo == b.hi && b.lo >= 1 => of_range(Range {
            lo: a.lo / b.lo,
            hi: a.hi / b.lo,
        }),
        BinOp::Div if natural(a) && b.lo >= 1 => of_range(Range { lo: 0, hi: a.hi }),
        BinOp::Rem if b.lo >= 1 => {
            let top = b.hi - 1;
            of_range(Range {
                lo: if natural(a) { 0 } else { -top },
                hi: top,
            })
        }
        _ => Type::Int,
    }
}

/// An inclusive interval over the mathematical integers. Every end that an operator computes
/// from two `i64` ranges fits in an `i128`.
pub type Interval = (i128, i128);

/// What of `interval` fits in `int`, the range of the machine integer: a result outside faults,
/// so no value that survives the operation is lost. `None` if every result faults.
pub fn clip((lo, hi): Interval, int: Range) -> Option<Range> {
    let (lo, hi) = (lo.max(int.lo.into()), hi.min(int.hi.into()));
    if lo > hi {
        return None;
    }
    let (lo, hi) = (i64::try_from(lo).ok()?, i64::try_from(hi).ok()?);
    Some(Range { lo, hi })
}

// The least through the greatest of `op` on an end of `a` and an end of `b`
fn corners(a: Range, b: Range, op: fn(i128, i128) -> i128) -> Interval {
    let at = |x: i64, y: i64| op(x.into(), y.into());
    let all = [
        at(a.lo, b.lo),
        at(a.lo, b.hi),
        at(a.hi, b.lo),
        at(a.hi, b.hi),
    ];
    all.iter()
        .fold((all[0], all[0]), |(lo, hi), &n| (lo.min(n), hi.max(n)))
}

/// The results of `a op b` before the overflow check (docs/intervals-and-prelude.md,
/// Operators). `None` if the only divisor is 0, or `op` is not arithmetic.
pub fn interval(op: BinOp, a: Range, b: Range) -> Option<Interval> {
    // The divisors below 0 and above it
    let below = (b.lo < 0).then(|| Range {
        lo: b.lo,
        hi: b.hi.min(-1),
    });
    let above = (b.hi > 0).then(|| Range {
        lo: b.lo.max(1),
        hi: b.hi,
    });
    let divisors = [below, above].into_iter().flatten();
    match op {
        BinOp::Add => Some(corners(a, b, |x, y| x + y)),
        BinOp::Sub => Some(corners(a, b, |x, y| x - y)),
        BinOp::Mul => Some(corners(a, b, |x, y| x * y)),
        // Truncating division is monotone in each operand while the divisor keeps its sign
        BinOp::Div => divisors
            .map(|b| corners(a, b, |x, y| x / y))
            .reduce(|(lo, hi), (l, h)| (lo.min(l), hi.max(h))),
        BinOp::Rem => divisors
            .reduce(|below, above| Range {
                lo: below.lo,
                hi: above.hi,
            })
            .map(|b| remainder(a, b)),
        _ => None,
    }
}

// `a % b`, for a `b` that is not `{0}` and has no end at 0
fn remainder(a: Range, b: Range) -> Interval {
    let (lo, hi) = (i128::from(a.lo), i128::from(a.hi));
    if b.lo == b.hi {
        let k = i128::from(b.lo);
        if lo / k == hi / k {
            return (lo % k, hi % k);
        }
    }
    let ends = [b.lo.unsigned_abs(), b.hi.unsigned_abs()];
    let spans_zero = b.lo < 0 && b.hi > 0;
    let least = if spans_zero { 1 } else { ends[0].min(ends[1]) };
    if a.lo.unsigned_abs().max(a.hi.unsigned_abs()) < least {
        return (lo, hi);
    }
    // The sign of the dividend, and smaller than both operands
    let most = i128::from(ends[0].max(ends[1])) - 1;
    (lo.max(-most).min(0), hi.min(most).max(0))
}

/// The results of unary `-` before the overflow check.
pub fn negated(a: Range) -> Interval {
    (-i128::from(a.hi), -i128::from(a.lo))
}

/// Why an operation faults for every pair of operands.
#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    /// The only divisor is 0
    ZeroDivisor,
    /// Every result is in this interval, outside the machine integer. For `%` it is the quotient
    Overflow(Interval),
}

/// The exact range of `a op b`, for an arithmetic `op` on the machine integer `int`.
pub fn exact(op: BinOp, a: Range, b: Range, int: Range) -> Result<Range, Fault> {
    // `INT_MIN % -1` is 0, but its quotient does not fit
    let overflowing_rem = op == BinOp::Rem && a.hi == int.lo && b.lo == -1 && b.hi <= 0;
    let op = if overflowing_rem { BinOp::Div } else { op };
    let interval = interval(op, a, b).ok_or(Fault::ZeroDivisor)?;
    clip(interval, int).ok_or(Fault::Overflow(interval))
}

/// Whether `a op b` is an `Int` for every pair of operands. Only for `+`, `-`, and `*`.
pub fn never_overflows(op: BinOp, a: Range, b: Range) -> bool {
    interval(op, a, b)
        .is_some_and(|(lo, hi)| i128::from(FULL.lo) <= lo && hi <= i128::from(FULL.hi))
}

pub fn max(a: Range, b: Range) -> Range {
    Range {
        lo: a.lo.max(b.lo),
        hi: a.hi.max(b.hi),
    }
}

/// The one answer of `a op b` for every pair of operands; `None` if it depends on the values.
pub fn decided(op: CmpOp, a: Range, b: Range) -> Option<bool> {
    let less = |a: Range, b: Range| {
        if a.hi < b.lo {
            Some(true)
        } else if a.lo >= b.hi {
            Some(false)
        } else {
            None
        }
    };
    let equal = if a.hi < b.lo || b.hi < a.lo {
        Some(false)
    } else {
        (a.lo == a.hi && a == b).then_some(true)
    };
    match op {
        CmpOp::Lt => less(a, b),
        CmpOp::Gt => less(b, a),
        CmpOp::Le => less(b, a).map(|v| !v),
        CmpOp::Ge => less(a, b).map(|v| !v),
        CmpOp::Eq => equal,
        CmpOp::Ne => equal.map(|v| !v),
    }
}

pub fn min(a: Range, b: Range) -> Range {
    Range {
        lo: a.lo.min(b.lo),
        hi: a.hi.min(b.hi),
    }
}

/// The results of `abs` before the overflow check.
pub fn magnitude(a: Range) -> Interval {
    let (lo, hi) = (i128::from(a.lo), i128::from(a.hi));
    if lo >= 0 {
        (lo, hi)
    } else if hi <= 0 {
        (-hi, -lo)
    } else {
        (0, hi.max(-lo))
    }
}

/// The range of `i` in `for i in low until high`; `None` if the body never runs.
pub fn binder(low: Range, high: Range) -> Option<Range> {
    (low.lo < high.hi).then(|| Range {
        lo: low.lo,
        hi: high.hi - 1,
    })
}

/// The exact range of an integer expression, inside the range of its type.
pub fn exact_range(symbols: &[Symbol], e: &TirExpr) -> Option<Range> {
    match e.kind {
        TirKind::Int(v) => Some(Range { lo: v, hi: v }),
        _ => e.range.or_else(|| range(symbols, &e.ty)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(lo: i64, hi: i64) -> Range {
        Range { lo, hi }
    }

    #[test]
    fn arithmetic_bounds_follow_the_table() {
        let cents = r(0, i64::MAX);
        assert_eq!(
            arith(BinOp::Add, cents, r(1, i64::MAX)),
            Type::Bound {
                lo: 0,
                hi: i64::MAX
            }
        );
        assert_eq!(arith(BinOp::Sub, cents, cents), Type::Int);
        assert_eq!(arith(BinOp::Add, FULL, cents), Type::Int);
        assert_eq!(
            arith(BinOp::Rem, cents, r(100, 100)),
            Type::Bound { lo: 0, hi: 99 }
        );
        assert_eq!(
            arith(BinOp::Div, cents, r(100, 100)),
            Type::Bound {
                lo: 0,
                hi: 92_233_720_368_547_758
            }
        );
        assert_eq!(
            arith(BinOp::Rem, FULL, r(2, 2)),
            Type::Bound { lo: -1, hi: 1 }
        );
        assert_eq!(
            arith(BinOp::Div, cents, r(1, 9)),
            Type::Bound {
                lo: 0,
                hi: i64::MAX
            }
        );
        assert_eq!(arith(BinOp::Div, cents, FULL), Type::Int);
        assert_eq!(
            arith(BinOp::Div, r(0, 100), r(2, 2)),
            Type::Bound { lo: 0, hi: 50 }
        );
    }

    // Every range of a 4-bit integer, and the checked operators over it
    const SMALL: Range = Range { lo: -8, hi: 7 };

    fn small_ranges() -> impl Iterator<Item = Range> + Clone {
        (SMALL.lo..=SMALL.hi).flat_map(|lo| (lo..=SMALL.hi).map(move |hi| Range { lo, hi }))
    }

    fn survivors(op: BinOp, a: Range, b: Range) -> impl Iterator<Item = i64> {
        (a.lo..=a.hi)
            .flat_map(move |x| (b.lo..=b.hi).map(move |y| (x, y)))
            .filter_map(move |(x, y)| match op {
                BinOp::Rem if (x, y) == (SMALL.lo, -1) => None,
                _ => fold(op, x, y),
            })
            .filter(|v| (SMALL.lo..=SMALL.hi).contains(v))
    }

    #[test]
    fn every_small_result_is_in_the_interval_and_the_interval_is_in_the_type() {
        for op in [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::Rem] {
            for a in small_ranges() {
                for b in small_ranges() {
                    let interval = interval(op, a, b);
                    let clipped = interval.and_then(|i| clip(i, SMALL));
                    let mut least_most: Option<Range> = None;
                    for v in survivors(op, a, b) {
                        assert!(
                            clipped.is_some_and(|r| contains(r, Range { lo: v, hi: v })),
                            "{op:?} {a:?} {b:?}: {v} is outside {clipped:?}"
                        );
                        let seen = least_most.unwrap_or(Range { lo: v, hi: v });
                        least_most = Some(Range {
                            lo: seen.lo.min(v),
                            hi: seen.hi.max(v),
                        });
                    }
                    // A guaranteed fault is exactly an operation with no survivor
                    let faults = exact(op, a, b, SMALL).is_err();
                    assert_eq!(faults, least_most.is_none(), "{op:?} {a:?} {b:?}");
                    let Some(r) = clipped else { continue };
                    let lingua1 = range(&[], &arith(op, a, b)).unwrap();
                    assert!(contains(lingua1, r), "{op:?} {a:?} {b:?}: {r:?}");
                    // Exact unless something was clipped
                    if op != BinOp::Rem && interval == Some((r.lo.into(), r.hi.into())) {
                        assert_eq!(least_most, Some(r), "{op:?} {a:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_small_negation_abs_max_and_min_is_in_its_interval() {
        for a in small_ranges() {
            let survivors = || (a.lo..=a.hi).map(|v| -v).filter(|v| *v <= SMALL.hi);
            let want = survivors().min().zip(survivors().max());
            assert_eq!(
                clip(negated(a), SMALL),
                want.map(|(lo, hi)| Range { lo, hi })
            );
            let magnitudes = || {
                (a.lo..=a.hi)
                    .map(i64::abs)
                    .filter(|v| (0..=SMALL.hi).contains(v))
            };
            let want = magnitudes().min().zip(magnitudes().max());
            assert_eq!(
                clip(magnitude(a), SMALL),
                want.map(|(lo, hi)| Range { lo, hi }),
                "abs {a:?}"
            );
            for b in small_ranges() {
                for (range, op) in [
                    (max(a, b), i64::max as fn(i64, i64) -> i64),
                    (min(a, b), i64::min),
                ] {
                    let all = || (a.lo..=a.hi).flat_map(|x| (b.lo..=b.hi).map(move |y| op(x, y)));
                    let want = all().min().zip(all().max());
                    assert_eq!(Some(range), want.map(|(lo, hi)| Range { lo, hi }));
                }
            }
        }
    }

    #[test]
    fn a_comparison_is_decided_exactly_when_every_small_pair_agrees() {
        let holds = |op: CmpOp, x: i64, y: i64| match op {
            CmpOp::Lt => x < y,
            CmpOp::Gt => x > y,
            CmpOp::Le => x <= y,
            CmpOp::Ge => x >= y,
            CmpOp::Eq => x == y,
            CmpOp::Ne => x != y,
        };
        for op in [
            CmpOp::Lt,
            CmpOp::Gt,
            CmpOp::Le,
            CmpOp::Ge,
            CmpOp::Eq,
            CmpOp::Ne,
        ] {
            for a in small_ranges() {
                for b in small_ranges() {
                    let mut answers = (a.lo..=a.hi)
                        .flat_map(|x| (b.lo..=b.hi).map(move |y| (x, y)))
                        .map(|(x, y)| holds(op, x, y));
                    let first = answers.next();
                    let want = first.filter(|v| answers.all(|w| w == *v));
                    assert_eq!(decided(op, a, b), want, "{op:?} {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn every_small_iteration_is_in_the_binder_range() {
        for low in small_ranges() {
            for high in small_ranges() {
                let binder = binder(low, high);
                let values = (low.lo..=low.hi).flat_map(|l| (l..high.hi).map(move |i| (l, i)));
                let least = values.clone().map(|(_, i)| i).min();
                let most = values.map(|(_, i)| i).max();
                assert_eq!(binder, least.zip(most).map(|(lo, hi)| Range { lo, hi }));
            }
        }
    }

    #[test]
    fn exact_ranges_follow_the_design_examples() {
        let int_max = i64::MAX;
        let cents = r(0, int_max);
        for (op, a, b, want) in [
            (BinOp::Add, r(1, 10), r(1, 10), r(2, 20)),
            (BinOp::Sub, r(1, 10), r(1, 10), r(-9, 9)),
            (BinOp::Sub, r(100, 100), r(1, 100), r(0, 99)),
            (BinOp::Sub, cents, cents, r(-int_max, int_max)),
            (BinOp::Mul, r(-3, 4), r(-5, 2), r(-20, 15)),
            (BinOp::Div, r(1, 100), r(2, 5), r(0, 50)),
            (BinOp::Div, r(10, 20), r(-2, 2), r(-20, 20)),
            (BinOp::Rem, r(0, 7), r(100, 100), r(0, 7)),
            (BinOp::Rem, r(203, 207), r(100, 100), r(3, 7)),
            (BinOp::Rem, FULL, r(-7, 7), r(-6, 6)),
            // At the limits of `Int`
            (BinOp::Mul, FULL, FULL, FULL),
            (BinOp::Rem, FULL, FULL, r(-int_max, int_max)),
            (BinOp::Div, FULL, r(-1, -1), r(-int_max, int_max)),
        ] {
            assert_eq!(exact(op, a, b, FULL), Ok(want), "{op:?} {a:?} {b:?}");
        }
        let min = r(i64::MIN, i64::MIN);
        let over = i128::from(int_max) + 1;
        for (op, a, b, want) in [
            (
                BinOp::Add,
                r(int_max, int_max),
                r(1, 10),
                Fault::Overflow((over, over + 9)),
            ),
            (BinOp::Div, min, r(-1, 0), Fault::Overflow((over, over))),
            // The quotient, since the remainder itself would fit
            (BinOp::Rem, min, r(-1, 0), Fault::Overflow((over, over))),
            (BinOp::Div, cents, r(0, 0), Fault::ZeroDivisor),
            (BinOp::Rem, min, r(0, 0), Fault::ZeroDivisor),
        ] {
            assert_eq!(exact(op, a, b, FULL), Err(want), "{op:?} {a:?} {b:?}");
        }
        assert_eq!(clip(negated(min), FULL), None);
        assert_eq!(binder(FULL, min), None);
    }

    #[test]
    fn elimination_widens_but_never_narrows() {
        let s = crate::tir::prelude::symbols();
        let b = |lo, hi| Type::Bound { lo, hi };
        assert!(subtype(&s, &b(0, 10), &Type::Int));
        assert!(subtype(&s, &b(0, 10), &b(0, 100)));
        assert!(!subtype(&s, &b(0, 100), &b(0, 10)));
        assert!(!subtype(&s, &Type::Int, &b(0, 10)));
        assert!(!subtype(&s, &Type::Text, &Type::Int));
    }
}

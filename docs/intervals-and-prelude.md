# Exact Intervals and Prelude Additions

| | |
|---|---|
| **Document** | Design of exact integer ranges, compile-time guaranteed-fault checks, the `while` rail, and prelude additions (issue #147) |
| **Author** | placeholder |
| **Date** | 2026-12-25 |
| **Status** | Proposed, except steps 1 to 4 and 6 to 8 of the [Implementation Plan](#implementation-plan): `euler/` has no dummy loop sums, ranges are computed, drop overflow checks, decide acceptance, and report guaranteed faults, a vacuous `set` is `L083`, and the scalar, text, and list functions are in the prelude. The list functions always copy. The [amendments](#proposed-amendments-to-lingua1md) for those steps are applied, and the others are not. [lingua1.md](lingua1.md) is normative |
| **Audience** | Engineers changing `src/check`, `src/eval`, and `src/build` |

The programs in `euler/` exposed three gaps. The sum of two values in `1 through 10` has type `Int at least 0`, so without exact ranges it does not check as `Int in 0 through 100`. Every open-ended loop declared a dummy `type Loop` and wrote `set state = Again` to satisfy `L030`. The prelude had no `min`, no `abs`, almost no text operations, and no way to build a list of N elements in less than O(N²).

---

## Overview

```lingua
fn mean_score(a: Int in 1 through 10, b: Int in 1 through 10) -> Int in 1 through 10
  pure
  example "rounds down"
    a: 3
    b: 8
    -> 5
  end

  let total = a + b
  return total / 2
end fn mean_score
```

Without exact ranges this is `L023`. Under this design `total` has range `2 through 20`, `total / 2` has range `1 through 10`, and the `return` adopts.

- Every integer expression has a type, as today, and an exact **range** inside that type. The range decides what is accepted. It never changes a type.
- Because types do not change, no program that checks today is rejected by the range rules themselves.
- An operation that cannot succeed for any value in its operand ranges is `L040` or `L076` at compile time.
- An `if` or a `for` with statements that can never run is `L082`.
- A `set` that gives a `while` variable the value it already holds is `L083`. There is no new loop form: a bounded `for` or a payload-carrying variant replaces the dummy sum, and both are legal `lingua1` today.
- The prelude gains `min`, `abs`, `contains`, `starts_with`, `ends_with`, `replace`, `chars`, `bytes`, `slice`, `reverse`, `append`, `put`, and `repeat`. `set xs = append(xs, e)` is amortized O(1).

---

## Goals & Non-Goals

### Goals

- `+`, `-`, `*`, `/`, `%`, unary `-`, `min`, `max`, `abs`, and a `for` binder carry the tightest range that one rule per operator can compute.
- A guaranteed fault is reported at the operator, before any example runs.
- Every `euler/` loop can be written without a dummy sum.
- The Sieve of Eratosthenes is expressible in O(N log log N) time and O(N) memory.
- Every rule is marked `lingua1` or `lingua2` under the [Rollout Plan](lingua1.md#rollout-plan).

### Non-Goals

- Hindley–Milner inference, type variables in user code, or a constraint solver. A range is computed bottom-up from operand ranges, once.
- User-defined generics or operator overloading.
- Implicit narrowing. `int_in` and `int_at_least` stay the only way to give a value a range that its computation does not already prove.
- Relational facts. `a - b` after `if a > b` is not known to be positive, and `x - x` is not known to be `0`.
- Loop analysis. A `var` has the range of its type everywhere, so there is no fixpoint and no widening.
- Mutable lists. `append` and `put` return values.

---

## Compatibility

The [Rollout Plan](lingua1.md#rollout-plan) calls a change breaking, and requires `lingua2`, when it rejects a program `lingua1` accepts or accepts one it rejects, "including changes to prelude signatures" and "bound adoption". Read by the letter:

| Change | Class | Why |
|---|---|---|
| [Exact ranges](#exact-ranges) in adoption and elimination | `lingua2` | Accepts programs that are `L023` today |
| Compile-time `L040`, and `L076` for a divisor range of `{0}` | `lingua2` | Rejects a program whose faulting line no example reaches |
| `L082` | `lingua2` | Rejects accepted programs |
| `L083` | `lingua2` | Rejects accepted programs. lingua1.md said that `next = next` typechecks |
| New prelude names | `lingua2` | A program that declares `min` becomes `L017`, and one that binds `bytes` becomes `L013` |
| [Loop idioms](#loop-idioms) | `lingua1` | Already legal. A documentation and `euler/` change |
| Dropping an overflow check that ranges prove unnecessary | `lingua1` | No observable change |
| Ranges in the `.tir` dump | `lingua1` | A dump, not the language |

`lingua1` has not shipped a release, and its Rollout Plan uses that to put later prelude names into the initial prelude. The maintainers decided to do the same here: every change in this table goes into `lingua1`, before its first release. The Class column records what each change would be after that release.

---

## Key Decisions

**A range beside the type, not a tighter type.** The direct change is to let `+` synthesize `Int in 2 through 20`. It rejects programs that check today, because lingua1 compares types for identity in several places:

| Program accepted today | With tighter types |
|---|---|
| `var x = 1 + 1`, then `set x += 1` | `x` is `Int in 2 through 2`; the `set` is `L023` |
| `[a + 1, b + 2]` with `a`, `b` in different bounds | element types differ; `L020` |
| `let xs = [a + b]`, passed as `List<Int at least 0>` | `List` is invariant; `L020` |
| `[10, 20, 30][1 + 1] or fail "..."` | the index is proven, the type is `Int` and not `Result`; `L020` |

So the type an expression synthesizes stays exactly what lingua1 says, and a range travels with it. Rules that *produce* a type read the type. Rules that *accept or reject* read the range. Rejected: tighter types plus a join rule for lists, match arms, and `var`. That is a second lattice operation in four places, and it still breaks `List` invariance. Touches: [Elimination and introduction](lingua1.md#elimination-and-introduction), [Arithmetic](lingua1.md#arithmetic).

**An unannotated `let` keeps its range. An annotation or a `var` resets it.** `let total = a + b` binds once, so the range of `a + b` holds at every use. `let total: Int = a + b` has range `Int`, because the author wrote `Int`. A `var` changes, so its range is its type's. This makes an annotation the way to say "do not reason from this value", which is what `tests/e2e/overflow_add.lf` already writes with `let top: Int = 9223372036854775807`. Rejected: carrying the range through annotations. A guard on a deliberately wide value would be reported as dead. Touches: [`if`, bindings, loops](lingua1.md#if-bindings-loops).

**No flow-sensitive narrowing on `if`.** After `if n >= 1`, `n` keeps its declared range. Three reasons. Narrowing would make an expression legal because of a condition somewhere above it, and Lingua reports a mismatch against a type someone wrote. It would add a second spelling of `int_at_least(n, 1) or return ...`, which names the checked value. And the `euler/` loops that test a value test a `var`, where narrowing needs invalidation at every `set` and so the dataflow this design avoids. Rejected for now, not forever: the range beside the type is where it would go, and [Open Questions](#open-questions) records the shape. Touches: nothing.

**Guaranteed faults reuse `L040` and `L076`.** `L076` already covers both a literal `0` divisor at compile time and a fault at run time, so `L040` follows it: one code per condition, two times of detection. The compile-time form uses the ordinary diagnostic shape, not the `fault` header. Rejected: a new code for "always overflows". `--explain L040` would then describe half of the condition. Touches: [Implementation integer and overflow](lingua1.md#implementation-integer-and-overflow), [Diagnostics](lingua1.md#diagnostics).

**A dead branch is `L082`, and only when statements are dead.** An always-true `if` with no `else` and nothing dead after it is redundant, not dead, and is legal. A condition made only of constants is configuration, such as `if debug_level > 1`, and is exempt. Rejected: folding this into `L018`. `L018` depends on control flow alone, and its fix is to delete the statement; the usual fix for `L082` is to correct the condition or the bound.

**Diagnose the vacuous `set`; add no loop form.** The dummy sum exists because a loop with no exit condition is not in the language, and `L030` was meant to stop a loop that forgets to advance. A `set state = Again` inside `while state is Again` advances nothing. `L083` rejects it. Two idioms already cover the loops that wrote it, so neither `loop ... end` nor `while cond` is added: either one would be an open loop with no rail, which is what `while name is Variant` was chosen over. Rejected: `L083` alone in `lingua1` as a warning. Lingua has no warnings. Touches: [`while` definite assignment](lingua1.md#if-bindings-loops).

**Lists stay values; the compiler reuses the buffer.** `append` and `put` are pure functions on lists. When a `var` updates itself, `set xs = append(xs, e)`, and no other name can see its buffer, the update happens in place. The rule is local to one function and one hidden word, or the reference count that a release block already has, so there is no ownership in the type system. Rejected: `set xs[i] = e`, a new statement whose meaning is the same `put` with an implicit fault. Rejected: a mutable `Buffer<T>`, which needs a uniqueness rule to stay pure. Rejected: reference counts in debug builds, which put a header on every block for this one case. Touches: [Lists, indexing, `length`, `join`](lingua1.md#lists-indexing-length-join), [Memory](build.md#memory).

---

## Proposed Design

### Exact ranges

`synth(e)` returns a type `T`, unchanged from lingua1. When `T` is an integer type it also returns a range `R(e)`, and `R(e)` is always contained in `range(T)`.

| Expression | `R(e)` |
|---|---|
| integer literal, unary `-` of one, a `const`, a folded `comptime` | the singleton `{v}` |
| a name bound by an unannotated `let` | the range of its initializer |
| a name bound by an annotated `let`, a `var`, a parameter, a pattern | `range(T)` |
| a call of a user function, a field, a list element, `or return`, `or fail`, a `match` expression | `range(T)` |
| a `for i in low until high` binder | [below](#for-binder) |
| `+ - * / %`, unary `-` | [below](#operators) |
| `min`, `max`, `abs` | [below](#min-max-and-abs) |
| `length(xs)` | `0 through INT_MAX` |

Two rules read `R` instead of `range(T)`:

- **Elimination** to `Int` or to an anonymous bound `Anonymous(B)` succeeds when `R(e)` is contained in `B`. The expression may be a name.
- **Adoption** of a nominal type or a bound succeeds when `e` is an adoption form and `R(e)` is contained in the target. The adoption forms gain binary `-` and unary `-` of any operand, `min`, and `abs`. A name is still not an adoption form, so `let c = a + b` followed by `return c` as `Cents` is still `L023`. `int_in` and `int_at_least` still need equal ranges.

These rules produce a type, so they keep reading `T` as lingua1 defines it: the type of an unannotated `var` or `let`, the element type of a list literal, match-arm join, the type arguments of `join` and the other list functions, and whether indexing a list literal gives `T`, a `Result`, or `L024`.

**No regression.** The type of every expression is unchanged, and `R(e)` is contained in the range lingua1 uses for the same expression. Every containment lingua1 proves is therefore still proven. The only programs that these two rules treat differently are ones that are `L023` today.

#### Operators

`A = [La, Ua]` and `B = [Lb, Ub]` are the operand ranges. Each rule computes an interval over the mathematical integers. The checker uses `i128`, which holds every product of two `i64`s. The interval is then **clipped** to `INT_MIN through INT_MAX`: a result outside that faults with `L040`, so no value that survives the operation is lost. If the clipped interval is empty, the operation is a [guaranteed fault](#guaranteed-faults).

| Operation | Interval before clipping |
|---|---|
| `A + B` | `La + Lb` through `Ua + Ub` |
| `A - B` | `La - Ub` through `Ua - Lb` |
| `A * B` | the least through the greatest of `La*Lb`, `La*Ub`, `Ua*Lb`, `Ua*Ub` |
| `-A` | `-Ua` through `-La` |
| `A / B` | split `B` into its part below `0` and its part above `0`, dropping `0`; the least through the greatest quotient, truncated toward zero, of an endpoint of `A` and an endpoint of a non-empty part |
| `A % B` | below |

`+`, `-`, `*`, unary `-`, and `/` are exact when nothing is clipped: both ends are results of some pair of operands. After clipping they are sound but can be loose: with a 5-bit integer, `{15} * [-2, 15]` clips to `-16 through 15`, and the only products that fit are `-15`, `0`, and `15`.

For `%`, first drop `0` from `B`. Let `m` be the least and `M` the greatest magnitude left in `B`. Take the first row that applies:

| Condition | Result |
|---|---|
| `B` is `{k}` and `La / k` and `Ua / k` truncate to the same `q` | `La - q*k` through `Ua - q*k` |
| every value in `A` has magnitude below `m` | `A` |
| otherwise | from `max(La, -(M - 1))` if `La < 0`, else `0`; through `min(Ua, M - 1)` if `Ua > 0`, else `0` |

The last row is sound and can be loose: `{15} % [14, 15]` is `0 through 14`, although the only results are `0` and `1`.

| Example | Operands | lingua1 static range | Exact range |
|---|---|---|---|
| `a + b` | `1..10`, `1..10` | `Int at least 0` | `2 through 20` |
| `a - b` | `1..10`, `1..10` | `Int` | `-9 through 9` |
| `100 - p` | `{100}`, `1..100` | `Int` | `0 through 99` |
| `c - d` | `Cents`, `Cents` | `Int` | `-INT_MAX through INT_MAX` |
| `a * b` | `-3..4`, `-5..2` | `Int` | `-20 through 15` |
| `a / b` | `1..100`, `2..5` | `0 through 100` | `0 through 50` |
| `a / b` | `10..20`, `-2..2` | `Int` | `-20 through 20` |
| `n % 100` | `0..7`, `{100}` | `0 through 99` | `0 through 7` |
| `x % d` | `Int`, `-7..7` | `Int` | `-6 through 6` |

#### `for` binder

For `for i in low until high`, `i` has the type lingua1 gives it. Its range starts at the lower end of `R(low)` and stops one below the upper end of `R(high)`:

```text
R(i) = lower(R(low)) through upper(R(high)) - 1
```

The body runs only while `low <= i < high`, so both ends hold. If `upper(R(high)) <= lower(R(low))`, the interval is empty, the body never runs, and [`L082`](#dead-branches) applies. Where `L082` is exempt, the range is `range(T)`. With `n: Int in 1 through 50`, `for i in 0 until n` gives `i` the type `Int at least 0` and the range `0 through 49`.

#### `min`, `max`, and `abs`

```text
R(max(a, b)) = max(La, Lb) through max(Ua, Ub)
R(min(a, b)) = min(La, Lb) through min(Ua, Ub)
R(abs(n))    = L through U                  if L >= 0
               -U through -L                if U <= 0      (clipped)
               0 through max(-L, U)         otherwise      (clipped)
```

The type of `max` is unchanged. `min` follows it: if both lower bounds are above `INT_MIN`, the type is the bound with that range, computed from the operand types and literals as `max` does. Otherwise it is `Int`, and the upper bound survives only in the range. Source cannot spell a bound that starts at `INT_MIN`, so no such type is printed. `abs` has type `Int at least 0`.

#### Judgments

`Γ ⊢ e ⇒ T [R]` reads "`e` synthesizes `T` with range `R`". There are no type variables, and information still flows one way at a time.

```text
Γ ⊢ e1 ⇒ T1 [A]    Γ ⊢ e2 ⇒ T2 [B]    R = clip(A op B) ≠ ∅
Γ ⊢ e1 op e2 ⇒ lingua1(op, T1, T2) [R]

Γ ⊢ e ⇒ T [R]    let x = e
Γ, x : T [R]

Γ ⊢ e ⇐ T        let x : T = e      or  var x (: T) = e
Γ, x : T [range(T)]

Γ ⊢ e ⇒ S [R]    R ⊆ B
Γ ⊢ e ⇐ Anonymous(B)                      elimination

Γ ⊢ e ⇒ S [R]    R ⊆ range(T)    e is an adoption form
Γ ⊢ e ⇐ T                                 adoption
```

### Guaranteed faults

If every pair of operand values faults, the operation is a diagnostic at compile time:

- **`L040`** when the clipped interval of `+`, `-`, `*`, `/`, unary `-`, or `abs` is empty, and for `%` when the dividend is `{INT_MIN}` and `-1` is the only divisor other than `0`. The span is the operator expression. For `set x += e` it is `e`, where the run-time fault points.
- **`L076`** when the divisor range is `{0}`. That is a literal `0`, and a `const` or a `let` that is `0`. The span is the divisor.

An expression with a guaranteed fault has no range, and the expressions around it report nothing more. The check applies wherever the checker sees the expression, whether or not the line is reachable. In a comptime root the static check runs first, so the root is not also evaluated.

An operation that only *may* overflow is unchanged: it is legal, and it faults when it does. Reporting it would reject `sum + price`.

```lingua
fn next_id() -> Int
  pure
  example "after the last"
    -> 0
  end

  let last = 9223372036854775807
  return last + 1
end fn next_id
```

```text
L040: `+` always overflows: the result is 9223372036854775808
  --> ids.lf:8:10
   |
 8 |   return last + 1
   |          ^^^^^^^^
```

When the result is not one value, the summary gives the interval: `the result is 9223372036854775808 through 9223372036854775817`. For `%` it gives the quotient, since `INT_MIN % -1` itself would fit. With `let last: Int = 9223372036854775807` the range of `last` is `Int`, the check passes, and the example faults as it does today.

### Dead branches

A comparison is **decided** when the operand ranges give it one answer:

| Condition | Always true | Always false |
|---|---|---|
| `a < b` | `Ua < Lb` | `La >= Ub` |
| `a <= b` | `Ua <= Lb` | `La > Ub` |
| `a == b` | both are the same singleton | the ranges are disjoint |
| `a > b`, `a >= b` | as `b < a`, `b <= a` | as `b < a`, `b <= a` |
| `a != b` | `a == b` is always false | `a == b` is always true |

**`L082`** is reported, at the condition, when a decided `if` leaves written statements that cannot run:

- the condition is always false (the `then` block is dead);
- the condition is always true and there is an `else`;
- the condition is always true, the `then` block diverges, and statements follow the `if` in its block.

It is also reported at the range of a `for ... until` whose body never runs.

It is not reported:

- when the condition or range mentions at least one `const` and no runtime name. A call of a user function or of a resource operation, outside `comptime`, counts as a runtime name;
- inside a macro's splice, where the same quoted `if` serves calls with different ranges, or when the whole condition is a splice;
- for `assert`, which has no branch;
- for `Bool` values. Only integer comparisons are decided.

The dead block is still checked, so its other errors are reported too.

```lingua
fn discount(percent: Int in 1 through 100) -> Int in 0 through 99
  pure
  example "ten off"
    percent: 10
    -> 90
  end

  if percent > 100
    return 0
  end
  return 100 - percent
end fn discount
```

```text
L082: `percent > 100` is always false, so this block never runs
  --> discount.lf:8:6
   |
 8 |   if percent > 100
   |      ^^^^^^^^^^^^^
   |
   = help: `percent` is 1 through 100; remove the block, or widen the type if the check is needed
```

Without the dead block the function checks: `100 - percent` is `0 through 99`. Without exact ranges that `return` is `L023`.

### The `while` rail

`L030` is unchanged. **`L083`** is new: a `set` that gives the variable of an enclosing `while` the value it already holds. It is reported at the `set`. In the body of `while name is Variant(...)`, the statement is vacuous when `name` is not yet assigned on any path from the top of the body to it, and it is one of:

| Loop | Vacuous `set` |
|---|---|
| any | `set name = name` |
| `while name is V`, `V` with no payload | `set name = V` |
| `while name is V(p)` | `set name = V(p)`, where `p` is the loop's own binding |

In each case `name` provably holds that value already. The check is the definite-assignment walk of `L030` with one more question per `set`. "Not yet assigned on any path" is stricter than `L030`'s "not assigned on some path", so the walk keeps both marks. A `set` after an earlier `set` is not diagnosed, because the variable may have changed. An earlier iteration of an inner loop counts as earlier.

`set state = Done` in one branch and `set state = step(state)` in another stay legal. `L083` is still not a termination proof: `set next = More(first)` can repeat forever, and fuel stops it.

```text
L083: `set state = Again` changes nothing: `state` is already `Again` here
  --> helpers.lf:78:7
   |
78 |       set state = Again
   |       ^^^^^^^^^^^^^^^^^
   |
   = help: carry the loop's progress in the variant, or use `for ... until` with an early `return`
```

`L082` and `L083` have `help:`.

### Loop idioms

Both are legal `lingua1` today. Between them they cover every open-ended loop in `euler/`.

**A bounded `for` with an early `return`,** when the problem has a bound. Lingua has no `break`, so the loop is its own function. It terminates by construction. `problem007` never needed an open loop, since the n-th prime is at most `n² + 1`:

```lingua
import is_prime from "helpers"

fn nth_prime(target: Int at least 1) -> Int
  pure
  example "first prime"
    target: 1
    -> 2
  end
  example "sixth prime"
    target: 6
    -> 13
  end

  var count: Int = 0
  for candidate in 2 until target * target + 2
    if is_prime(candidate)
      set count += 1
      if count == target
        return candidate
      end
    end
  end
  fail "the nth prime is at most n squared plus one"
end fn nth_prime
```

The trial division in `helpers.lf` becomes `for half in 1 until n` with `let factor = 2 * half + 1`, and returns when `factor * factor > n`.

**A variant that carries the state,** when there is no useful bound. The payload is what changes, so `L030` now demands the next state and not a token. `problem003`:

```lingua
type Trial
  rest: Int
  factor: Int
end type Trial

type Search
  Try(Trial)
  Largest(Int)
end type Search

fn largest_factor(n: Int at least 2) -> Int
  pure
  example "the problem's small case"
    n: 13195
    -> 29
  end
  example "a power of two"
    n: 8
    -> 2
  end

  var next: Search = Try(Trial(rest: n, factor: 2))
  while next is Try(t)
    if t.factor * t.factor > t.rest
      set next = Largest(t.rest)
    else
      if t.rest % t.factor == 0
        set next = Try(Trial(rest: t.rest / t.factor, factor: t.factor))
      else
        set next = Try(Trial(rest: t.rest, factor: t.factor + 1))
      end
    end
  end
  return match next
    Largest(p) -> p
    Try(t) -> t.rest
  end
end fn largest_factor
```

Cost: each step allocates the product and the variant, 32 bytes here, and the native heap never frees. A million steps are 32 MB. Prefer the `for` where a bound exists.

### Prelude additions

| Name | Signature | Effect | Behavior |
|---|---|---|---|
| `min` | `(a: Int, b: Int) -> Int` | `pure` | The smaller. Plus the [range rule](#min-max-and-abs) |
| `abs` | `(n: Int) -> Int at least 0` | `pure` | `abs(INT_MIN)` does not fit and is `L040`, at compile time if the range of `n` is `{INT_MIN}` |
| `contains` | `(text: Text, part: Text) -> Bool` | `pure` | Whether `part` occurs in `text`. An empty `part` is `true` |
| `starts_with` | `(text: Text, prefix: Text) -> Bool` | `pure` | An empty `prefix` is `true` |
| `ends_with` | `(text: Text, suffix: Text) -> Bool` | `pure` | An empty `suffix` is `true` |
| `replace` | `(text: Text, old: Text, new: Text) -> Text` | `pure` | Every non-overlapping `old`, found left to right, becomes `new`. The result is not searched again. An empty `old` is `L046`, at compile time for the literal `""` |
| `chars` | `(text: Text) -> List<Text>` | `pure` | One element per Unicode scalar. `chars("")` is `[]` |
| `bytes` | `(text: Text) -> List<Int in 0 through 255>` | `pure` | The UTF-8 bytes. `length(bytes(t))` is the byte length |
| `slice` | `(list: List<T>, low: Int, high: Int) -> Result<List<T>, BoundsError>` | `pure` | Elements `low` until `high`. `Err(OutOfRange)` unless `0 <= low <= high <= length(list)` |
| `reverse` | `(list: List<T>) -> List<T>` | `pure` | |
| `append` | `(list: List<T>, item: T) -> List<T>` | `pure` | `list` with `item` at the end |
| `put` | `(list: List<T>, index: Int, item: T) -> Result<List<T>, BoundsError>` | `pure` | `list` with element `index` replaced. `Err(OutOfRange)` if there is no such element |
| `repeat` | `(item: T, count: Int at least 0) -> List<T>` | `pure` | `count` copies of `item` |

**Named arguments.** The [positional-call rule](lingua1.md#key-decisions) applies to the signature, and `T` counts as equal to any type it could be instantiated with.

| Call | Rule |
|---|---|
| `abs(n)`, `chars(t)`, `bytes(t)`, `reverse(xs)` | one parameter, positional |
| `append(xs, e)` | positional is legal: `List<T>` is never `T` |
| `min`, `contains`, `starts_with`, `ends_with`, `replace` | every argument named |
| `slice` | `low:` and `high:` named; `list` may be positional |
| `put` | `index:` and `item:` named, because `T` may be `Int`; `list` may be positional |
| `repeat` | both named, because `T` may be an integer type |

**Element types.** `T` comes from the `list` argument, as it does for `join`, and `item` checks against it, so literals adopt. For `append([], e)` and `repeat`, `T` is the type `item` synthesizes. `put([], ...)`, `slice([], ...)`, and `reverse([])` are `L020`, as `join` of two `[]` is. `List` is invariant, so `bytes(t)` is not a `List<Int>`; its elements still eliminate to `Int`.

**Errors.** An index is a value the caller computes, so `slice` and `put` return `Result` as indexing does. Clamping, which Python does, hides the off-by-one that `BoundsError` reports. `count` is a bound and not a `Result`, because `max(a: 0, b: n)` states the intent in one expression. A result over the heap limit is `L047`, as for every allocation.

**Text units.** `chars` counts Unicode scalars, not grapheme clusters: `"é"` written as `e` and a combining accent is two elements. Text is not indexed directly, because a byte index and a scalar index are both `Int` and would be confused.

### In-place list updates

The value rule is simple: `append` and `put` return a new list, and no list ever changes. This section is a cost guarantee. No program can observe it except through time and memory.

A **self-update** is one of these statements, for a `var` named `xs`:

```text
set xs = append(xs, e)
set xs = put(xs, index: i, item: e) or fail "message"
set xs = put(xs, index: i, item: e) or return
set xs = put(xs, index: i, item: e) or return m
```

`list:` may be named. In a debug build the compiler keeps one hidden word per such `var`, its **capacity**. Zero means that the buffer may be shared. A release build and the interpreter count the references to each block, so there the word would say less than the count does: a buffer with one owner is written in place, and any other is copied. A buffer that the table below calls unshared always has one owner, so both make every in-place write that a debug build makes.

| Event | Effect on the capacity of `xs` |
|---|---|
| `var xs = ...`, or a `set xs` that is not a self-update | becomes `0` |
| `length(xs)`, `xs[i]`, the `list` argument of a self-update | none |
| any other read of `xs`: an argument, a `let`, a `return`, an element, `for x in xs` | becomes `0` |
| self-update with capacity `0` | copy to a new buffer, then update it; capacity is the size of the new buffer |
| `append` with `length == capacity` | copy to a buffer of `max(4, 2 * length)` elements |
| any other self-update | write in place |

`index` and `item` are evaluated before the capacity is read. An `item` that mentions `xs` therefore clears it first, and the update copies. Because every other read clears the word, nobody else holds a buffer that is written in place. `for x in xs` clears it too, so the loop runs over the list as it was on entry. The word is a run-time value, so branches need no analysis.

N appends to one `var` cost O(N) element copies and at most four times the final size in heap, counting the abandoned buffers. A `put` is O(1) after the first. Reading `xs` whole between two updates costs one O(N) copy each time in a debug build, and elsewhere only if what was read is still held.

### Runtime and LIR cost

Representations are in [Value representation](build.md#value-representation). `n` is the length of the text in bytes or of the list in elements.

| Function | Lowering | Allocation | Time |
|---|---|---|---|
| `min` | inline compare and move, as `max` | none | O(1) |
| `abs` | inline compare, then `neg` with the call's `L040` site. No compare if the range is non-negative, and no fault site if it excludes `INT_MIN` | none | O(1) |
| `contains` | `rt.contains(text, part)` | none | O(n·m), `m` the length of `part` |
| `starts_with`, `ends_with` | `rt.starts_with`, `rt.ends_with`, over `rt.bytes_eq` | none | O(m) |
| `replace` | `rt.replace(text, old, new, report)`; counts, then fills | one text | O(n·m) |
| `chars` | `rt.chars(text)`; counts lead bytes, then fills | the list, and 16 bytes per scalar | O(n) |
| `bytes` | `rt.bytes(text)` | 8 + 8n bytes | O(n) |
| `slice` | `rt.slice(list, low, high)` | the list, and the 16-byte `Result` | O(high - low) |
| `reverse` | `rt.reverse(list)` | 8 + 8n bytes | O(n) |
| `append` | `rt.append(list, item)` | 8 + 8(n+1) bytes | O(n) |
| `append`, self-update | debug: inline length test and store; `rt.grow(list, capacity)` on the slow path. Release: `rt.append`, which grows a list with one owner in place | amortized 8 bytes per element | amortized O(1) |
| `put` | `rt.put(list, i, item)` | the list, and the 16-byte `Result` | O(n) |
| `put`, self-update | inline bounds test, then, in debug, `rt.grow` when the capacity is `0` and an inline store; in release, `rt.own` and `rt.swap`. The `Result` is never built: an out-of-range index branches to the `or` arm | none after the first | O(1) |
| `repeat` | `rt.repeat(item, count)` | 8 + 8·count bytes | O(count) |

Matching bytes is correct for `contains`, `replace`, `starts_with`, and `ends_with`, because a valid UTF-8 sequence never occurs inside another one at a different alignment. No new `Inst` is needed.

**Dropped overflow checks.** When the interval of `+`, `-`, or `*` fits in `Int` before clipping, lowering may emit the unchecked `bin` instead of `chk`, and the operation needs no fault site. `/` and `%` keep `chk`: LIR has no unchecked signed division.

**Interpreter.** It charges fuel per expression as today, and a runtime routine is one call. It charges the heap for each block at its native size while the block is live. A self-update moves the list out of its slot, so its `Rc` is unique unless something else holds it. An `append` that finds it full charges it for `max(4, 2 * length)` elements. A `put` builds its `Ok`, which is charged 16 bytes and freed at once.

### Stage dumps

The range must be visible, as every pass result is. `.tir` prints `(range lo hi)` after the type of an integer expression, and after the name of a `let` or a `for` binder, where the range is narrower than that of the type. An integer literal is its own range, which is not printed again. `.lir` shows a dropped check as `bin` in place of `chk`. `.ast` does not change.

### Diagnostics

Two new codes, the next free ones after `L079`:

| Code | Meaning |
|---|---|
| `L082` | Statements that never run, because integer ranges decide an `if` condition or empty a `for` range. `help:` gives the range that decided it |
| `L083` | `set` in a `while` body gives the scrutinee the value it already holds. `help:` names the two loop idioms |

Three rows widen. `L040`: "Compile-time if every value in the operand ranges overflows, otherwise a fault". `L076`: "Compile-time if the divisor's range is `{0}`". `L046`: "`split` on an empty separator, or `replace` of an empty `old`". The run-time header has one text for each code, so `L046` says the same: `fault L046: split on an empty separator, or replace of an empty old`.

`L023` prints the range when it is narrower than the type: ``implicit narrowing from `Int` (-9 through 9) to `Int in 0 through 5` ``.

### Worked examples

These use the additions, and check as written.

**`problem008`: a window is a `slice`.** The inner loop no longer computes an index, and the bounds failure is reported once per window.

```lingua
fn best_window(digits: List<Int>, window: Int at least 1) -> Int
  pure
  example "four adjacent digits"
    digits: [1, 2, 9, 9, 8, 9, 0, 3]
    window: 4
    -> 5832
  end

  var best: Int = 0
  for start in 0 until length(digits) - window + 1
    let run = slice(digits, low: start, high: start + window) or fail "window runs past the digits"
    var product: Int = 1
    for digit in run
      set product = product * digit
    end
    set best = max(a: best, b: product)
  end
  return best
end fn best_window
```

**`problem010`: the sieve.** The trial-division version tests every number below 2 000 000.

```lingua
fn sum_primes_below(limit: Int) -> Int
  pure
  example "below ten"
    limit: 10
    -> 17
  end
  example "below two"
    limit: 2
    -> 0
  end

  var total: Int = 0
  var composite = repeat(item: false, count: max(a: 0, b: limit))
  for n in 2 until limit
    let crossed = composite[n] or fail "n is below limit"
    if crossed == false
      set total += n
      for k in n until (limit - 1) / n + 1
        set composite = put(composite, index: n * k, item: true) or fail "n * k is below limit"
      end
    end
  end
  return total
end fn sum_primes_below
```

`composite[n]` and the self-update leave the capacity alone, so at most the first `put` copies. `k` starts at `n` and stops at the last multiple below `limit`, so `n * k` cannot overflow. For `limit = 2 000 000` the flags take 16 MB, twice, plus 16 bytes for each `Ok` that `composite[n]` builds: about 64 MB of debug heap. A release build keeps one copy of the flags.

**Collecting a list.** `join(left: found, right: [n])` in a loop copies the list each time. This does not:

```lingua
fn multiples(step: Int in 1 through 100, limit: Int in 0 through 1000) -> List<Int>
  pure
  example "threes below ten"
    step: 3
    limit: 10
    -> [3, 6, 9]
  end

  var found: List<Int> = []
  for n in 1 until limit
    if n % step == 0
      set found = append(found, n)
    end
  end
  return found
end fn multiples
```

---

## Alternatives Considered

Each decision above names what it rejected. Three cut across them.

**Refinement types.** A solver would prove `composite[n]` in range and `a - b` positive under `a > b`. It would also make acceptance depend on a search, and a failed proof has no short diagnostic. An interval has two numbers, and `L023` can print both.

**A `break` statement.** It would let the bounded `for` stay inside a larger function. It also adds a third way for a path to leave a block, to `L012`, `L018`, and `L030`. Returning from a small function does the same with the rules that exist.

**`sieve`-shaped bulk operations.** A `fill(list, from, step, value)` makes one algorithm fast. `put` with buffer reuse makes every indexed update fast.

---

## Proposed amendments to lingua1.md

Each lands with its step in the [Implementation Plan](#implementation-plan). Items 1 and 2, the range sentences of item 3, and the literal-index sentence of item 4 landed with step 3. Item 5, the rows of item 7 for the scalar and text functions, the `L046` row of item 8, and `min` and `abs` everywhere landed with step 7. Item 6 and the `L040` and `L076` rows of item 8 landed with step 4. The `L083` parts of items 3 and 8, and item 9, landed with step 6. The five list functions of items 4 and 7 landed with step 8. The self-update cost guarantee of item 4 landed with step 9. The `L082` part of item 8 landed with step 5.

1. **Arithmetic and Subtype judgment summary.** Keep the type tables. Add `R(e)`, the operator table, and the judgments above. Replace "lingua1 does not compute a tighter upper bound than `INT_MAX` for `+` and `*`".
2. **Elimination and introduction.** Elimination reads `R(e)`. Add binary `-`, unary `-`, `min`, and `abs` to the adoption forms and to the `L023` help.
3. **`if`, bindings, loops.** An unannotated `let` keeps its range. Add the `for` binder range. Replace the sentence that says `next = next` typechecks with `L083`.
4. **Lists, indexing, `length`, `join`.** State that the literal-index rule reads types, so "there is no constant propagation through `let`" stays true for it. Add `slice`, `reverse`, `append`, `put`, `repeat`, and the self-update cost guarantee.
5. **`max`.** Add `min` and `abs` beside it.
6. **Implementation integer and overflow.** Add compile-time `L040`, and `L076` for the divisor range `{0}`.
7. **Prelude.** Add the thirteen rows above.
8. **Diagnostics.** Add `L082` and `L083`, with `help:`, to the catalog and to the `help:` lists in Goals, Key Decisions, and Diagnostics. Widen `L040`, `L046`, and `L076`.
9. **Risks.** The `while`-assignment row: a `set` must change the value, and fuel is still the backstop.
10. **Rollout Plan.** Say which version these belong to.

[type-system.md](type-system.md) says that `-` always gives `Int` and that `+` gives `Int at least 0`. It got a sentence on ranges with step 3. [build.md](build.md#runtime) needs the new routines and the capacity word.

---

## Open Questions

**Flow-sensitive narrowing.** If real programs show repeated `int_at_least` calls on values an `if` already tested, the rule that fits is: inside a branch, a comparison refines `R(x)` when `x` is an immutable name; the type of `x` does not change; and a refinement holds after the `if` when the other branch diverges. It needs no invalidation, because a `var` is never refined.

**The `const` exemption in `L082`.** It treats every all-constant condition as configuration, so `if page_cap > 200` with a wrong constant is silent. The stricter rule would reject a program each time a constant is changed.

**Text building.** `chars` and `slice` take text apart. Joining a `List<Text>` still means repeated interpolation, which is O(N²). A `concat(parts: List<Text>) -> Text` over the existing `rt.text_concat` is the likely answer and is left out because no `euler/` program needs it.

---

## Implementation Plan

Each step is one issue and one PR, test first. Steps 1 and 2 are `lingua1` and can start now. The rest are `lingua1` too, by the decision in [Compatibility](#compatibility).

1. **Loop idioms in `euler/`.** Rewrite the `Loop` loops with the two [idioms](#loop-idioms) and delete `type Loop`. The existing examples and `tests/euler.rs` are the tests.
2. **Range arithmetic, no language change.** Done in #193. The interval functions in `src/check/types.rs`, tested by brute force over a small integer width: every surviving result is inside the interval, and the interval is inside the lingua1 one. Carry the range on TIR, print it in `.tir`, and drop proven overflow checks in lowering. The range functions of `min` and `abs` came with step 7, which added the names.
3. **Ranges decide acceptance.** Done in #194. Elimination and adoption read the range, and the `L023` text prints it. Accepting and rejecting tests per operator, plus one accepting test for each row of the table in [Key Decisions](#key-decisions), which guards the no-regression rule.
4. **Guaranteed faults.** Done in #195. Compile-time `L040` and the wider `L076`. The `tests/e2e` fixtures that overflow or divide by zero on purpose annotate their operands as `Int`, so they must still build unchanged. `L040` has two shapes, so its catalog paragraph covers both.
5. **`L082`.** Done in #196. A test per row of the decided-condition table, per reported case, and per exemption.
6. **`L083`.** Done in #197. After step 1, since it rejects `type Loop`. A test per vacuous form, and one for a `set` that follows another.
7. **Scalar and text functions.** Done in #198. `min`, `abs`, `contains`, `starts_with`, `ends_with`, `replace`, `chars`, and `bytes`: binder, checker, interpreter, runtime routine, and an end-to-end parity fixture each, with multi-byte text.
8. **List functions.** Done in #199. `slice`, `reverse`, `append`, `put`, and `repeat`, always copying. Parity fixtures.
9. **In-place updates.** Done in #200. The capacity word in debug lowering, and the reference count in release and in the interpreter. Tests alias the list before an update through each kind of read in the [table](#in-place-list-updates), and a test bounds the heap that N appends use. `problem008` and `problem010` are the versions above.

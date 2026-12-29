# End-to-end cases

`tests/e2e.rs` builds every `tests/e2e/*.lf` with the real `lingua build`, runs `./lingua-out` with no arguments, and compares the result against files beside the case:

| File | Holds | When missing |
|---|---|---|
| `NAME.stderr` | exact stderr bytes (`log` output, then any exception or fault report) | empty |
| `NAME.stdout` | exact stdout bytes, from `stdio.write_stdout` | empty |
| `NAME.stdin` | the bytes the program can read. wasm32 has no `stdio`, so its tests skip a case that has one | `/dev/null` |
| `NAME.exit` | the exit code | `0` |
| `NAME.tir` | exact `lingua tir` output | test fails |
| `NAME.lir` | exact `lingua lir` output | test fails |
| `NAME.amd64.asm` | exact `lingua asm` output | test fails |

Each case builds in a fresh `target/tmp/e2e/NAME/`. The binaries are linux/amd64. On any other host, run `make e2e`, which uses Docker.

The three dump goldens are checked by `stage_dumps_match_goldens` in `tests/build_cli.rs`, not by `tests/e2e.rs`. The dumps are text, so that test runs on every host. They show changes to typed IR, lowering, and instruction selection as diffs in review. After an intended change, regenerate them and read the diff before committing it:

```sh
LINGUA_BLESS=1 cargo test --test build_cli
```

Every case goes through the real checker and the native backend. The expected outputs were worked out by hand from `docs/lingua1.md` and `docs/build.md`.

## Single-file cases

`NAME.lf` is one module with a file-level `main`. It is built as `lingua build tests/e2e/NAME.lf`, so the source root is `tests/e2e/` and the link set is that file alone. No single-file case imports anything.

## Multi-module cases: `NAME.lf/` directories

A helper module can't sit next to the cases. The harness treats every `*.lf` in this directory as a case, and a helper has no `main` (`L074`). A helper with its own `main` doesn't work either, because importing it puts two `main`s in the link set (also `L074`). A `lib/` subdirectory is ruled out too, because an import can't reach outside the source root (`L016`).

So a multi-module case is a **directory** named `NAME.lf/`:

```text
tests/e2e/order_total.lf/     <- the case; the harness passes this path to `lingua build`
  lingua.toml                 <- version = "lingua1"; makes this directory the source root
  main.lf                     <- the only `main` in the package
  money.lf, order.lf          <- helper modules, imported by key ("money", "order")
tests/e2e/order_total.stderr  <- expected output, beside the directory as usual
```

The harness's `.lf` extension filter also matches directories. `lingua build DIR` links every module directly in the source root, and `DIR` has to be that root. The `lingua.toml` inside makes it the root even if a `lingua.toml` is later added further up the tree. The package has exactly one `main`. Expected files use the directory's stem (`order_total.stderr`).

Caveat: anything that lists `tests/e2e/*.lf` and expects files, such as `lingua check tests/e2e` or a glob in another test, will also see these directories. If that becomes a problem, change the harness to skip helpers instead (for example, skip `*.lf` files that have no `fn main`).

## Report shapes these cases assume

The exception and fault blocks follow `lingua1.md` § Value errors and exceptions, using these rules:

- The path is the module's file name relative to the source root (`overflow_add.lf`), not the absolute path the harness passes on the command line.
- The gutter is two columns wide, as in the spec's ` 1 |` and `12 |` examples. Every faulting line is below 100.
- The carets cover: the `assert` or `fail` keyword (as in the spec example); the `or fail` keywords; the whole binary expression for `L040` and `L076` (`top + one`), or the unary expression (`-bottom`); the whole `split(...)` call for `L046`; and the function header line, `fn` through the return type, for `L077`.
- Faults print the full span block (header, `-->`, source line, carets), the same as exceptions.

## Cases

| Case | Covers |
|---|---|
| `hello` | minimal `main`, one `log` |
| `logs` | empty line, escapes, non-ASCII text |
| `int_arith` | `+ - *`, precedence, parentheses, left associativity, unary minus |
| `int_div_rem` | `/` truncates toward zero, `%` takes the dividend's sign, the identity, one `* / %` level |
| `int_holes` | text holes with zero, negative, `INT_MAX`, `INT_MIN`, literals, `{{ }}` |
| `overflow_add` | `L040` on `+`, output before the fault |
| `overflow_sub` | `L040` on `-` |
| `overflow_mul` | `L040` on `*` (`-2^63` fits, `2^63` faults) |
| `overflow_neg` | `L040` on unary minus of `INT_MIN` |
| `overflow_abs` | `L040` on `abs` of `INT_MIN` |
| `div_zero` | `L076` on `/` |
| `rem_zero` | `L076` on `%` |
| `div_int_min` | `INT_MIN / -1` is `L040` |
| `rem_int_min` | `INT_MIN % -1` is `L040` |
| `factorial_overflow` | `L040` inside a recursive function (21!) |
| `deep_recursion` | `L077` stack overflow at the function header from a non-tail recursion (`1 + depth(n - 1)`) |
| `tail_recursion` | self tail calls 100000000 deep reuse the frame, in order and with named arguments out of order |
| `mutual_recursion` | mutual tail calls 100000000 deep (`is_even`/`is_odd`), into a function with more parameters (`down`/`step`), and with named arguments out of order (`tally`/`add`/`again`), replace the frame |
| `split_empty_separator` | runtime `L046` from `split` with an empty separator held in a variable |
| `assert_fail` | passing `assert`, then a failing one: exception block, exit 1 |
| `assert_in_helper` | exception raised in a helper (whose example expects it), reported at the helper's line |
| `fail_stmt` | `fail` inside an `if` |
| `or_fail` | `or fail` on `Ok` continues, on `Err` aborts |
| `or_fail_ok` | `or fail` on `int_at_least` and a checked index that both succeed |
| `bool_compare` | `< > <= >= == !=` on `Int`, `Text`, and `Bool`; a `Bool`-returning helper |
| `if_else_nested` | nested `if`/`else`, `if` without `else`, all return paths |
| `while_countdown` | `while x is Variant(p)` with `set` on every path; a loop that runs zero times |
| `while_collatz` | `while` with `+=`, `%`, `/`, and nested `if` (27 takes 111 steps) |
| `while_zero_payload` | `while x is Warmup` (zero payload), then a payload loop |
| `for_list` | `for` over list variables, a literal list, and an empty list; `+=` |
| `for_range` | `until` ranges: literal, variable, empty, reversed, negative high, bounds fixed on entry |
| `fizzbuzz` | FizzBuzz 1 to 15 |
| `primes` | primes below 50, with nested loops and an early `return` from a `for` |
| `factorial` | recursion, 0! through 5! and 20! |
| `fibonacci` | doubly recursive fib, iterative fib(90) close to `INT_MAX` |
| `nominal_text` | `type CustomerId = Text`, literal adoption, `CustomerId(...)` wrap, `==` against a literal, elimination to `Text` |
| `nominal_int` | `Cents` and `Quantity` bounded nominals, `*` adoption, `+=` adoption, `Cents - Cents` is `Int`, named same-type args |
| `records` | products, named and reordered constructor args, nested field access, positional construction with distinct field types |
| `sum_no_payload` | zero-payload sum, exhaustive expression match |
| `sum_payload` | payload variants (`Int` and product), statement match where every arm returns |
| `arm_join` | match-arm join: a flexible `0` adopts `Cents`; all-literal arms synthesize `Int` and `Text` |
| `match_open` | `Int` and `Text` scrutinees with literal patterns (including `-1`) and `_` |
| `match_dispatch` | six variants and eight integers, enough for release to search: arms out of order, two or three arms for one variant with payload patterns, integers on both sides of the listed ones, `INT_MAX`, a binding for the rest |
| `list_patterns` | `[]`, `[x]`, `["cmd", x]`, `[a, b]`, `_`; matching on `split` results |
| `result_match` | user error sum, `Ok`/`Err` match, payload error |
| `or_return` | bare `or return` across calls; `log` in a pure function shows it short-circuits |
| `or_return_mapped` | `or return Err(...)` mapping `BoundsError`; `or return nothing` exits `main` cleanly |
| `int_in_text` | `int_in` on text: range ends, leading zeros, `-0`, empty, spaces, `+`, junk, beyond `Int` |
| `int_at_least` | `int_at_least` on `Int` values including `INT_MIN`/`INT_MAX`, adoption into `Cents` under bare `or return` |
| `bounded_types` | elimination to wider bounds, `/` and `%` bound synthesis, a loop index as a static list-literal index |
| `arg_order` | named arguments written out of order evaluate in source order (user functions, constructors, `max`, `split`, `join`); an out-of-order `L040` faults before the later argument logs |
| `many_args` | eight arguments, in order and reversed; tail calls 300000 deep between functions of two, four, and five parameters, with `Text` some of them do not take, and between two and eight; a sum that lives across calls |
| `max_bound` | `max` restoring `Cents` (either argument order), named args in any order, extremes |
| `min_bound` | `min` with a literal cap adopting a bounded nominal, named args in any order, extremes |
| `abs` | `abs` of a difference adopting a bound, both signs, `0`, `INT_MIN + 1`, an operand that is never negative |
| `list_basics` | literals, a trailing comma, a multi-line list, `length`, `join` (with `[]` on either side), `List<List<Int>>` |
| `list_index` | static literal index, checked index returning `Ok`/`Err` (negative, past the end, `INT_MAX`, empty list) |
| `text_trim_lower` | `trim` removes only space/tab/LF/CR (not U+00A0); `lower` is ASCII-only |
| `split_cases` | every `split` example from the prelude table, plus leading and trailing separators and reordered named args |
| `split_multichar` | multi-scalar separators, no match, non-ASCII separator |
| `contains` | `contains` with multi-byte text, a shared lead byte, an empty `part`, reordered named args |
| `starts_ends_with` | `starts_with` and `ends_with`, the same way, with a prefix longer than the text |
| `replace` | growing, shrinking, and deleting matches, overlapping candidates, no match, multi-byte text |
| `replace_empty` | runtime `L046` from `replace` with an empty `old` held in a variable |
| `chars` | one to four byte scalars, a combining accent, empty text |
| `bytes` | the UTF-8 bytes of the same, and a byte adopting `Int in 0 through 255` |
| `slice` | every bound from before the list to past it, crossed and extreme bounds, an empty list, reordered named args, the source unchanged |
| `reverse` | counted and plain elements, one element, an empty list, reversed twice |
| `append` | a list kept from before each step, two appends to one list, `[]` on the left, a literal adopting the element type, nested lists |
| `put` | each index and both sides of the range, an empty list, an element put back over itself and over another, reordered named args |
| `in_place` | a list aliased by each kind of read before it updates itself with `append` and `put`, `or return` with the list out of range, lists of lists and of records, an update of an empty list |
| `repeat` | a shared text, a shared list, `0` and a clamped negative count, reordered named args |
| `text_equality` | `==`/`!=` on text, case sensitivity, no Unicode normalization |
| `process_fields` | `main(process: Process)`: `os`, `arch`, no `args`, `program` base name, `thread.name`, `pid`, `thread.id`, `parallelism` |
| `exit_zero` | `main` returns 0 from `Int in 0 through 255` |
| `exit_seven` | `main` returns a nominal `ExitCode`, tail called from a helper: exit 7 |
| `exit_max` | `main(process: Process)` returns 255 |
| `exit_exception` | an exception in a `main` that returns an integer still exits 1 |
| `stdio_sum` | `sum.lf` from `docs/runtime-resources.md`: `read_line` in a `while`, a U+000D before a newline, a last line with no newline, and `write_stdout` |
| `fs_files` | `fs.read_text` and `fs.write_text`: a missing file, one written, trimmed in place, and read back, with paths and texts built at run time. wasm32 has no files, so its tests skip it |
| `stdio_reads` | a line that is not UTF-8, a blank line, `read_all`, then the end of input |
| `main_param_name` | the `Process` parameter can have any name |
| `comptime_const` | file-level consts folded at check time and emitted as literals (`Int`, `Text`, `List<Int>`, a record, a `Result`), an inner `const`, a `comptime` call, a `comptime` bound. `comptime_const.expanded` is the `lingua expand` golden: each fold as a literal, checked by `tests/providers_cli.rs` |
| `splice` | macros (functions that return `Expr`) spliced into `main` with `comptime`: a statement splice (`assert`), an expression splice (`twice`), and a quoted `for` spliced twice, whose binder is fresh beside the caller's `i`. An argument is the caller's AST (`d - i`), not its value. The failing spliced `assert` reports at the `comptime` call site. `splice.expanded` is the `lingua expand` golden, checked by `tests/providers_cli.rs` |
| `layout` | comments, blank lines, multi-line calls with trailing commas, an example on `main`, `//` inside a string |
| `arena` | scalar-returning functions that allocate temporary `Text`, `List`, and `Result` values, one with a self tail call and one that tail calls another function, called while `main` holds heap values that must survive; functions that return heap values |
| `unboxed` | what a release build keeps out of the heap: matches on a checked index with payload patterns and interleaved `Ok`/`Err` arms (negative and past the end), a `while` state only read locally and one passed to a call, and texts of two, three, and four parts |
| `order_total` | **package**: end-state corpus `money.lf` (the `percent` primitive, `next_pow2`, `page_cap`, `Batch`) and `order.lf` (with its package example), imported by `main.lf`; order totals, `percent` rounding, `parse_discount` |
| `geometry` | **package**: three modules, transitive imports, importing a sum also binds its constructors |
| `generated_types` | **package**: a generative `type OrderRow` and a `provide`d `Point`, both built by `record_from_columns`, constructed (with named args out of order), read field by field, and logged from `main.lf`. The spec's `Promo` sum (`sum_from_variants`) and `Offer` record (`record_from_fields`, fields typed `Int`, `Cents` from `money.lf`, `Int in 1 through 100`, and `Promo`): `Offer`s with each `Promo` constructor are built in `main.lf`, matched exhaustively, and logged. `provided/shapes.lf` is their checked-in cache: a build reuses it and writes nothing into the repository, and the harness ignores the `provided/` directory inside the case |
| `config` | **package**: imported nominal types and error sum, bare `or return` across modules, `Host(...)` wrap, `int_in` adopting `Port` |

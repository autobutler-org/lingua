//! The example runner through `check`, and interpreter parity with the native binary.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::check::{Diagnostic, Error, Options, check, link};
use crate::tir::prelude;

static NEXT: AtomicUsize = AtomicUsize::new(0);

// A fresh source root holding `files`
fn package(files: &[(&str, &str)]) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("lingua-eval-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    dir
}

fn diagnostics_of(files: &[(&str, &str)]) -> Vec<Diagnostic> {
    match check(&[package(files)], &Options::default()) {
        Ok(_) => Vec::new(),
        Err(Error::Diagnostics(d)) => d,
        Err(Error::Usage(u)) => panic!("usage error: {u}"),
    }
}

fn diagnostics(source: &str) -> Vec<Diagnostic> {
    diagnostics_of(&[("m.lf", source)])
}

fn codes(source: &str) -> Vec<&'static str> {
    diagnostics(source).iter().map(|d| d.code).collect()
}

fn summaries(source: &str) -> Vec<String> {
    diagnostics(source)
        .iter()
        .map(|d| format!("{}: {}", d.code, d.summary))
        .collect()
}

const CUPS: &str = "fn cups(n: Int) -> Int
  pure
  example \"two cups\"
    n: 2
    -> 1000
  end

  return n * 250
end fn cups
";

#[test]
fn a_value_mismatch_is_l043_at_the_arrow() {
    let d = diagnostics(CUPS);
    assert_eq!(d.len(), 1);
    assert_eq!(
        d[0].to_string(),
        "L043: example \"two cups\" expected 1000 got 500
  --> m.lf:5:5
   |
 5 |     -> 1000
   |     ^^^^^^^
"
    );
    assert_eq!(codes(&CUPS.replace("-> 1000", "-> 500")), [""; 0]);
}

#[test]
fn every_example_runs_after_an_earlier_one_fails() {
    let source = CUPS.replace(
        "  end\n",
        "  end\n  example \"three cups\"\n    n: 3\n    -> 1\n  end\n  example \"one cup\"\n    n: 1\n    -> 250\n  end\n",
    );
    assert_eq!(
        summaries(&source),
        [
            "L043: example \"two cups\" expected 1000 got 500",
            "L043: example \"three cups\" expected 1 got 750",
        ]
    );
}

const SHAPES: &str = "type Shape
  Dot
  Box(Int)
end type Shape

type Pair
  name: Text
  shapes: List<Shape>
end type Pair

fn make(n: Int) -> Result<Pair, Shape>
  pure
  example \"renders\"
    n: 1
    -> EXPECTED
  end

  return Ok(Pair(\"a\\\"{{\", [Dot, Box(n)]))
end fn make
";

#[test]
fn structural_equality_walks_records_lists_and_variants() {
    let with = |expected: &str| SHAPES.replace("EXPECTED", expected);
    assert_eq!(
        codes(&with("Ok(Pair(\"a\\\"{{\", [Dot, Box(1)]))")),
        [""; 0]
    );
    assert_eq!(
        summaries(&with("Ok(Pair(\"b\", [Dot]))")),
        [
            "L043: example \"renders\" expected Ok(Pair(\"b\", [Dot])) got Ok(Pair(\"a\\\"{{\", [Dot, Box(1)]))"
        ]
    );
    assert_eq!(
        summaries(&with("Err(Box(1))")),
        ["L043: example \"renders\" expected Err(Box(1)) got Ok(Pair(\"a\\\"{{\", [Dot, Box(1)]))"]
    );
}

fn helps(source: &str) -> Vec<Option<String>> {
    diagnostics(source).into_iter().map(|d| d.help).collect()
}

#[test]
fn a_compound_mismatch_names_the_first_differing_path_in_help() {
    let with = |expected: &str| SHAPES.replace("EXPECTED", expected);
    assert_eq!(
        helps(&with("Ok(Pair(\"b\", [Dot, Box(1)]))")),
        [Some(
            "at Ok.name: expected \"b\", got \"a\\\"{{\"".to_owned()
        )]
    );
    assert_eq!(
        helps(&with("Ok(Pair(\"a\\\"{{\", [Dot]))")),
        [Some("at Ok.shapes length: expected 1, got 2".to_owned())]
    );
    assert_eq!(
        helps(&with("Ok(Pair(\"a\\\"{{\", [Dot, Dot]))")),
        [Some("at Ok.shapes[1]: expected Dot, got Box(1)".to_owned())]
    );
    assert_eq!(
        helps(&with("Ok(Pair(\"a\\\"{{\", [Dot, Box(2)]))")),
        [Some("at Ok.shapes[1].Box: expected 2, got 1".to_owned())]
    );
    // Different variants at the top have no path to name
    assert_eq!(helps(&with("Err(Box(1))")), [None]);
    // A top-level list
    let list = "fn two(n: Int) -> List<Int>\n  pure\n  example \"two\"\n    n: 1\n    -> EXPECTED\n  end\n\n  return [n, n + 1]\nend fn two\n";
    assert_eq!(
        helps(&list.replace("EXPECTED", "[1]")),
        [Some("length: expected 1, got 2".to_owned())]
    );
    assert_eq!(
        helps(&list.replace("EXPECTED", "[1, 3]")),
        [Some("at [1]: expected 3, got 2".to_owned())]
    );
    // A scalar mismatch stays byte-identical: no help line
    assert_eq!(helps(CUPS), [None]);
}

#[test]
fn exception_arrows_match_the_message_exactly() {
    let source = "fn half(n: Int) -> Int
  pure
  example \"even\"
    n: 4
    -> 2
  end
  example \"odd is a bug\"
    n: 3
    -> exception \"n must be even\"
  end
  example \"wrong message\"
    n: 3
    -> exception \"nope\"
  end
  example \"no exception\"
    n: 4
    -> exception \"n must be even\"
  end
  example \"unexpected\"
    n: 5
    -> 2
  end

  assert n % 2 == 0, \"n must be even\"
  return n / 2
end fn half
";
    assert_eq!(
        summaries(source),
        [
            "L059: example \"wrong message\" expected exception \"nope\" got exception \"n must be even\"",
            "L059: example \"no exception\" expected exception \"n must be even\" got 2",
            "L057: example \"unexpected\" expected a value but raised exception \"n must be even\" at m.lf:24:3",
        ]
    );
}

#[test]
fn fail_and_or_fail_raise_exceptions() {
    let source = "fn pick(n: Int) -> Int
  pure
  example \"fails\"
    n: 0
    -> exception \"zero\"
  end
  example \"or fails\"
    n: 500
    -> exception \"not a percent\"
  end
  example \"passes\"
    n: 7
    -> 7
  end

  if n == 0
    fail \"zero\"
  end
  let p = int_in(n, 1 through 100) or fail \"not a percent\"
  return p
end fn pick
";
    assert_eq!(codes(source), [""; 0]);
}

// `src` with one function `f(n: Int) -> Int` returning `body`, and an example binding `n`
fn faulting(input: &str, body: &str) -> String {
    format!(
        "fn f(n: Int) -> Int\n  pure\n  example \"faults\"\n    n: {input}\n    -> 0\n  end\n\n{body}\nend fn f\n"
    )
}

#[test]
fn faults_render_through_the_shared_report() {
    let cases = [
        ("9223372036854775807", "  return n + 1", "L040", (8, 10, 15)),
        ("0", "  return 10 / n", "L076", (8, 10, 16)),
        (
            "-1",
            "  return (0 - 9223372036854775807 - 1) % n",
            "L040",
            (8, 10, 43),
        ),
        (
            "0",
            "  let sep: Text = \"\"\n  return length(split(text: \"a\", separator: sep)) + n",
            "L046",
            (9, 17, 49),
        ),
        (
            "0",
            "  let old: Text = \"\"\n  return length(chars(replace(text: \"a\", old: old, new: \"b\"))) + n",
            "L046",
            (9, 23, 61),
        ),
        (
            "-9223372036854775807 - 1",
            "  return abs(n)",
            "L040",
            (8, 10, 16),
        ),
    ];
    for (input, body, code, (line, start, end)) in cases {
        let source = faulting(input, body);
        let d = diagnostics(&source);
        assert_eq!(d.len(), 1, "{d:?}");
        let span = crate::ast::Span {
            start: crate::lex::Location {
                line,
                column: start,
            },
            end: crate::lex::Location { line, column: end },
        };
        assert_eq!(
            d[0].to_string(),
            crate::report::fault(code, "m.lf", &source, Some(span)),
            "{source}"
        );
    }
}

#[test]
fn a_loop_that_never_ends_runs_out_of_fuel() {
    let source = "type Step
  More(Int)
  Done
end type Step

fn spin(n: Int) -> Int
  pure
  example \"never ends\"
    n: 1
    -> 1
  end

  var next: Step = More(n)
  while next is More(_)
    set next = More(n)
  end
  return n
end fn spin
";
    let d = diagnostics(source);
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].code, "L042");
    assert!(
        d[0].to_string()
            .starts_with("fault L042: fuel exceeded (100_000 steps)\n  --> m.lf:"),
        "{}",
        d[0]
    );
}

#[test]
fn the_heap_is_capped_per_example() {
    let source = "fn grow(n: Int) -> Int
  pure
  example \"small\"
    n: 3
    -> 8
  end
  example \"doubles past the heap\"
    n: 40
    -> 0
  end

  var xs: List<Int> = [1]
  for i in 0 until n
    set xs = join(left: xs, right: xs)
  end
  return length(xs)
end fn grow
";
    assert_eq!(
        summaries(source),
        ["L047: example \"doubles past the heap\" exceeded the 64 MiB heap limit"]
    );
}

#[test]
fn a_repeat_past_the_heap_is_refused_before_it_is_built() {
    for count in ["10000000", "9223372036854775807"] {
        let source = faulting(
            count,
            "  return length(repeat(item: 0, count: max(a: 0, b: n)))",
        );
        assert_eq!(
            summaries(&source),
            ["L047: example \"faults\" exceeded the 64 MiB heap limit"]
        );
    }
}

// 400 lists of 256 KiB, 100 MiB in all
const CHURN: &str = "fn churn(n: Int) -> Int
  pure
  example \"discards every list\"
    n: 400
    -> 32768
  end

  var xs: List<Int> = [1]
  for i in 0 until 14
    set xs = join(left: xs, right: xs)
  end
  var last: List<Int> = []
  for i in 0 until n
    set last = join(left: xs, right: xs)
  end
  return length(last)
end fn churn
";

// The trace of a run of `source`, and the bytes `function` allocated and held at most
fn heap_of(source: &str, function: &str) -> (String, usize, usize) {
    let program = crate::check::link_source("m", source).expect("the program checks");
    let config = super::RunConfig {
        trace: true,
        ..run_config(&[])
    };
    let (text, exit) = super::run(&program, &config);
    assert_eq!(exit, 0, "{text}");
    let row = text.lines().find(|l| l.ends_with(function)).unwrap();
    let cells: Vec<usize> = row
        .split_whitespace()
        .filter_map(|cell| cell.parse().ok())
        .collect();
    let [_, _, _, alloc, peak] = cells[..] else {
        panic!("{row}");
    };
    (text, alloc, peak)
}

#[test]
fn self_updates_reuse_the_buffer() {
    let heap = |body: &str| {
        let source =
            format!("fn main() -> Nothing\n  pure\n\n{body}  return nothing\nend fn main\n");
        heap_of(&source, "m.main")
    };
    // Doubling: at most four times the final 80 kB, and 16 bytes for each `Ok`
    let (text, alloc, _) = heap(
        "  var xs: List<Int> = []
  for i in 0 until 10000
    set xs = append(xs, i)
  end
",
    );
    assert!(alloc <= 4 * 80_000, "{text}");
    let (text, alloc, _) = heap(
        "  var xs = repeat(item: 0, count: 10000)
  for i in 0 until 10000
    set xs = put(xs, index: i, item: length(xs)) or fail \"inside\"
  end
",
    );
    assert!(alloc <= 3 * 80_000 + 16 * 10_000, "{text}");
}

#[test]
fn discarded_lists_do_not_count_toward_the_heap() {
    assert_eq!(summaries(CHURN), [""; 0]);

    let source = format!(
        "{CHURN}
fn main() -> Nothing
  pure

  log(\"{{churn(400)}}\")
  return nothing
end fn main
"
    );
    let (text, alloc, peak) = heap_of(&source, "m.churn");
    assert!(alloc > 80 << 20, "{text}");
    assert!(peak < 1 << 20, "{text}");
}

#[test]
fn retained_lists_count_toward_the_heap() {
    let source = CHURN
        .replace("var last: List<Int>", "var last: List<List<Int>>")
        .replace(
            "set last = join(left: xs, right: xs)",
            "set last = join(left: last, right: [join(left: xs, right: xs)])",
        );
    assert_eq!(
        summaries(&source),
        ["L047: example \"discards every list\" exceeded the 64 MiB heap limit"]
    );
}

#[test]
fn the_last_reference_releases_what_it_was_charged() {
    let source = "type Tree
  Leaf(Text)
  Node(List<Tree>)
end type Tree

type Pair
  left: Tree
  right: Tree
end type Pair

fn build(n: Int) -> Pair
  pure
  example \"one\"
    n: 1
    -> Pair(left: Node([Leaf(\"n is 1\"), Leaf(\"n is 1\")]), right: Leaf(\"n is 1\"))
  end

  let leaf = Leaf(\"n is {n}\")
  return Pair(left: Node([leaf, leaf]), right: leaf)
end fn build

fn main() -> Nothing
  pure

  log(\"{length([build(1), build(2)])}\")
  return nothing
end fn main
";
    let program = crate::check::link_source("m", source).expect("the program checks");
    let mut machine = super::Machine::new(
        &program.symbols,
        &program.modules,
        &std::collections::HashSet::new(),
    );
    let id = |name: &str| {
        let i = program.symbols.iter().position(|s| s.name == name);
        super::SymbolId::try_from(i.unwrap()).unwrap()
    };
    let pair = machine
        .call(id("build"), vec![super::Value::Int(1)])
        .unwrap();
    // The text \"n is 1\", `Leaf`, the list of two, `Node`, and the record
    assert_eq!(machine.live(), 16 + 16 + 24 + 16 + 16);
    let copy = pair.clone();
    assert_eq!(machine.live(), 88);
    drop(pair);
    assert_eq!(machine.live(), 88);
    // A value that outlives its run releases that run's bytes, not the next one's
    machine.reset(super::FUEL);
    let second = machine
        .call(id("build"), vec![super::Value::Int(1)])
        .unwrap();
    drop(copy);
    assert_eq!(machine.live(), 88);
    drop(second);
    assert_eq!(machine.live(), 0);
}

#[test]
fn clock_scripts_pop_in_order_and_run_out_with_l041() {
    let source = "fn stamped(customer: Text) -> Int
  reads clock
  example \"fixed now\"
    clock: [1700000000, 5]
    customer: \"c1\"
    -> 1700000004
  end
  example \"empty script\"
    clock: [1]
    customer: \"c1\"
    -> 0
  end

  let first = clock.now()
  return first + clock.now() - 1
end fn stamped
";
    let d = diagnostics(source);
    assert_eq!(
        d.iter()
            .map(|d| format!("{}: {}", d.code, d.summary))
            .collect::<Vec<_>>(),
        ["L041: example \"empty script\" ran out of script for `clock`"]
    );
    assert_eq!(d[0].span.unwrap().start.line, 15);
}

#[test]
fn resource_scripts_wrap_ok_and_keep_err() {
    let source = "type DbError
  Unavailable
end type DbError

resource db
  fn fetch(key: Text) -> Result<Int, DbError>
    reads
end resource db

fn total(key: Text) -> Result<Int, DbError>
  reads db
  example \"two rows\"
    db: [2, 3]
    key: \"k\"
    -> Ok(5)
  end
  example \"down\"
    db: [2, Err(Unavailable)]
    key: \"k\"
    -> Err(Unavailable)
  end
  example \"short\"
    db: [2]
    key: \"k\"
    -> Ok(2)
  end

  let a = db.fetch(key) or return
  let b = db.fetch(key) or return
  return Ok(a + b)
end fn total
";
    assert_eq!(
        summaries(source),
        ["L041: example \"short\" ran out of script for `db`"]
    );
}

#[test]
fn a_module_with_errors_skips_its_examples() {
    let bad = format!(
        "{CUPS}\nfn bad() -> Int\n  pure\n  example \"x\"\n    -> 1\n  end\n\n  return \"x\"\nend fn bad\n"
    );
    assert_eq!(codes(&bad), ["L020"]);
    let codes_of = |files: &[(&str, &str)]| -> Vec<&'static str> {
        diagnostics_of(files).iter().map(|d| d.code).collect()
    };
    // Other modules still run theirs
    assert_eq!(
        codes_of(&[("a.lf", &bad), ("b.lf", CUPS)]),
        ["L020", "L043"]
    );
    // ...unless they import a module with errors
    let importer = format!("import cups from \"a\"\n\n{CUPS}").replace("fn cups", "fn mugs");
    let importer = importer.replace("end fn cups", "end fn mugs");
    assert_eq!(codes_of(&[("a.lf", &bad), ("b.lf", &importer)]), ["L020"]);
}

#[test]
fn examples_call_across_modules_and_log_is_discarded() {
    let money = "type Cents = Int at least 0\n\nfn double(c: Cents) -> Cents\n  pure\n  example \"two\"\n    c: 1\n    -> 2\n  end\n\n  log(\"doubling {c}\")\n  return c + c\nend fn double\n";
    let order = "import Cents, double from \"money\"\n\nfn quad(c: Cents) -> Cents\n  pure\n  example \"four\"\n    c: 2\n    -> 8\n  end\n\n  return double(double(c))\nend fn quad\n";
    assert_eq!(
        diagnostics_of(&[("money.lf", money), ("order.lf", order)]),
        [] as [Diagnostic; 0]
    );
}

#[test]
fn percent_is_the_allowlisted_primitive() {
    let corpus = |name: &str| {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/corpus")
                .join(name),
        )
        .unwrap()
    };
    let money = corpus("money.lf");
    assert_eq!(
        diagnostics_of(&[("money.lf", &money)]),
        [] as [Diagnostic; 0]
    );
    let wrong = money.replace("-> 120", "-> 121");
    assert_eq!(
        diagnostics_of(&[("money.lf", &wrong)])
            .iter()
            .map(|d| d.code)
            .collect::<Vec<_>>(),
        ["L043"]
    );
}

// Runs each e2e fixture's `main` on the interpreter with enough fuel to finish, and compares
// the logs and the report with what the native binary is expected to print (docs/build.md,
// Testing, Parity).
#[test]
fn the_interpreter_matches_the_e2e_fixtures() {
    // Native-only behavior: `L077`. The tail calls have a test of their own, less deep. `run_main`
    // has no files; tests/build_stdio.rs compares `lingua run` with the binary on them.
    const NATIVE_ONLY: [&str; 4] = [
        "deep_recursion",
        "tail_recursion",
        "mutual_recursion",
        "fs_files",
    ];
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e");
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "lf"))
        .collect();
    cases.sort();
    let mut checked = 0;
    let mut problems = Vec::new();
    for case in &cases {
        let name = case.file_stem().unwrap().to_str().unwrap();
        // `run_main` has an empty stdin; tests/run_cli.rs runs the cases that read one
        if NATIVE_ONLY.contains(&name) || case.with_extension("stdin").exists() {
            continue;
        }
        let program = match link(std::slice::from_ref(case), &Options::default()) {
            Ok(program) => program,
            Err(err) => {
                problems.push(format!("{name}: does not check: {err:?}"));
                continue;
            }
        };
        let Some(stderr) = super::run_main(&program, 50_000_000) else {
            continue; // `main` takes a `Process`
        };
        let want = std::fs::read_to_string(case.with_extension("stderr")).unwrap_or_default();
        if stderr != want {
            problems.push(format!("{name}:\nwant {want:?}\ngot  {stderr:?}"));
        }
        checked += 1;
    }
    assert!(checked > 40, "only {checked} fixtures ran");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn main_fuel_names_the_budget_it_was_given() {
    let source = "type Loop
  Go(Int)
end type Loop

fn main() -> Nothing
  pure

  var state: Loop = Go(1)
  while state is Go(_)
    set state = Go(1)
  end
  return nothing
end fn main
";
    let program = crate::check::link_source("spin", source).expect("spin checks");
    let text = super::run_main(&program, 1_000).expect("spin runs");
    assert!(
        text.contains("fault L042: fuel exceeded (1_000 steps)\n"),
        "{text}"
    );
    assert!(text.contains("a built binary has no fuel cap"), "{text}");
    assert!(!text.contains("100_000"), "{text}");
}

#[test]
fn unbounded_recursion_stops_at_the_depth_limit() {
    let source = "fn down(n: Int) -> Int
  pure
  example \"forever\"
    n: 1
    -> 0
  end

  return down(n) + 1
end fn down
";
    assert_eq!(
        summaries(source),
        ["L047: example \"forever\" exceeded the call depth limit of 10000"]
    );
}

const DOUBLE: &str = "fn double(n: Int) -> Int
  pure
  example \"two\"
    n: 2
    -> 4
  end

  return n + n
end fn double

";

// What `main` writes with no step cap, and its exit status
fn run_uncapped(source: &str) -> (String, u8) {
    let program = crate::check::link_source("m", source).expect("the program checks");
    super::run(&program, &run_config(&[]))
}

// The two tail-call fixtures, 1000000 calls deep instead of 100000000, on a test thread's
// 2 MiB stack
#[test]
fn tail_calls_a_million_deep_do_not_nest() {
    for (source, want) in [
        (
            include_str!("../../tests/e2e/tail_recursion.lf"),
            include_str!("../../tests/e2e/tail_recursion.stderr"),
        ),
        (
            include_str!("../../tests/e2e/mutual_recursion.lf"),
            include_str!("../../tests/e2e/mutual_recursion.stderr"),
        ),
    ] {
        let shallow = |text: &str| {
            text.replace("100000000", "1000000")
                .replace("100000001", "1000001")
        };
        assert_eq!(run_uncapped(&shallow(source)), (shallow(want), 0));
    }
}

#[test]
fn a_tail_call_evaluates_every_argument_before_it_replaces_the_frame() {
    let source = "fn swap(a: Int, b: Int, n: Int) -> Text
  pure
  example \"e\"
    a: 1
    b: 2
    n: 0
    -> \"1 2\"
  end

  if n == 0
    return \"{a} {b}\"
  end
  return swap(a: b, b: a, n: n - 1)
end fn swap

fn shout(n: Int) -> Int
  pure
  example \"e\"
    n: 1
    -> 1
  end

  log(\"arg {n}\")
  return n
end fn shout

fn wide(a: Int, b: Int, c: Int) -> Text
  pure
  example \"e\"
    a: 100
    b: 0
    c: 0
    -> \"101\"
  end

  let sum = a + b + c
  for i in 0 until 3
    if i == 1
      return narrow(sum + i)
    end
  end
  return \"never\"
end fn wide

fn narrow(n: Int) -> Text
  pure
  example \"e\"
    n: 101
    -> \"101\"
  end

  if n > 100
    return \"{n}\"
  end
  return wide(c: shout(n), a: shout(n + 1), b: n)
end fn narrow

fn main() -> Nothing
  pure

  log(swap(a: 1, b: 2, n: 3))
  log(narrow(20))
  return nothing
end fn main
";
    // `wide`'s arguments are out of order, so they run in source order through a `Let`
    let want = "2 1\narg 20\narg 21\narg 62\narg 63\n188\n";
    assert_eq!(run_uncapped(source), (want.to_owned(), 0));
}

#[test]
fn calls_nest_ten_thousand_deep() {
    let source = |n: u32| {
        format!(
            "fn depth(n: Int) -> Int
  pure
  example \"e\"
    n: 1
    -> 1
  end

  if n == 0
    return 0
  end
  return 1 + depth(n - 1)
end fn depth

fn main() -> Nothing
  pure

  log(\"{{depth({n})}}\")
  return nothing
end fn main
"
        )
    };
    // `main` and `depth(9998)` through `depth(0)`
    assert_eq!(run_uncapped(&source(9998)), ("9998\n".to_owned(), 0));
    let (text, exit) = run_uncapped(&source(9999));
    assert!(text.starts_with("Depth("), "{text}");
    assert_eq!(exit, 1);
}

// Steps are charged before a node does anything, one by one, whatever the machine batches
#[test]
fn fuel_runs_out_at_the_same_step() {
    let source = "fn add(a: Int, b: Int) -> Int
  pure
  example \"e\"
    a: 1
    b: 2
    -> 3
  end

  return a + b
end fn add

fn main() -> Nothing
  pure

  let x = add(a: 1, b: 2)
  for i in 0 until 2
    log(\"{x * i}\")
  end
  return nothing
end fn main
";
    let program = crate::check::link_source("m", source).expect("the program checks");
    let stops: Vec<String> = (1..100)
        .map(|fuel| super::run_main(&program, fuel).expect("main has no parameters"))
        .take_while(|text| text.contains("L042"))
        .map(|text| {
            let logs = text.lines().take_while(|l| !l.starts_with("fault")).count();
            let at = text.lines().find_map(|l| l.split_once("m.lf:"));
            format!("{logs}@{}", at.map_or("", |(_, at)| at))
        })
        .collect();
    // Logs written, then where it stopped, for each budget from 1
    let want = "0@15:11 0@15:18 0@15:24 0@15:24 0@9:10 0@9:10 0@9:14 0@9:14 \
        0@16:12 0@16:20 0@16:20 0@17:5 0@17:9 0@17:11 0@17:11 0@17:15 \
        1@17:15 1@17:15 1@17:5 1@17:9 1@17:11 1@17:11 1@17:15 2@17:15 2@17:15 2@19:10";
    assert_eq!(stops.join(" "), want);
}

#[test]
fn deep_values_and_long_sums_do_not_nest_on_the_stack() {
    let source = "type Chain
  Stop
  Link(Chain)
end type Chain

fn build(n: Int) -> Chain
  pure
  example \"a mismatch renders\"
    n: 9000
    -> Stop
  end

  var c: Chain = Stop
  for i in 0 until n
    set c = Link(c)
  end
  return c
end fn build
";
    let got = summaries(source);
    let want = format!(
        "L043: example \"a mismatch renders\" expected Stop got {}Stop{}",
        "Link(".repeat(9000),
        ")".repeat(9000)
    );
    assert_eq!(got, [want]);

    let chain = |leaf: super::Value| {
        (0..1_000_000).fold(leaf, |v, _| {
            super::Value::Variant(prelude::OK, Some([v].into_iter().collect()))
        })
    };
    assert_eq!(chain(super::Value::Int(1)), chain(super::Value::Int(1)));
    assert_ne!(chain(super::Value::Int(1)), chain(super::Value::Int(2)));

    let sum = format!(
        "fn main() -> Nothing\n  pure\n\n  log(\"{{{}}}\")\n  return nothing\nend fn main\n",
        vec!["1"; 2000].join(" + ")
    );
    assert_eq!(run_uncapped(&sum), ("2000\n".to_owned(), 0));
}

#[test]
fn folded_consts_reach_function_examples() {
    let source = format!(
        "{DOUBLE}const four = double(2)

fn plus_four(n: Int) -> Int
  pure
  example \"one\"
    n: 1
    -> 5
  end

  const eight = double(four)
  return n + eight - four + comptime double(0)
end fn plus_four
"
    );
    assert_eq!(codes(&source), [""; 0]);
    assert_eq!(
        summaries(&source.replace("-> 5", "-> 6")),
        ["L043: example \"one\" expected 6 got 5"]
    );
}

#[test]
fn package_examples_run_after_function_examples() {
    let passing = format!(
        "{DOUBLE}example \"doubles\"
  const two = 2
  -> double(two) == 4
end

example \"fails\"
  fail \"boom\"
  -> exception \"boom\"
end
"
    );
    assert_eq!(codes(&passing), [""; 0]);
    let summaries_of = |example: &str| summaries(&format!("{DOUBLE}{example}"));
    assert_eq!(
        summaries_of("example \"false\"\n  -> double(2) == 5\nend\n"),
        ["L056: package example \"false\" evaluated to false: double(2) == 5"]
    );
    assert_eq!(
        summaries_of("example \"raises\"\n  fail \"boom\"\n  -> true\nend\n"),
        ["L057: example \"raises\" expected a value but raised exception \"boom\" at m.lf:12:3"]
    );
    assert_eq!(
        summaries_of("example \"quiet\"\n  -> exception \"boom\"\nend\n"),
        [
            "L059: package example \"quiet\" expected exception \"boom\" but finished without raising"
        ]
    );
    assert_eq!(
        summaries_of("example \"other\"\n  fail \"bang\"\n  -> exception \"boom\"\nend\n"),
        ["L059: example \"other\" expected exception \"boom\" got exception \"bang\""]
    );
}

#[test]
fn comptime_roots_fault_and_raise() {
    let spin = "type Step
  More(Int)
  Done
end type Step

fn spin(n: Int) -> Int
  pure
  example \"stops\"
    n: 0
    -> 0
  end

  var next: Step = More(n)
  if n == 0
    set next = Done
  end
  while next is More(_)
    set next = More(n)
  end
  return n
end fn spin

";
    assert_eq!(codes(&format!("{spin}const s = spin(1)\n")), ["L042"]);
    assert_eq!(
        codes(&format!("{spin}type T = Int in 1 through spin(1)\n")),
        ["L042"]
    );
    let raising = "fn picky(n: Int) -> Int
  pure
  example \"fine\"
    n: 1
    -> 1
  end

  assert n == 1, \"not one\"
  return n
end fn picky

const p = picky(2)
";
    assert_eq!(
        summaries(raising),
        ["L058: exception \"not one\" aborted the comptime evaluation of `p` at m.lf:8:3"]
    );
}

const SUBMITS: &str = "resource sink
  fn submit(name: Text) -> Nothing
    writes
end resource sink

fn build() -> Nothing
  writes sink
  example \"two\"
    sink: [nothing, nothing]
    -> nothing
  end

  for name in [\"debug\", \"release\"]
    sink.submit(name)
  end
  return nothing
end fn build
";

// Runs `build` in `source`, recording what its `submit` op receives
fn compile(source: &str) -> Result<Vec<super::Value>, Box<Diagnostic>> {
    let checked = crate::check::check_source("build", source).expect("the program checks");
    let id = |name: &str, op: bool| {
        let at = checked
            .symbols
            .iter()
            .position(|s| {
                s.name == name && op == matches!(s.kind, crate::tir::SymbolKind::ResourceOp { .. })
            })
            .unwrap_or_else(|| panic!("no `{name}`"));
        crate::tir::SymbolId::try_from(at).unwrap()
    };
    super::run_compile_program(
        &checked.symbols,
        &checked.modules,
        id("build", false),
        id("submit", true),
    )
}

#[test]
fn a_compile_program_records_each_submission_in_order() {
    assert_eq!(
        compile(SUBMITS),
        Ok(vec![
            super::Value::Text("debug".into()),
            super::Value::Text("release".into()),
        ])
    );
}

#[test]
fn a_compile_program_exception_is_its_diagnostic() {
    let source = SUBMITS
        .replace("    -> nothing", "    -> exception \"boom\"")
        .replace(
            "    sink.submit(name)",
            "    sink.submit(name)\n    fail \"boom\"",
        );
    let failed = compile(&source).expect_err("an exception");
    assert_eq!(
        format!("{}: {}", failed.code, failed.summary),
        "L058: exception \"boom\" aborted the comptime evaluation of `build` at build.lf:15:5"
    );
}

fn run_config(argv: &[&str]) -> super::RunConfig {
    super::RunConfig {
        argv: argv.iter().map(|&a| a.to_owned()).collect(),
        program_name: "prog.lf".to_owned(),
        fuel: None,
        live_clock: true,
        live_host: false,
        trace: false,
    }
}

#[test]
fn run_passes_a_process_built_from_the_config() {
    let source = "fn main(process: Process) -> Nothing
  pure

  log(\"{process.program} {length(process.args)} {process.os} {process.arch}\")
  for arg in process.args
    log(arg)
  end
  log(\"{process.thread.id} {process.thread.name}\")
  return nothing
end fn main
";
    let program = crate::check::link_source("prog", source).expect("prog checks");
    // `run_main` still runs only a parameterless `main`
    assert_eq!(super::run_main(&program, 1_000), None);
    let (text, exit) = super::run(&program, &run_config(&["-x", "y"]));
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    assert_eq!(text, format!("prog.lf 2 {os} {arch}\n-x\ny\n1 main\n"));
    assert_eq!(exit, 0);
}

#[test]
fn run_reads_the_live_clock_and_exits_one_on_a_fault() {
    let source = "fn main() -> Nothing
  reads clock

  let now = clock.now()
  log(\"{now / now}\")
  log(\"{now - now - now - now - 9223372036854775807}\")
  return nothing
end fn main
";
    let program = crate::check::link_source("clocked", source).expect("clocked checks");
    let (text, exit) = super::run(&program, &run_config(&[]));
    assert!(text.starts_with("1\nfault L040: "), "{text}");
    assert_eq!(exit, 1);
}

#[test]
fn run_fuel_names_its_flag() {
    let source = "type Loop
  Go(Int)
end type Loop

fn main() -> Nothing
  pure

  var state: Loop = Go(1)
  while state is Go(_)
    set state = Go(1)
  end
  return nothing
end fn main
";
    let program = crate::check::link_source("spin", source).expect("spin checks");
    let config = super::RunConfig {
        fuel: Some(10),
        ..run_config(&[])
    };
    let (text, exit) = super::run(&program, &config);
    assert!(
        text.starts_with("fault L042: fuel exceeded (10 steps)\n"),
        "{text}"
    );
    assert!(text.contains("`--fuel`"), "{text}");
    assert_eq!(exit, 1);
}

// `sum.lf`, the normative `stdio` program
fn sum() -> &'static str {
    let doc = include_str!("../../docs/runtime-resources.md");
    let (_, rest) = doc.split_once("#### A filter").unwrap();
    let (_, rest) = rest.split_once("```lingua\n").unwrap();
    rest.split_once("```").unwrap().0
}

// The examples of `sum.lf` run by `check` cover `read_line`, `write_stdout`, and a last line
// with no newline
#[test]
fn stdio_examples_run_on_a_model_of_the_host() {
    assert_eq!(summaries(sum()), [""; 0]);
    let wrong = sum().replace(r#"stdout: "7\n""#, r#"stdout: "8\n""#);
    assert_eq!(
        diagnostics(&wrong)[0].to_string(),
        r#"L043: example "prints the sum" expected "8\n" got "7\n"
  --> m.lf:48:5
   |
48 |     -> 0
   |     ^^^^
   |
   = help: at stdio.stdout: expected "8\n", got "7\n"
"#
    );
    // The arrow is compared first
    let both = wrong.replace("    -> 0\n", "    -> 1\n");
    assert_eq!(
        summaries(&both),
        ["L043: example \"prints the sum\" expected 1 got 0"]
    );
}

fn stdio_fn(effect: &str, ret: &str, example: &str, body: &str) -> String {
    format!(
        "fn f() -> {ret}
  {effect} stdio
  example \"e\"
{example}
  end

{body}
end fn f
"
    )
}

const SHOWN: &str = "
fn shown(line: StdinLine) -> Text
  pure
  example \"end\"
    line: EndOfInput
    -> \"end;\"
  end

  match line
    NextLine(text) -> return \"<{text}>;\"
    EndOfInput -> return \"end;\"
  end
end fn shown
";

#[test]
fn a_blank_line_is_not_the_end_of_input() {
    // Two lines, then everything after them, then a line
    for (stdin, expected) in [
        ("", "end;end;[]end;"),
        ("\\n", "<>;end;[]end;"),
        ("a", "<a>;end;[]end;"),
        ("a\\n", "<a>;end;[]end;"),
        ("\\n\\n", "<>;<>;[]end;"),
        ("a\\n\\nb\\n\\nc", "<a>;<>;[b\\n\\nc]end;"),
    ] {
        let source = stdio_fn(
            "reads",
            "Result<Text, IoError>",
            &format!("    stdio: \"{stdin}\"\n    -> Ok(\"{expected}\")"),
            "  let a = stdio.read_line() or return
  let b = stdio.read_line() or return
  let rest = stdio.read_all() or return
  let c = stdio.read_line() or return
  return Ok(\"{shown(a)}{shown(b)}[{rest}]{shown(c)}\")",
        );
        assert_eq!(summaries(&(source + SHOWN)), [""; 0], "{stdin:?}");
    }
}

#[test]
fn an_expected_exception_still_compares_the_output() {
    let source = |stdout: &str| {
        stdio_fn(
            "writes",
            "Result<Nothing, IoError>",
            &format!(
                "    stdio: StdioScript(stdin: \"\", stdout: \"{stdout}\")\n    -> exception \"stop\""
            ),
            "  stdio.write_stdout(\"a\") or return\n  stdio.write_stdout(\"b\") or return\n  fail \"stop\"",
        )
    };
    assert_eq!(summaries(&source("ab")), [""; 0]);
    assert_eq!(
        summaries(&source("a")),
        ["L043: example \"e\" expected \"a\" got \"ab\""]
    );
}

#[test]
fn stdio_output_counts_toward_the_heap() {
    let source = stdio_fn(
        "writes",
        "Result<Nothing, IoError>",
        "    stdio: StdioScript(stdin: \"\", stdout: \"\")\n    -> Ok(nothing)",
        "  var text: Text = \"0123456789abcdef\"
  for i in 0 until 20
    set text = \"{text}{text}\"
  end
  for i in 0 until 5
    stdio.write_stdout(text) or return
  end
  return Ok(nothing)",
    );
    assert_eq!(
        summaries(&source),
        ["L047: example \"e\" exceeded the 64 MiB heap limit"]
    );
}

#[test]
fn the_playground_shows_stdout_among_the_logs_and_has_no_stdin() {
    let source = "fn main() -> Int in 0 through 255
  writes stdio

  log(\"one\")
  stdio.write_stdout(\"two;\") or return 1
  stdio.write_stdout(\"three\\n\") or return 1
  log(\"four\")
  match stdio.read_line()
    Ok(EndOfInput) ->
      log(\"end\")
      return 0
    Ok(NextLine(_)) -> return 1
    Err(_) -> return 2
  end
end fn main
";
    let program = crate::check::link_source("m", source).expect("the program checks");
    assert_eq!(
        super::run_main(&program, 1_000).as_deref(),
        Some("one\ntwo;three\nfour\nend\n")
    );
}

// The design's `trim_file`
fn trim_file() -> String {
    let doc = include_str!("../../docs/runtime-resources.md");
    let (_, rest) = doc.split_once("```lingua\nfn trim_file").unwrap();
    format!("fn trim_file{}", rest.split_once("```").unwrap().0)
}

#[test]
fn fs_examples_run_on_a_model_of_the_host() {
    assert_eq!(summaries(&trim_file()), [""; 0]);
    let wrong = trim_file().replace(r#"text: "hi")"#, r#"text: "ho")"#);
    assert_eq!(
        diagnostics(&wrong)[0].to_string(),
        r#"L043: example "trims in place" expected "ho" got "hi" at path "a.txt"
  --> m.lf:9:5
   |
 9 |     -> Ok(nothing)
   |     ^^^^^^^^^^^^^^
   |
   = help: at fs.after["a.txt"]: expected "ho", got "hi"
"#
    );
    // The arrow is compared first
    let both = wrong.replacen("-> Ok(nothing)", "-> Err(PathNotFound(\"b\"))", 1);
    assert_eq!(
        summaries(&both),
        ["L043: example \"trims in place\" expected Err(PathNotFound(\"b\")) got Ok(nothing)"]
    );
}

fn fs_fn(before: &str, after: &str, expect: &str, body: &str) -> String {
    let files = |files: &str| {
        let files = files.split_whitespace().map(|file| {
            let (path, text) = file.split_once('=').unwrap();
            format!("TextFile(path: \"{path}\", text: \"{text}\")")
        });
        files.collect::<Vec<_>>().join(", ")
    };
    let (before, after) = (files(before), files(after));
    format!(
        "fn f() -> Result<Text, IoError>
  writes fs
  example \"e\"
    fs: FsScript(before: [{before}], after: [{after}])
    -> {expect}
  end

{body}
end fn f
"
    )
}

#[test]
fn files_compare_as_a_set_and_the_last_text_wins() {
    let write = "  fs.write_text(path: \"b\", text: \"2\") or return
  let a = fs.read_text(\"a\") or return
  fs.write_text(text: a, path: \"./a\") or return
  return fs.read_text(\"b\")";
    let run = |before, after| summaries(&fs_fn(before, after, "Ok(\"2\")", write));
    assert_eq!(run("a=0 a=1", "b=2 ./a=1 a=1"), [""; 0]);
    assert_eq!(run("a=0 a=1", "b=0 ./a=1 a=1 b=2"), [""; 0]);
    assert_eq!(
        run("a=1 c=3", "a=1 ./a=1 b=2"),
        ["L043: example \"e\" expected no file got \"3\" at path \"c\""]
    );
    assert_eq!(
        run("a=1", "a=1 ./a=1 b=2 d=4"),
        ["L043: example \"e\" expected \"4\" got no file at path \"d\""]
    );
    // After an expected exception too
    let fails = "  fs.write_text(path: \"a\", text: \"1\") or return\n  fail \"stop\"";
    let run = |after| summaries(&fs_fn("", after, "exception \"stop\"", fails));
    assert_eq!(run("a=1"), [""; 0]);
    assert_eq!(
        run(""),
        ["L043: example \"e\" expected no file got \"1\" at path \"a\""]
    );
}

#[test]
fn file_texts_count_toward_the_heap() {
    let body = "  var text: Text = \"0123456789abcdef\"
  for i in 0 until 20
    set text = \"{text}{text}\"
  end
  for i in 0 until 5
    fs.write_text(path: \"{i}\", text: \"{text}{i}\") or return
  end
  return Ok(\"\")";
    assert_eq!(
        summaries(&fs_fn("", "", "Ok(\"\")", body)),
        ["L047: example \"e\" exceeded the 64 MiB heap limit"]
    );
}

#[test]
fn the_playground_has_no_files() {
    let source = "fn main() -> Nothing
  writes fs

  match fs.write_text(path: \"a\", text: \"\")
    Err(AccessDenied(path)) -> log(\"write {path}\")
    Ok(_) -> log(\"ok\")
    Err(_) -> log(\"other\")
  end
  match fs.read_text(\"/etc/hosts\")
    Err(AccessDenied(path)) -> log(\"read {path}\")
    Ok(_) -> log(\"ok\")
    Err(_) -> log(\"other\")
  end
  return nothing
end fn main
";
    let program = crate::check::link_source("m", source).expect("the program checks");
    assert_eq!(
        super::run_main(&program, 1_000).as_deref(),
        Some("write a\nread /etc/hosts\n")
    );
}

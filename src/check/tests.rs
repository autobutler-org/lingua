//! One accepting and one rejecting program per diagnostic code the checker emits.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Diagnostic, Error, Options, check, compile_program, link, without_adapter};

static NEXT: AtomicUsize = AtomicUsize::new(0);

// A fresh source root holding `files`
fn package(files: &[(&str, &str)]) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("lingua-check-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    dir
}

fn diagnostics(result: Result<(), Error>) -> Vec<Diagnostic> {
    match result {
        Ok(()) => Vec::new(),
        Err(Error::Diagnostics(d)) => d,
        Err(Error::Usage(u)) => panic!("usage error: {u}"),
    }
}

// The codes from checking every module in a package
fn codes_of(files: &[(&str, &str)]) -> Vec<&'static str> {
    let root = package(files);
    let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    d.iter().map(|d| d.code).collect()
}

fn codes(source: &str) -> Vec<&'static str> {
    codes_of(&[("m.lf", source)])
}

fn build_codes(files: &[(&str, &str)]) -> Vec<&'static str> {
    let root = package(files);
    let missing = |program| without_adapter(&program, |_| Some(String::new()));
    link(&[root], &Options::default())
        .map_or_else(|err| diagnostics(Err(err)), missing)
        .iter()
        .map(|d| d.code)
        .collect()
}

// A `main` whose body is `body` (indented by the caller), then `return nothing`
fn main(body: &str) -> String {
    format!("fn main() -> Nothing\n  pure\n\n{body}\n  return nothing\nend fn main\n")
}

#[track_caller]
fn accepts(source: &str) {
    let root = package(&[("m.lf", source)]);
    if let Err(Error::Diagnostics(d)) = check(&[root], &Options::default()) {
        let text: String = d.iter().map(ToString::to_string).collect();
        panic!("expected a clean check of\n{source}\ngot\n{text}");
    }
}

#[track_caller]
fn rejects(source: &str, code: &str) {
    assert_eq!(codes(source), [code], "{source}");
}

const SUM: &str = "type Light\n  Red\n  Green(Int)\nend type Light\n\n";
const CENTS: &str = "type Cents = Int at least 0\n\n";

fn with(prefix: &str, body: &str) -> String {
    format!("{prefix}{}", main(body))
}

#[test]
fn the_normative_corpus_checks_clean() {
    let corpus = |name| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/corpus")
                .join(name),
        )
        .unwrap()
    };
    let money = corpus("money.lf");
    let order = corpus("order.lf");
    let fulfillment = corpus("fulfillment.lf");
    assert_eq!(
        codes_of(&[
            ("money.lf", &money),
            ("order.lf", &order),
            ("fulfillment.lf", &fulfillment)
        ]),
        Vec::<&str>::new()
    );
}

#[test]
fn l010_unknown_export_lists_the_exports() {
    let money = "type Cents = Int at least 0\n\ntype Rounding\n  half_up\nend type Rounding\n";
    assert_eq!(
        codes_of(&[
            ("money.lf", money),
            (
                "m.lf",
                &format!(
                    "import Cents, half_up from \"money\"\n\n{}",
                    main("  let c: Cents = 1")
                )
            )
        ]),
        Vec::<&str>::new()
    );
    let root = package(&[
        ("money.lf", money),
        ("m.lf", "import percet from \"money\"\n"),
    ]);
    let Err(Error::Diagnostics(d)) = check(&[root], &Options::default()) else {
        panic!()
    };
    assert_eq!(d.len(), 1);
    assert_eq!(
        d[0].to_string(),
        "L010: money.lf does not export `percet`\n  --> m.lf:1:8\n   |\n 1 | import percet from \"money\"\n   |        ^^^^^^\n   |\n   = help: legal alternatives: Cents, Rounding, half_up\n"
    );
}

#[test]
fn l010_help_lists_the_end_state_money_exports() {
    let money = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/money.lf"),
    )
    .unwrap();
    let root = package(&[
        ("money.lf", &money),
        ("order.lf", "import percet from \"money\"\n"),
    ]);
    let Err(Error::Diagnostics(d)) = check(&[root], &Options::default()) else {
        panic!()
    };
    assert_eq!(
        d[0].help.as_deref(),
        Some(
            "legal alternatives: Cents, Rounding, half_up, percent, PowStep, Go, Stop, next_pow2, page_cap, Batch"
        )
    );
}

#[test]
fn l011_unknown_names_fields_and_types() {
    accepts(&main("  let x = 1\n  log(\"{x}\")"));
    rejects(&main("  log(\"{y}\")"), "L011");
    rejects(&main("  let p: Process = nope"), "L011");
    rejects(&main("  let x: Nope = 1"), "L011");
    rejects(
        &format!(
            "type P\n  a: Int\nend type P\n\n{}",
            main("  let p = P(1)\n  log(\"{p.b}\")")
        ),
        "L011",
    );
}

#[test]
fn l012_falling_off_a_function_or_a_statement_arm() {
    accepts(
        "fn f(n: Int) -> Int\n  pure\n  example \"e\"\n    n: 1\n    -> 1\n  end\n\n  return n\nend fn f\n",
    );
    rejects(
        "fn f(n: Int) -> Int\n  pure\n  example \"e\"\n    n: 1\n    -> 1\n  end\n\n  log(\"x\")\nend fn f\n",
        "L012",
    );
    rejects(
        &with(
            SUM,
            "  let l: Light = Red\n  match l\n    Red -> return nothing\n    Green(_) ->\n      log(\"g\")\n  end",
        ),
        "L012",
    );
}

#[test]
fn l013_no_shadowing() {
    accepts(&main("  let a = 1\n  let b = 2\n  log(\"{a}{b}\")"));
    rejects(&main("  let a = 1\n  let a = 2"), "L013");
    rejects(&main("  let trim = 1"), "L013");
    rejects(
        &with(
            SUM,
            "  let l: Light = Red\n  let n = 1\n  let x = match l\n    Red -> 0\n    Green(n) -> n\n  end",
        ),
        "L013",
    );
}

#[test]
fn l014_set_needs_a_var() {
    accepts(&main("  var a = 1\n  set a = 2"));
    rejects(&main("  let a = 1\n  set a = 2"), "L014");
}

#[test]
fn l015_import_cycles() {
    let a = "import b from \"b\"\n\nfn a() -> Int\n  pure\n  example \"e\"\n    -> 1\n  end\n\n  return 1\nend fn a\n";
    let b = "import a from \"a\"\n\nfn b() -> Int\n  pure\n  example \"e\"\n    -> 1\n  end\n\n  return 1\nend fn b\n";
    let b_ok = "fn b() -> Int\n  pure\n  example \"e\"\n    -> 1\n  end\n\n  return 1\nend fn b\n";
    assert_eq!(codes_of(&[("a.lf", a), ("b.lf", b_ok)]), Vec::<&str>::new());
    assert_eq!(codes_of(&[("a.lf", a), ("b.lf", b)]), ["L015"]);
}

#[test]
fn l016_bad_missing_and_self_imports_and_paths_outside_the_root() {
    rejects("import x from \"nowhere\"\n", "L016");
    rejects("import x from \"a/b\"\n", "L016");
    rejects("import x from \"_\"\n", "L016");
    rejects("import x from \"m\"\n", "L016");
    let root = package(&[("lingua.toml", "version = \"lingua1\"\n")]);
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/x.lf"), "").unwrap();
    let d = diagnostics(check(&[root.join("sub/x.lf")], &Options::default()).map(|_| ()));
    assert_eq!(d.iter().map(|d| d.code).collect::<Vec<_>>(), ["L016"]);
    assert!(
        d[0].help
            .as_ref()
            .unwrap()
            .starts_with("the source root is ")
    );
}

#[test]
fn l016_build_lf_is_the_compile_program() {
    let help = "build.lf is the compile program; `lingua build` runs it";
    let root = package(&[("build.lf", "")]);
    let d = diagnostics(check(&[root.join("build.lf")], &Options::default()).map(|_| ()));
    assert_eq!(d.iter().map(|d| d.code).collect::<Vec<_>>(), ["L016"]);
    assert_eq!(d[0].help.as_deref(), Some(help));
    let root = package(&[
        ("build.lf", &compile("fn main() -> Nothing\n  writes build")),
        ("m.lf", "import b from \"build\"\n"),
    ]);
    let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    assert_eq!(d.iter().map(|d| d.code).collect::<Vec<_>>(), ["L016"]);
    assert_eq!(d[0].help.as_deref(), Some(help));
}

// A `build.lf` whose `main` starts with `head`, its signature and effect, and submits one job
fn compile(head: &str) -> String {
    format!(
        "{head}\n\n  build.submit(Job([\"main.lf\"], Release, Default, \"app\"))\n  return nothing\nend fn main\n"
    )
}

const ENTRY: &str = "fn main() -> Nothing\n  writes build";

#[test]
fn the_compile_program_checks_clean_and_the_root_still_builds() {
    let files = [("build.lf", compile(ENTRY)), ("main.lf", main(""))];
    let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (*n, t.as_str())).collect();
    assert_eq!(codes_of(&files), Vec::<&str>::new());
    // Checked, not linked: its `main` is not a second `main`, and `build.submit` is not `L072`
    assert_eq!(build_codes(&files), Vec::<&str>::new());
    let program = compile_program(&[package(&files)], &Options::default())
        .unwrap()
        .expect("the root has a build.lf");
    let symbol = |id: u32| {
        let s = &program.symbols[id as usize];
        (s.name.as_str(), s.module.as_str())
    };
    assert_eq!(symbol(program.main), ("main", "build"));
    assert_eq!(symbol(program.submit), ("submit", "build"));
    assert_eq!(symbol(program.job), ("Job", "build"));
    assert_eq!(symbol(program.profile), ("Profile", "build"));
    // No build.lf, or a path that is not the root: nothing to check
    let root = package(&files[1..]);
    assert!(
        compile_program(&[root], &Options::default())
            .unwrap()
            .is_none()
    );
    let root = package(&files);
    assert!(
        compile_program(&[root.join("main.lf")], &Options::default())
            .unwrap()
            .is_none()
    );
}

#[test]
fn the_compile_program_entry_rules() {
    let program = |text: &str| codes_of(&[("build.lf", text), ("main.lf", &main(""))]);
    assert_eq!(
        program(&compile("fn main(n: Int) -> Nothing\n  writes build")),
        ["L075"]
    );
    assert_eq!(
        program(&compile(
            "fn main(process: Process) -> Nothing\n  writes build"
        )),
        ["L075"]
    );
    assert_eq!(
        program(
            "fn main() -> Int\n  writes build\n\n  build.submit(Job([], Debug, Default, \"app\"))\n  return 1\nend fn main\n"
        ),
        ["L075"]
    );
    // An exit code is only for a linked `main`
    assert_eq!(
        program(
            "fn main() -> Int in 0 through 255\n  writes build\n\n  build.submit(Job([], Debug, Default, \"app\"))\n  return 1\nend fn main\n"
        ),
        ["L075"]
    );
    assert_eq!(
        program("fn main() -> Nothing\n  pure\n\n  return nothing\nend fn main\n"),
        ["L025"]
    );
    assert_eq!(program("type A = Int\n"), ["L074"]);
    // Two `main`s in one file are two declarations of one name
    assert_eq!(
        program(&format!("{}\n{}", compile(ENTRY), compile(ENTRY))),
        ["L017"]
    );
}

#[test]
fn build_is_declared_only_in_the_compile_program() {
    let submit = "fn main() -> Nothing\n  writes build\n\n  return nothing\nend fn main\n";
    assert_eq!(codes_of(&[("m.lf", submit)]), ["L011"]);
    assert_eq!(
        codes_of(&[("build.lf", &compile(ENTRY)), ("m.lf", submit)]),
        ["L011"]
    );
}

#[test]
fn a_diagnostic_in_the_compile_program_fails_the_root() {
    let root = package(&[("build.lf", "not lingua"), ("m.lf", "")]);
    let d = diagnostics(check(std::slice::from_ref(&root), &Options::default()).map(|_| ()));
    assert_ne!(d, []);
    assert!(d.iter().all(|d| d.path == "build.lf"), "{d:?}");
    assert!(matches!(
        link(std::slice::from_ref(&root), &Options::default()),
        Err(Error::Diagnostics(_))
    ));
    // Naming a module checks only that module
    assert!(check(&[root.join("m.lf")], &Options::default()).is_ok());
}

#[test]
fn l017_duplicates_and_prelude_clashes() {
    accepts(&with(CENTS, "  let c: Cents = 1"));
    rejects(&format!("{CENTS}{CENTS}"), "L017");
    rejects("type Result = Int\n", "L017");
    rejects("type A\n  x: Int\n  x: Int\nend type A\n", "L017");
}

#[test]
fn l018_unreachable_statements() {
    accepts(&main("  log(\"a\")"));
    rejects(
        "fn main() -> Nothing\n  pure\n\n  return nothing\n  log(\"a\")\nend fn main\n",
        "L018",
    );
}

#[test]
fn l020_type_mismatches() {
    accepts(&main("  let t: Text = \"x\""));
    rejects(&main("  let t: Text = 1"), "L020");
    rejects(&main("  let r = Ok(1)"), "L020");
    rejects(&main("  let xs = []"), "L020");
    rejects(
        &main("  let b = true\n  let x = match b\n    _ -> 1\n  end"),
        "L020",
    );
}

#[test]
fn l021_positional_arguments_need_unique_types() {
    accepts(&main("  let m = max(a: 1, b: 2)\n  log(\"{m}\")"));
    rejects(&main("  let m = max(1, 2)"), "L021");
}

#[test]
fn l022_holes_need_a_text_conversion() {
    accepts(&main("  let n = 1\n  log(\"{n}\")"));
    rejects(&main("  let b = true\n  log(\"{b}\")"), "L022");
}

#[test]
fn l023_implicit_narrowing() {
    accepts(&with(CENTS, "  let a: Cents = 1\n  let b: Cents = a + a"));
    rejects(&with(CENTS, "  let n: Int = 1\n  let c: Cents = n"), "L023");
    rejects(&with(CENTS, "  let c = Cents(1)"), "L023");
    rejects(
        &with(
            CENTS,
            "  let n = int_at_least(\"1\", 0) or return nothing\n  let c: Cents = n",
        ),
        "L023",
    );
}

#[test]
fn l024_literals_and_static_bounds() {
    accepts(&with(CENTS, "  let c: Cents = 0\n  let x = [1, 2][1]"));
    rejects(&with(CENTS, "  let c: Cents = -1"), "L024");
    rejects("type Bad = Int in 5 through 1\n", "L024");
    rejects(&main("  let x = [1, 2][2]"), "L024");
}

// Two resources, a helper of each effect, and `main` with the effect lines `effects` and the
// body `body` (both indented by the caller)
fn two_resources(effects: &str, body: &str) -> String {
    format!(
        "resource db
  fn count(table: Text) -> Int
    reads
end resource db

resource outbox
  fn send(body: Text) -> Nothing
    writes
end resource outbox

fn orders() -> Int
  reads db
  example \"e\"
    db: [1]
    -> 1
  end

  return db.count(\"orders\")
end fn orders

fn notify(n: Int) -> Nothing
  writes outbox
  example \"e\"
    outbox: [nothing]
    n: 1
    -> nothing
  end

  outbox.send(\"{{n}}\")
  return nothing
end fn notify

fn main() -> Nothing
{effects}
{body}
  return nothing
end fn main
"
    )
}

#[test]
fn main_calls_helpers_of_each_of_its_effects() {
    let body = "\n  notify(orders())\n  log(\"{clock.now()}\")";
    accepts(&two_resources(
        "  reads db\n  writes outbox\n  reads clock",
        body,
    ));
    // `writes R` still allows `reads R`
    accepts(&two_resources(
        "  writes db\n  writes outbox",
        "\n  notify(orders())",
    ));
    let missing = two_resources("  reads db\n  reads clock", body);
    let root = package(&[("m.lf", &missing)]);
    let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    assert_eq!(d.iter().map(|d| d.code).collect::<Vec<_>>(), ["L025"]);
    assert_eq!(
        d[0].summary,
        "a `reads db` and `reads clock` function cannot call `notify`, which is `writes outbox`"
    );
}

#[test]
fn an_example_of_main_binds_each_resource() {
    let effects = |clock: &str| {
        format!(
            "  reads db\n  writes outbox\n  reads clock\n  example \"e\"\n    outbox: [nothing]\n{clock}    db: [2]\n    -> nothing\n  end\n"
        )
    };
    let body = "  notify(orders() + clock.now())";
    accepts(&two_resources(&effects("    clock: [7]\n"), body));
    rejects(&two_resources(&effects(""), body), "L044");
    // Each effect pops its own script: the spare `db` and `outbox` elements are no help
    rejects(&two_resources(&effects("    clock: []\n"), body), "L041");
}

#[test]
fn l025_redundant_effect_lines_of_main() {
    for (effects, line, summary, help) in [
        (
            "  reads db\n  writes db",
            34,
            "`reads db` is redundant: `writes db` already covers it",
            "delete the line `reads db`",
        ),
        (
            "  writes outbox\n  pure",
            35,
            "`pure` is redundant: `writes outbox` already covers it",
            "delete the line `pure`",
        ),
        (
            "  reads clock\n  reads clock",
            35,
            "`reads clock` is redundant: `reads clock` already covers it",
            "delete the line `reads clock`",
        ),
    ] {
        let root = package(&[("m.lf", &two_resources(effects, ""))]);
        let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
        assert_eq!(d.iter().map(|d| d.code).collect::<Vec<_>>(), ["L025"]);
        assert_eq!(d[0].summary, summary);
        assert_eq!(d[0].help.as_deref(), Some(help));
        assert_eq!(d[0].span.unwrap().start.line, line);
    }
    // The compile program's `main` is `writes build` and nothing else
    let program = compile("fn main() -> Nothing\n  writes build\n  reads clock");
    assert_eq!(
        codes_of(&[("build.lf", &program), ("main.lf", &main(""))]),
        ["L025"]
    );
}

#[test]
fn the_entry_may_have_any_function_effects() {
    let both = "  reads db\n  writes outbox";
    let calls = two_resources(both, "\n  notify(orders())");
    // One `L072` per operation called, and no `L025` for the lines
    assert_eq!(build_codes(&[("m.lf", &calls)]), ["L072", "L072"]);
    let clocks = "fn main() -> Nothing\n  reads clock\n  writes db\n\n  log(\"{clock.now()}\")\n  return nothing\nend fn main\n";
    let db = "resource db\n  fn put(n: Int) -> Nothing\n    writes\nend resource db\n\n";
    assert_eq!(
        build_codes(&[("m.lf", &format!("{db}{clocks}"))]),
        Vec::<&str>::new()
    );
}

#[test]
fn l025_effects() {
    let reads = "fn now() -> Int\n  reads clock\n  example \"e\"\n    clock: [1]\n    -> 1\n  end\n\n  return clock.now()\nend fn now\n\n";
    accepts(&format!(
        "{reads}fn main() -> Nothing\n  reads clock\n\n  log(\"{{now()}}\")\n  return nothing\nend fn main\n"
    ));
    rejects(&format!("{reads}{}", main("  log(\"{now()}\")")), "L025");
    rejects(&main("  let t = clock.now()"), "L025");
    rejects(
        "fn f() -> Int\n  reads net\n  example \"e\"\n    -> 1\n  end\n\n  return 1\nend fn f\n",
        "L025",
    );
}

#[test]
fn l026_or_return_needs_the_same_error_type() {
    let e = "type E\n  Bad\nend type E\n\n";
    let f = |body: &str| {
        format!(
            "{e}fn f(raw: Text) -> Result<Int, E>\n  pure\n  example \"e\"\n    raw: \"1\"\n    -> Ok(1)\n  end\n\n{body}\n  return Ok(n)\nend fn f\n"
        )
    };
    accepts(&f("  let n = int_in(raw, 1 through 9) or return Err(Bad)"));
    rejects(&f("  let n = int_in(raw, 1 through 9) or return"), "L026");
}

#[test]
fn l027_if_needs_bool() {
    accepts(&main("  if 1 == 1\n    log(\"x\")\n  end"));
    rejects(&main("  if 1\n    log(\"x\")\n  end"), "L027");
}

#[test]
fn l028_arity_and_parameter_names() {
    accepts(&with(SUM, "  let l = Green(1)"));
    rejects(&with(SUM, "  let l = Red(1)"), "L028");
    rejects(&with(SUM, "  let l = Green"), "L028");
    rejects(&main("  let t = trim(text: \"a\", extra: \"b\")"), "L028");
    rejects(&main("  let t = trim()"), "L028");
}

#[test]
fn l029_expression_statements_are_nothing() {
    accepts(&main("  log(\"x\")"));
    rejects(&main("  trim(\"x\")"), "L029");
}

#[test]
fn l030_while_paths_must_set_the_variable() {
    let s = "type S\n  Go(Int)\n  Stop\nend type S\n\n";
    accepts(&with(
        s,
        "  var s: S = Go(1)\n  while s is Go(n)\n    if n > 3\n      set s = Stop\n    else\n      set s = Go(n + 1)\n    end\n  end",
    ));
    rejects(
        &with(
            s,
            "  var s: S = Go(1)\n  while s is Go(n)\n    if n > 3\n      set s = Stop\n    end\n  end",
        ),
        "L030",
    );
}

const WHILE: &str = "type S\n  Go\n  At(Int)\n  Stop\nend type S\n\nfn step() -> S\n  pure\n  example \"e\"\n    -> Stop\n  end\n\n  return Stop\nend fn step\n\n";

// A `while s is {pattern}` whose body is `body`, each line indented by the caller
fn while_is(pattern: &str, body: &str) -> String {
    with(
        WHILE,
        &format!("  var s: S = step()\n  while s is {pattern}\n{body}\n  end"),
    )
}

#[test]
fn l083_set_to_the_value_already_held() {
    rejects(&while_is("Go", "    set s = Go"), "L083");
    rejects(&while_is("At(n)", "    set s = At(n)"), "L083");
    for pattern in ["Go", "At(n)", "At(_)"] {
        rejects(&while_is(pattern, "    set s = s"), "L083");
    }
    // `Ok` and `Err` are variants like any other
    rejects(
        &main(
            "  var r: Result<Int, Text> = Ok(1)\n  while r is Ok(n)\n    set r = Ok(n)\n  end\n  while r is Err(e)\n    set r = Err(\"{e}!\")\n  end",
        ),
        "L083",
    );

    for (pattern, value) in [
        ("Go", "Stop"),
        ("Go", "step()"),
        ("Go", "At(1)"),
        ("At(n)", "At(n + 1)"),
        ("At(n)", "At(1)"),
        ("At(_)", "At(1)"),
    ] {
        accepts(&while_is(pattern, &format!("    set s = {value}")));
    }
}

#[test]
fn l083_text() {
    let source = while_is("Go", "    set s = Go");
    let root = package(&[("m.lf", &source)]);
    let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    let text: String = d.iter().map(ToString::to_string).collect();
    assert_eq!(
        text,
        "L083: `set s = Go` changes nothing: `s` is already `Go` here
  --> m.lf:21:5
   |
21 |     set s = Go
   |     ^^^^^^^^^^
   |
   = help: carry the loop's progress in the variant, or use `for ... until` with an early `return`
"
    );
    let source = while_is("At(_)", "    set s = s");
    let root = package(&[("m.lf", &source)]);
    let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    assert_eq!(
        d[0].summary,
        "`set s = s` changes nothing: `s` is already `At(_)` here"
    );
}

#[test]
fn l083_only_before_any_other_set() {
    // The variable may have changed on some path to the second `set`
    accepts(&while_is("Go", "    set s = step()\n    set s = Go"));
    accepts(&while_is("Go", "    set s = step()\n    set s = s"));
    accepts(&while_is(
        "Go",
        "    if length([1]) == 1\n      set s = step()\n    end\n    set s = Go",
    ));
    // An inner loop, or an earlier iteration of it, may have changed it
    accepts(&while_is(
        "Go",
        "    for i in 0 until 3\n      set s = step()\n    end\n    set s = Go",
    ));
    accepts(&while_is(
        "Go",
        "    for i in 0 until 3\n      if i == 1\n        set s = Go\n      else\n        set s = Stop\n      end\n    end\n    set s = step()",
    ));

    // One vacuous branch is enough, and a branch that left does not count as a `set`
    rejects(
        &while_is(
            "Go",
            "    if length([1]) == 1\n      set s = step()\n    else\n      set s = Go\n    end",
        ),
        "L083",
    );
    rejects(
        &while_is(
            "Go",
            "    if length([1]) == 1\n      set s = step()\n      return nothing\n    end\n    set s = Go",
        ),
        "L083",
    );
    // An inner loop whose `set` leaves the function runs it at most once
    rejects(
        &while_is(
            "Go",
            "    for i in 0 until 3\n      set s = Go\n      return nothing\n    end\n    set s = step()",
        ),
        "L083",
    );
}

#[test]
fn l083_nested_while() {
    // Another variable's loop does not hide the outer one, and one `set` is one diagnostic
    let inner = |body: &str| {
        while_is(
            "Go",
            &format!(
                "    var t: S = step()\n    while t is Go\n{body}\n    end\n    set s = step()"
            ),
        )
    };
    accepts(&inner("      set t = step()"));
    rejects(&inner("      set t = Go"), "L083");
    rejects(
        &inner("      set s = Go\n      set t = step()\n      return nothing"),
        "L083",
    );
    rejects(
        &while_is(
            "Go",
            "    while s is Go\n      set s = s\n      return nothing\n    end\n    set s = step()",
        ),
        "L083",
    );
}

#[test]
fn l031_l032_l033_closed_and_open_matches() {
    let d = "type D\n  A\n  B(BoundsError)\nend type D\n\n";
    accepts(&with(
        d,
        "  let d: D = A\n  let x = match d\n    A -> 1\n    B(OutOfRange) -> 2\n    B(NotAnInteger) -> 3\n  end",
    ));
    rejects(
        &with(
            d,
            "  let d: D = A\n  let x = match d\n    A -> 1\n    B(OutOfRange) -> 2\n  end",
        ),
        "L031",
    );
    rejects(
        &with(
            d,
            "  let d: D = A\n  let x = match d\n    A -> 1\n    _ -> 2\n  end",
        ),
        "L032",
    );
    rejects(
        &with(
            d,
            "  let d: D = A\n  let x = match d\n    A -> 1\n    B(_) -> 2\n    B(OutOfRange) -> 3\n  end",
        ),
        "L033",
    );
    rejects(
        &main("  let n = 1\n  let x = match n\n    1 -> 1\n  end"),
        "L031",
    );
    accepts(&main(
        "  let n = 1\n  let x = match n\n    1 -> 1\n    _ -> 2\n  end",
    ));
}

// `source` with `edit` applied
fn apply(source: &str, edit: &super::Edit) -> String {
    let at = |l| crate::report::offset(source, l);
    format!(
        "{}{}{}",
        &source[..at(edit.span.start)],
        edit.replacement,
        &source[at(edit.span.end)..]
    )
}

#[test]
fn l031_edit_inserts_arm_skeletons_before_end() {
    let d = "type D\n  A\n  B(Int)\n  C\nend type D\n\n";
    let source = with(d, "  let d: D = A\n  let x = match d\n    A -> 1\n  end");
    let found = only(&source);
    assert_eq!(found.code, "L031");
    assert_eq!(found.edits.len(), 1);
    assert_eq!(found.edits[0].path, "m.lf");
    assert_eq!(
        apply(&source, &found.edits[0]),
        with(
            d,
            "  let d: D = A\n  let x = match d\n    A -> 1\n    B(_) -> ...\n    C -> ...\n  end"
        )
    );
    // An open scrutinee has no mechanical fix
    let open = main("  let n = 1\n  let x = match n\n    1 -> 1\n  end");
    assert_eq!(only(&open).edits, []);
}

#[test]
fn l032_edit_replaces_the_wildcard_arm_with_the_missing_variants() {
    let d = "type D\n  A\n  B(Int)\n  C\nend type D\n\n";
    let source = with(
        d,
        "  let d: D = A\n  let x = match d\n    A -> 1\n    _ -> 2\n  end",
    );
    let found = only(&source);
    assert_eq!(found.code, "L032");
    let fixed = apply(&source, &found.edits[0]);
    assert_eq!(
        fixed,
        with(
            d,
            "  let d: D = A\n  let x = match d\n    A -> 1\n    B(_) -> 2\n    C -> 2\n  end"
        )
    );
    accepts(&fixed);
    // A `_` that covers nothing goes, line and all
    let covered = with(
        d,
        "  let d: D = A\n  let x = match d\n    A -> 1\n    B(_) -> 2\n    C -> 3\n    _ -> 4\n  end",
    );
    let fixed = apply(&covered, &only(&covered).edits[0]);
    assert_eq!(fixed, covered.replace("    _ -> 4\n", ""));
    accepts(&fixed);
    // A statement arm keeps its whole body in each copy
    let stmts = format!(
        "{d}fn f(d: D) -> Int\n  pure\n  example \"a\"\n    d: A\n    -> 1\n  end\n\n  match d\n    A -> return 1\n    _ ->\n      let y = 2\n      return y\n  end\nend fn f\n"
    );
    let found = only(&stmts);
    assert_eq!(found.code, "L032");
    let fixed = apply(&stmts, &found.edits[0]);
    assert!(
        fixed.contains("    B(_) ->\n      let y = 2\n      return y\n    C ->\n      let y = 2\n      return y\n  end\n"),
        "{fixed}"
    );
    accepts(&fixed);
}

#[test]
fn json_renders_every_field_and_escapes_text() {
    assert_eq!(super::json(&[]), "[]");
    let source = "  match \"x\"\n";
    let span = |line, start, end| crate::ast::Span {
        start: crate::lex::Location {
            line,
            column: start,
        },
        end: crate::lex::Location { line, column: end },
    };
    let d = Diagnostic::new("L031", "a \"quoted\"\tthing", "m.lf")
        .at(source, span(1, 3, 8))
        .help("legal\\alternatives")
        .edit(super::Edit {
            path: "m.lf".to_owned(),
            span: span(2, 1, 1),
            replacement: "    A -> ...\n".to_owned(),
            title: "add the missing arms".to_owned(),
        });
    let fault = Diagnostic {
        fault: true,
        ..Diagnostic::new("L047", "out of memory", "m.lf")
    };
    assert_eq!(
        super::json(&[d, fault]),
        concat!(
            "[{\"code\":\"L031\",\"kind\":\"error\",\"summary\":\"a \\\"quoted\\\"\\tthing\",\"path\":\"m.lf\",",
            "\"span\":{\"start_line\":1,\"start_col\":3,\"end_line\":1,\"end_col\":8},",
            "\"help\":\"legal\\\\alternatives\",",
            "\"edits\":[{\"path\":\"m.lf\",\"start_line\":2,\"start_col\":1,\"end_line\":2,\"end_col\":1,",
            "\"replacement\":\"    A -> ...\\n\",\"title\":\"add the missing arms\"}]},\n",
            "{\"code\":\"L047\",\"kind\":\"fault\",\"summary\":\"out of memory\",\"path\":\"m.lf\",",
            "\"span\":null,\"help\":null,\"edits\":[]}]"
        )
    );
}

#[test]
fn l031_help_names_nested_missing_variants() {
    let root = package(&[(
        "m.lf",
        &main(
            "  let r = int_in(\"1\", 1 through 2)\n  let x = match r\n    Ok(_) -> 1\n    Err(OutOfRange) -> 2\n  end",
        ),
    )]);
    let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    assert_eq!(
        d[0].help.as_deref(),
        Some("legal alternatives: Err(NotAnInteger)")
    );
}

#[test]
fn l034_operators_and_cross_nominal_comparison() {
    accepts(&with(
        CENTS,
        "  let a: Cents = 1\n  if a == 1\n    log(\"one\")\n  end",
    ));
    rejects(
        &with(
            CENTS,
            "  let a: Cents = 1\n  let n: Int = 1\n  if a == n\n    log(\"x\")\n  end",
        ),
        "L034",
    );
    rejects(&main("  let t = \"a\" + \"b\""), "L034");
}

#[test]
fn l035_add_assign_needs_an_integer() {
    accepts(&main("  var n = 1\n  set n += 2"));
    rejects(&main("  var t = \"a\"\n  set t += 1"), "L035");
}

#[test]
fn l044_l045_example_bindings() {
    let f = |bind: &str| {
        format!(
            "fn f(n: Int) -> Int\n  pure\n  example \"e\"\n{bind}    -> 1\n  end\n\n  return n\nend fn f\n"
        )
    };
    accepts(&f("    n: 1\n"));
    rejects(&f(""), "L044");
    rejects(&f("    n: 1\n    m: 2\n"), "L045");
}

#[test]
fn l046_split_on_a_literal_empty_separator() {
    accepts(&main("  let p = split(text: \"a\", separator: \":\")"));
    rejects(
        &main("  let p = split(text: \"a\", separator: \"\")"),
        "L046",
    );
}

#[test]
fn l046_replace_of_a_literal_empty_old() {
    accepts(&main(
        "  let t = replace(text: \"a\", old: \"a\", new: \"\")",
    ));
    rejects(
        &main("  let t = replace(text: \"a\", old: \"\", new: \"b\")"),
        "L046",
    );
}

#[test]
fn abs_of_only_int_min_is_l040() {
    let bottom = "  let n = -9223372036854775807 - 1\n";
    rejects(&main(&format!("{bottom}  let m = abs(n)")), "L040");
    accepts(&main(&format!("{bottom}  let m = abs(n + 1)")));
    // It may fault, so it is left to run time
    accepts(&ranged("  let m = abs(n)"));
}

#[test]
fn the_scalar_and_text_functions_check_their_arguments() {
    for body in [
        "  let m: Int at least 0 = abs(n)",
        "  let t: Bool = contains(text: \"a\", part: \"b\")",
        "  let t: Bool = starts_with(prefix: \"a\", text: \"b\")",
        "  let t: Bool = ends_with(text: \"a\", suffix: \"b\")",
        "  let t: Text = replace(text: \"a\", old: \"b\", new: \"c\")",
        "  let t: List<Text> = chars(\"a\")",
        "  let t: List<Int in 0 through 255> = bytes(text: \"a\")",
        "  for i in bytes(\"a\")\n    let m: Int = i\n  end",
    ] {
        accepts(&ranged(body));
    }
    for (body, code) in [
        ("  let m = min(a, b)", "L021"),
        ("  let t = contains(\"a\", \"b\")", "L021"),
        ("  let t = starts_with(\"a\", \"b\")", "L021"),
        ("  let t = ends_with(\"a\", \"b\")", "L021"),
        ("  let t = replace(\"a\", \"b\", \"c\")", "L021"),
        ("  let m = abs(\"a\")", "L020"),
        ("  let t = chars(1)", "L020"),
        // `List` is invariant
        ("  let t: List<Int> = bytes(\"a\")", "L020"),
        // The names are taken
        ("  let bytes = 1", "L013"),
        ("  let min = 1", "L013"),
    ] {
        rejects(&ranged(body), code);
    }
}

#[test]
fn the_list_functions_take_their_element_type_from_the_list() {
    for body in [
        "  let xs: Result<List<Int>, BoundsError> = slice([1, 2], low: 0, high: n)",
        "  let xs: List<Text> = slice(high: 1, low: 0, list: [\"a\"]) or fail \"no\"",
        "  let xs: List<Text> = reverse([\"a\"])",
        "  let xs: List<Int> = append([1], 2)",
        "  let xs: List<Int> = append(item: 2, list: [1])",
        // A literal adopts the element type
        "  let cs: List<Cents> = []\n  let ds: List<Cents> = append(cs, 2)",
        "  let cs: List<Cents> = [1]\n  let ds: List<Cents> = put(cs, index: n - 1, item: 2) or fail \"no\"",
        "  let xs: List<List<Int>> = append([[1]], [])",
        // With no list to read, it is the type of the item
        "  let xs: List<Cents> = append([], c)",
        "  let xs: List<Int> = append([], 1)",
        "  let xs: List<Bool> = repeat(item: false, count: a)",
        "  let xs: List<Cents> = repeat(count: max(a: 0, b: n), item: c)",
    ] {
        accepts(&ranged(body));
    }
    for (body, code) in [
        ("  let xs = slice([1], 0, 1)", "L021"),
        ("  let xs = put([1], 0, item: 1)", "L021"),
        ("  let xs = put([1], 0, 1)", "L021"),
        // `T` may be `Int`, so the rule does not look at the item
        ("  let xs = put([\"a\"], 0, \"b\")", "L021"),
        ("  let xs = repeat(\"a\", 2)", "L021"),
        ("  let xs = reverse([])", "L020"),
        ("  let xs = slice([], low: 0, high: 0)", "L020"),
        ("  let xs = put([], index: 0, item: 1)", "L020"),
        ("  let xs = append([], [])", "L020"),
        ("  let xs = repeat(item: [], count: 1)", "L020"),
        ("  let xs = reverse(\"a\")", "L020"),
        ("  let xs = append(1, 1)", "L020"),
        ("  let xs = append([1], \"a\")", "L020"),
        ("  let xs = put([1], index: \"a\", item: 1)", "L020"),
        ("  let xs = slice([1], low: 0, high: \"a\")", "L020"),
        // `slice` and `put` return a `Result`
        ("  let xs: List<Int> = slice([1], low: 0, high: 1)", "L020"),
        ("  let xs: List<Int> = put([1], index: 0, item: 1)", "L020"),
        // `List` is invariant
        ("  let xs: List<Int> = append([], c)", "L020"),
        (
            "  let cs: List<Cents> = []\n  let ds = append(cs, n)",
            "L023",
        ),
        ("  let xs = repeat(item: 1, count: n)", "L023"),
        ("  let xs = repeat(item: 1, count: -1)", "L024"),
        // The names are taken
        ("  let put = 1", "L013"),
    ] {
        rejects(&ranged(body), code);
    }
}

#[test]
fn l049_primitive_is_only_money_percent() {
    let money = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/money.lf"),
    )
    .unwrap();
    assert_eq!(codes_of(&[("money.lf", &money)]), Vec::<&str>::new());
    assert_eq!(codes_of(&[("cash.lf", &money)]), ["L049"]);
}

#[test]
fn l050_toml_keys() {
    assert_eq!(
        codes_of(&[("lingua.toml", "version = \"lingua1\"\n")]),
        Vec::<&str>::new()
    );
    assert_eq!(
        codes_of(&[("lingua.toml", "version = \"lingua2\"\n")]),
        ["L050"]
    );
}

#[test]
fn l060_runtime_bound() {
    accepts(&main("  let r = int_at_least(\"1\", 0)"));
    rejects(
        &main("  let n = 1\n  let r = int_at_least(\"1\", n)"),
        "L060",
    );
}

#[test]
fn l060_stdio_in_a_comptime_context() {
    let read = "const c = stdio.read_all() or fail \"no input\"\n";
    rejects(read, "L060");
    rejects(&read.replace("const c", "const c: Text"), "L060");
    let inner = "fn f() -> Nothing\n  reads stdio\n  example \"e\"\n    stdio: \"\"\n    -> nothing\n  end\n\n  const c = stdio.read_all() or fail \"no input\"\n  return nothing\nend fn f\n";
    rejects(inner, "L060");
}

fn stdio_fn(effect: &str, script: &str, body: &str) -> String {
    format!(
        "fn f() -> Result<Nothing, IoError>\n  {effect}\n  example \"e\"\n{script}    -> Ok(nothing)\n  end\n\n{body}\n  return Ok(nothing)\nend fn f\n"
    )
}

#[test]
fn stdio_operations_need_their_effect() {
    let read = "  let text = stdio.read_all() or return";
    let write = "  stdio.write_stdout(\"\") or return";
    let script = "    stdio: StdioScript(stdin: \"\", stdout: \"\")\n";
    accepts(&stdio_fn("reads stdio", "    stdio: \"\"\n", read));
    accepts(&stdio_fn(
        "writes stdio",
        script,
        &format!("{read}\n{write}"),
    ));
    rejects(&stdio_fn("reads stdio", "    stdio: \"\"\n", write), "L025");
    rejects(&stdio_fn("pure", "", read), "L025");
    rejects(&stdio_fn("reads clock", "    clock: []\n", read), "L025");
    // A failed write cannot be ignored
    rejects(
        &stdio_fn("writes stdio", script, "  stdio.write_stdout(\"\")"),
        "L029",
    );
    // Each effect has its own script type
    rejects(&stdio_fn("reads stdio", script, read), "L020");
    rejects(&stdio_fn("writes stdio", "    stdio: \"\"\n", read), "L020");
    rejects(&stdio_fn("reads stdio", "", read), "L044");
    // Unknown operations and wrong arguments
    let root = package(&[(
        "m.lf",
        &stdio_fn("writes stdio", script, "  stdio.print(\"\") or return"),
    )]);
    let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    assert_eq!(d[0].code, "L011");
    assert_eq!(
        d[0].help.as_deref(),
        Some("legal alternatives: read_line, read_all, write_stdout")
    );
    rejects(
        &stdio_fn("writes stdio", script, "  stdio.write_stdout() or return"),
        "L028",
    );
}

// `fs.read_text`, `fs.write_text`, and each of their scripts
const READ: &str = "  let text = fs.read_text(\"a\") or return";
const WRITE: &str = "  fs.write_text(path: \"a\", text: \"\") or return";
const FILES: &str = "    fs: [TextFile(path: \"a\", text: \"\")]\n";
const FS_SCRIPT: &str = "    fs: FsScript(before: [], after: [])\n";

#[test]
fn runtime_fs_operations_need_their_effect() {
    accepts(&stdio_fn("reads fs", FILES, READ));
    accepts(&stdio_fn(
        "reads fs",
        FILES,
        "  let text = fs.read_text(path: \"a\") or return",
    ));
    let script = "    fs: FsScript(before: [TextFile(path: \"a\", text: \"\")], after: [TextFile(path: \"a\", text: \"\")])\n";
    accepts(&stdio_fn("writes fs", script, &format!("{READ}\n{WRITE}")));
    rejects(&stdio_fn("reads fs", FILES, WRITE), "L025");
    rejects(&stdio_fn("pure", "", READ), "L025");
    rejects(&stdio_fn("reads stdio", "    stdio: \"\"\n", READ), "L025");
    // Two `Text` parameters are named, and a failed write cannot be ignored
    let call = |call: &str| stdio_fn("writes fs", FS_SCRIPT, call);
    rejects(&call("  fs.write_text(\"a\", \"\") or return"), "L021");
    rejects(&call("  fs.write_text(path: \"a\") or return"), "L028");
    rejects(&call("  fs.write_text(path: \"a\", text: \"\")"), "L029");
    rejects(&call("  fs.write(\"a\") or return"), "L001");
    // Each effect has its own script type
    rejects(&stdio_fn("reads fs", FS_SCRIPT, READ), "L020");
    rejects(&stdio_fn("writes fs", FILES, READ), "L020");
    rejects(&stdio_fn("reads fs", "", READ), "L044");
    rejects(&stdio_fn("pure", FILES, ""), "L045");
    // An example's inputs perform nothing
    let input = "    fs: [TextFile(path: \"a\", text: fs.read_text(\"a\") or return)]\n";
    rejects(&stdio_fn("reads fs", input, READ), "L025");
}

#[test]
fn runtime_fs_is_one_resource_in_every_module() {
    let helper = stdio_fn("reads fs", FILES, READ);
    let main = |effect: &str| {
        format!(
            "import f from \"helper\"\n\nfn main() -> Nothing\n  {effect}\n\n  let r = f()\n  return nothing\nend fn main\n"
        )
    };
    let codes = |effect: &str| codes_of(&[("helper.lf", &helper), ("m.lf", &main(effect))]);
    assert_eq!(codes("reads fs"), [""; 0]);
    assert_eq!(codes("writes fs"), [""; 0]);
    assert_eq!(codes("reads fs\n  writes stdio"), [""; 0]);
    assert_eq!(codes("writes stdio"), ["L025"]);
    assert_eq!(codes("reads fs\n  writes fs"), ["L025"]);
    // Never `L072`
    let files = [("helper.lf", &*helper), ("m.lf", &*main("reads fs"))];
    assert_eq!(build_codes(&files), [""; 0]);
}

#[test]
fn runtime_fs_in_a_comptime_context() {
    for effect in ["", "\n  reads fs\n "] {
        let read = format!("const c{effect} = fs.read_text(\"a\") or fail \"no\"\n");
        rejects(&read, "L060");
        let write =
            format!("const c{effect} = fs.write_text(path: \"a\", text: \"\") or fail \"no\"\n");
        rejects(&write, "L060");
    }
    let inner = "  const c = fs.read_text(\"a\") or fail \"no\"";
    rejects(&stdio_fn("reads fs", FILES, inner), "L060");
    // Only a function may write
    rejects("const c\n  writes fs\n  = 1\n", "L025");
    rejects(
        "type Row\n  writes fs\n  comptime\n    return record_from_columns([])\n  end\nend type Row\n",
        "L025",
    );
}

#[test]
fn l025_fs_read_in_a_function_names_fs_read_text() {
    for body in [
        "  let text = fs.read(\"a\") or fail \"no\"",
        "  const text = fs.read(\"a\") or fail \"no\"",
    ] {
        let root = package(&[("m.lf", &stdio_fn("reads fs", FILES, body))]);
        let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
        assert_eq!(d[0].code, "L025", "{body}");
        assert_eq!(
            d[0].help.as_deref(),
            Some("use `fs.read_text(path)` under `reads fs` to read a file when the program runs")
        );
    }
}

#[test]
fn l017_fs_script_names_are_the_preludes() {
    for name in ["TextFile", "FsScript"] {
        rejects(&format!("type {name} = Int\n"), "L017");
    }
}

#[test]
fn stdio_is_one_resource_in_every_module() {
    let helper = stdio_fn("reads stdio", "    stdio: \"\"\n", "");
    let main = |effect: &str| {
        format!(
            "import f from \"helper\"\n\nfn main() -> Nothing\n  {effect}\n\n  let r = f()\n  return nothing\nend fn main\n"
        )
    };
    let codes = |effect: &str| codes_of(&[("helper.lf", &helper), ("m.lf", &main(effect))]);
    assert_eq!(codes("reads stdio"), [""; 0]);
    assert_eq!(codes("writes stdio"), [""; 0]);
    assert_eq!(codes("pure"), ["L025"]);
    assert_eq!(codes("reads stdio\n  writes stdio"), ["L025"]);
    // Never `L072`
    let files = [("helper.lf", &*helper), ("m.lf", &*main("reads stdio"))];
    assert_eq!(build_codes(&files), [""; 0]);
}

#[test]
fn the_tir_dump_prints_a_host_call() {
    let source = "fn main() -> Nothing\n  writes stdio\n\n  let r = stdio.write_stdout(\"a\")\n  return nothing\nend fn main\n";
    let dump = crate::tir::dump(&super::link_source("m", source).unwrap());
    let words: Vec<&str> = dump.split_whitespace().collect();
    assert!(
        words
            .join(" ")
            .contains("(host-call stdio-write-stdout (text \"a\""),
        "{dump}"
    );
}

#[test]
fn l017_stdio_names_are_the_preludes() {
    for name in ["StdinLine", "IoError", "StdioScript"] {
        rejects(&format!("type {name} = Int\n"), "L017");
    }
    rejects(
        "resource stdio\n  fn get() -> Int\n    reads\nend resource stdio\n",
        "L017",
    );
    rejects(&main("  let stdio = 1"), "L013");
}

#[test]
fn l067_provide_outside_a_comptime_block() {
    rejects("provide X = 1\n", "L067");
}

#[test]
fn l068_messages_are_hole_free_literals() {
    accepts(&main("  assert 1 == 1, \"fine\""));
    rejects(&main("  let n = 1\n  assert n == 1, \"n is {n}\""), "L068");
}

#[test]
fn l072_l074_l075_build_rules() {
    let fulfillment = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/fulfillment.lf"),
    )
    .unwrap();
    assert_eq!(
        build_codes(&[("m.lf", &main("  log(\"x\")"))]),
        Vec::<&str>::new()
    );
    assert_eq!(
        build_codes(&[("m.lf", &main("  log(\"x\")")), ("f.lf", &fulfillment)]),
        ["L072"]
    );
    assert_eq!(
        build_codes(&[("a.lf", &main("")), ("b.lf", &main(""))]),
        ["L074"]
    );
    assert_eq!(build_codes(&[("a.lf", "type A = Int\n")]), ["L074"]);
    assert_eq!(
        build_codes(&[(
            "m.lf",
            "fn main(n: Int) -> Nothing\n  pure\n\n  return nothing\nend fn main\n"
        )]),
        ["L075"]
    );
}

#[test]
fn main_returns_nothing_or_an_exit_code() {
    let exits = |prefix: &str, ret: &str, value: &str| {
        let source =
            format!("{prefix}fn main() -> {ret}\n  pure\n\n  return {value}\nend fn main\n");
        let root = package(&[("m.lf", &source)]);
        diagnostics(link(&[root], &Options::default()).map(|_| ()))
    };
    let code = "type ExitCode = Int in 0 through 255\n\n";
    for (prefix, ret, value) in [
        ("", "Int in 0 through 255", "255"),
        ("", "Int in 3 through 4", "3"),
        (code, "ExitCode", "7"),
    ] {
        assert_eq!(exits(prefix, ret, value), [], "{ret}");
    }
    for (prefix, ret, value) in [
        ("", "Int", "0"),
        ("", "Text", "\"0\""),
        ("", "Bool", "true"),
        ("", "Int in 0 through 256", "0"),
        ("", "Int in -1 through 255", "0"),
        ("", "Int at least 0", "0"),
        ("type Code = Int\n\n", "Code", "0"),
    ] {
        let found = exits(prefix, ret, value);
        let codes: Vec<_> = found.iter().map(|d| d.code).collect();
        assert_eq!(codes, ["L075"], "{ret}");
        assert_eq!(
            found[0].help.as_deref(),
            Some("use Nothing or Int in 0 through 255"),
            "{ret}"
        );
    }
    let codes: Vec<_> = exits("", "Int in 0 through 255", "256")
        .iter()
        .map(|d| d.code)
        .collect();
    assert_eq!(codes, ["L024"]);
}

#[test]
fn l076_literal_zero_divisor() {
    accepts(&main("  let n = 1\n  let q = n / 2"));
    rejects(&main("  let n = 1\n  let q = n / 0"), "L076");
}

// The one diagnostic of `f`, whose body is `body` after an `Int` parameter `n`, and the text its
// span covers. `f` is never called, and its example returns before `body`.
#[track_caller]
fn guaranteed_fault(body: &str) -> (String, String) {
    let source = format!(
        "type Small = Int in 1 through 10\n\nconst zero = 0\nconst top = 9223372036854775807\n\nfn f(n: Int, a: Small) -> Int\n  pure\n  example \"one\"\n    n: 1\n    a: 1\n    -> 0\n  end\n\n  if n == 1\n    return 0\n  end\n{body}\n  return 0\nend fn f\n\n{}",
        main("")
    );
    let root = package(&[("m.lf", &source)]);
    let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    assert_eq!(d.len(), 1, "{body}\n{d:?}");
    let text = d[0].to_string();
    // The line under the source line marks the span
    let lines: Vec<&str> = text.lines().collect();
    let carets = lines.iter().find(|l| l.contains('^')).unwrap();
    let start = carets.find('^').unwrap();
    let shown = lines[lines.iter().position(|l| l == carets).unwrap() - 1];
    let covered = &shown[start..=carets.rfind('^').unwrap()];
    (lines[0].to_owned(), covered.to_owned())
}

#[test]
fn l040_an_operation_that_always_overflows() {
    for (body, header, span) in [
        (
            "  let last = 9223372036854775807\n  let x = last + 1",
            "`+` always overflows: the result is 9223372036854775808",
            "last + 1",
        ),
        (
            "  let x = top + a",
            "`+` always overflows: the result is 9223372036854775808 through 9223372036854775817",
            "top + a",
        ),
        (
            "  let x = -top - 1 - a",
            "`-` always overflows: the result is -9223372036854775818 through -9223372036854775809",
            "-top - 1 - a",
        ),
        (
            "  let x = top * -2",
            "`*` always overflows: the result is -18446744073709551614",
            "top * -2",
        ),
        (
            "  let bottom = -top - 1\n  let x = -bottom",
            "`-` always overflows: the result is 9223372036854775808",
            "-bottom",
        ),
        (
            "  let bottom = -top - 1\n  let x = abs(bottom)",
            "`abs` always overflows: the result is 9223372036854775808",
            "abs(bottom)",
        ),
        (
            "  let bottom = -top - 1\n  let x = bottom / -1",
            "`/` always overflows: the result is 9223372036854775808",
            "bottom / -1",
        ),
        (
            "  let bottom = -top - 1\n  let x = bottom % -1",
            "`%` always overflows: the quotient is 9223372036854775808",
            "bottom % -1",
        ),
        (
            "  var x: Int at least 1 = 1\n  set x += 9223372036854775807",
            "`+` always overflows: the result is 9223372036854775808 through 18446744073709551614",
            "9223372036854775807",
        ),
    ] {
        let want = (format!("L040: {header}"), span.to_owned());
        assert_eq!(guaranteed_fault(body), want, "{body}");
    }
}

#[test]
fn l076_a_divisor_that_is_always_zero() {
    for (body, span) in [
        ("  let x = n / zero", "zero"),
        ("  let x = n % zero", "zero"),
        ("  let z = 0\n  let x = n / z", "z"),
        ("  let x = n % (zero * a)", "zero * a"),
        ("  let x = n / -0", "-0"),
    ] {
        let want = ("L076: division by zero".to_owned(), span.to_owned());
        assert_eq!(guaranteed_fault(body), want, "{body}");
    }
}

#[test]
fn a_guaranteed_fault_is_the_only_report() {
    // Nothing around the expression reports: not the bound, the operators, or a later use
    let (header, _) = guaranteed_fault(
        "  let x: Small = max(a: (top + 1) * 2 / zero, b: 3)\n  let y: Small = x + 1",
    );
    assert!(header.starts_with("L040: `+`"), "{header}");
    let (header, _) = guaranteed_fault("  let x = -(n / zero)\n  let y: Small = x");
    assert!(header.starts_with("L076"), "{header}");
    // A comptime root is not also evaluated
    for (root, code) in [("9223372036854775807 + 1", "L040"), ("1 / 0", "L076")] {
        rejects(&with(&format!("const x = {root}\n\n"), ""), code);
        rejects(&main(&format!("  let x = comptime({root})")), code);
    }
}

#[test]
fn an_operation_that_may_succeed_is_accepted() {
    accepts(&ranged("  let x = n + 1\n  let y = n / d\n  let z = -n"));
    // An annotation or a `var` says not to reason from the value
    accepts(&ranged(
        "  if n == 0\n    let last: Int = 9223372036854775807\n    let x = last + 1\n    var zero = 0\n    let y = n / zero\n  end",
    ));
}

// A pure function the comptime tests fold: `double(n)` is `n + n`
const DOUBLE: &str = "fn double(n: Int) -> Int\n  pure\n  example \"two\"\n    n: 2\n    -> 4\n  end\n\n  return n + n\nend fn double\n\n";

#[test]
fn consts_and_comptime_fold() {
    // File-level, imported, inner, a `comptime` call, and a bound, each folding a user call
    accepts(&format!(
        "{DOUBLE}const four = double(2)\n\n{}",
        main("  let x: Int = four + 1")
    ));
    accepts(&format!(
        "{DOUBLE}{}",
        main("  const six = double(3)\n  let x = six + comptime double(4)")
    ));
    accepts(&format!(
        "{DOUBLE}type Small = Int in 1 through comptime double(4)\n\n{}",
        main("  let s: Small = 8")
    ));
    rejects(
        &format!(
            "{DOUBLE}type Small = Int in 1 through double(4)\n\n{}",
            main("  let s: Small = 9")
        ),
        "L024",
    );
    // A const declared after its use, and a bound that calls a function declared after it
    accepts(&format!(
        "{}\nconst late: Int = 3\n",
        main("  let x = late")
    ));
    accepts(&format!(
        "type Small = Int in 1 through double(4)\n\n{DOUBLE}"
    ));
    // A body checked for a bound uses a sum declared after both
    accepts(
        "type Small = Int in 1 through pick()\n\nfn pick() -> Int\n  pure\n  example \"e\"\n    -> 4\n  end\n\n  return match Go(4)\n    Go(n) -> n\n    Stop -> 1\n  end\nend fn pick\n\ntype Step\n  Go(Int)\n  Stop\nend type Step\n",
    );
    assert_eq!(
        codes_of(&[
            ("a.lf", &format!("{DOUBLE}const four: Int = double(2)\n")),
            (
                "b.lf",
                &format!("import four from \"a\"\n\n{}", main("  let x = four"))
            )
        ]),
        Vec::<&str>::new()
    );
    // The declared type checks the initializer
    rejects("const t: Text = 1\n", "L020");
}

#[test]
fn a_body_folds_a_call_into_an_earlier_module() {
    // `a` is checked first, so its bodies are done before `b`'s `main` folds `double`
    let body = "  const six = double(3)\n  let x = comptime double(4)\n  log(\"{six} {x}\")";
    let root = package(&[
        ("a.lf", DOUBLE),
        (
            "b.lf",
            &format!("import double from \"a\"\n\n{}", main(body)),
        ),
    ]);
    let program = link(&[root], &Options::default()).unwrap();
    let dump = crate::tir::dump(&program);
    let main_fn = &dump[dump.find("(fn \"main\"").unwrap()..];
    assert!(
        main_fn.contains("(let \"x\" (range 8 8) (int 8 : int))"),
        "{main_fn}"
    );
    assert!(main_fn.contains("(log"), "{main_fn}");
}

#[test]
fn l025_const_effects() {
    rejects("const x\n  reads clock\n  = 1\n", "L025");
    rejects("const x\n  writes db\n  = 1\n", "L025");
    // A pure const cannot call a `reads clock` function
    rejects(
        "fn now() -> Int\n  reads clock\n  example \"e\"\n    clock: [1]\n    -> 1\n  end\n\n  return clock.now()\nend fn now\n\nconst t = now()\n",
        "L025",
    );
    // `http_get` needs `reads net`, on a declaration that may have it
    rejects("const x = http_get(\"http://x\")\n", "L025");
    rejects(
        "const x: Text\n  reads fs\n  = http_get(\"http://x\") or fail \"down\"\n",
        "L025",
    );
    rejects(
        &main(
            "  match http_get(\"http://x\")\n    Ok(_) -> log(\"up\")\n    Err(_) -> log(\"down\")\n  end",
        ),
        "L025",
    );
}

// None of these opens a socket: the URL is refused first
#[test]
fn http_get_is_a_prelude_function() {
    accepts(
        "const why: Bool\n  reads net\n  = match http_get(url: \"http://x\")\n    Err(NetUnavailable(\"not https\")) -> true\n    Err(NetUnavailable(_)) -> false\n    Err(BadStatus(_)) -> false\n    Ok(_) -> false\n  end\n\nexample \"why\"\n  -> why\nend\n",
    );
    // `NetError` is closed, `BadStatus` has an `Int`, and the argument is one `Text`
    let net = |init: &str| format!("const x: Bool\n  reads net\n  = {init}\n");
    rejects(
        &net(
            "match http_get(\"http://x\")\n    Err(NetUnavailable(_)) -> true\n    Ok(_) -> false\n  end",
        ),
        "L031",
    );
    accepts("const e: NetError = BadStatus(404)\n");
    rejects("const e: NetError = BadStatus(\"404\")\n", "L020");
    rejects(
        &net("match http_get(1)\n    Err(_) -> true\n    Ok(_) -> false\n  end"),
        "L020",
    );
    rejects(
        &net("match http_get()\n    Err(_) -> true\n    Ok(_) -> false\n  end"),
        "L028",
    );
}

#[test]
fn l058_help_is_the_last_provider_failure_of_the_root() {
    let help = |source: &str| {
        let root = package(&[("m.lf", source)]);
        let Err(Error::Diagnostics(d)) = check(&[root], &Options::default()) else {
            panic!("{source}")
        };
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].code, "L058");
        d[0].help.clone()
    };
    for (effect, init, expected) in [
        (
            "reads net",
            "http_get(\"http://x\") or fail \"down\"",
            "http_get: not https: the URL does not start with https://",
        ),
        (
            "reads fs",
            "fs.read(\"nope.txt\") or fail \"down\"",
            "fs.read: not found: nope.txt",
        ),
        // The text is data: it cannot write a line, or a control code, of its own
        (
            "reads fs",
            "fs.read(\"a\\nb\") or fail \"down\"",
            "fs.read: not found: a\\nb",
        ),
    ] {
        let source = format!("const x: Text\n  {effect}\n  = {init}\n");
        assert_eq!(help(&source).as_deref(), Some(expected));
    }
    assert_eq!(
        help(
            "const x: List<Column>\n  reads catalog\n  = catalog.columns(\"t\") or fail \"down\"\n"
        )
        .as_deref(),
        Some("catalog.columns: `[db] url` is not set in lingua.toml")
    );
    // No operation failed in this root
    assert_eq!(help("comptime\n  assert 1 == 2, \"broken\"\nend\n"), None);
}

#[test]
fn l060_runtime_values_in_comptime_contexts() {
    rejects(
        &format!("{DOUBLE}{}", main("  let n = 1\n  const m = double(n)")),
        "L060",
    );
    rejects(
        &format!(
            "{DOUBLE}{}",
            main("  let n = 1\n  let m = comptime double(n)")
        ),
        "L060",
    );
    rejects(
        "fn now() -> Int\n  reads clock\n  example \"e\"\n    clock: [1]\n    -> 1\n  end\n\n  const t = clock.now()\n  return t\nend fn now\n",
        "L060",
    );
}

#[test]
fn l061_comptime_cycles() {
    rejects("const a: Int = b\nconst b: Int = a\n", "L061");
    rejects("const a: Int = a + 1\n", "L061");
    rejects(
        "const a: Int = f()\n\nfn f() -> Int\n  pure\n  example \"e\"\n    -> 1\n  end\n\n  return a\nend fn f\n",
        "L061",
    );
    let root = package(&[("m.lf", "const a: Int = b\nconst b: Int = a\n")]);
    let Err(Error::Diagnostics(d)) = check(&[root], &Options::default()) else {
        panic!()
    };
    assert_eq!(d[0].summary, "comptime dependency cycle: `a` -> `b` -> `a`");
}

#[test]
fn l062_let_and_var_in_a_comptime_context() {
    rejects("example \"e\"\n  let x = 1\n  -> x == 1\nend\n", "L062");
    rejects("example \"e\"\n  var x = 1\n  -> x == 1\nend\n", "L062");
    accepts("example \"e\"\n  const x = 1\n  -> x == 1\nend\n");
    // Not inside an ordinary function a comptime root calls
    accepts(&format!(
        "{DOUBLE}const six = twice(3)\n\nfn twice(n: Int) -> Int\n  pure\n  example \"e\"\n    n: 1\n    -> 2\n  end\n\n  let m = double(n)\n  return m\nend fn twice\n"
    ));
}

#[test]
fn package_example_rules() {
    rejects("example \"e\"\n  -> 1\nend\n", "L055");
    rejects("example \"e\"\n  return 1\n  -> true\nend\n", "L012");
    // May call pure functions, not `reads` ones
    accepts(&format!(
        "{DOUBLE}example \"e\"\n  -> double(2) == 4\nend\n"
    ));
    rejects(
        "fn now() -> Int\n  reads clock\n  example \"e\"\n    clock: [1]\n    -> 1\n  end\n\n  return clock.now()\nend fn now\n\nexample \"e\"\n  -> now() == 1\nend\n",
        "L025",
    );
}

#[test]
fn what_is_not_supported_yet_is_per_declaration() {
    let nested = "type S\n  Stop\n  Go(Result<Int, Text>)\nend type S\n\nfn two() -> Int\n  pure\n  example \"e\"\n    -> 3\n  end\n\n  var s: S = Stop\n  while s is Go(Ok(_))\n    set s = Stop\n  end\n  return 2\nend fn two\n\n";
    // The rest of the module still checks and runs its examples
    let wrong =
        "fn one() -> Int\n  pure\n  example \"e\"\n    -> 2\n  end\n\n  return 1\nend fn one\n";
    // ...but not the examples of the function with the unsupported loop, or of one that calls it
    let leans = "fn three() -> Int\n  pure\n  example \"e\"\n    -> 0\n  end\n\n  return two() + 1\nend fn three\n\n";
    assert_eq!(
        codes(&format!("{nested}{leans}{wrong}")),
        [super::NOT_YET, "L043"]
    );
}

// A const that has no value is reported once, not again at each use
#[test]
fn a_failed_provider_const_is_one_diagnostic() {
    let url = "const url: Text\n  reads net\n  = http_get(\"http://x\") or fail \"down\"\n\n";
    assert_eq!(codes(&format!("{url}{}", main("  log(url)"))), ["L058"]);
}

#[test]
fn bound_synthesis_adopts_where_the_spec_says() {
    // max restores Cents; `/` and `%` bounds; a loop index as a static index
    accepts(&with(
        CENTS,
        "  let n: Int = -5\n  let c: Cents = max(a: 0, b: n)\n  let d: Int in 0 through 9 = c % 10\n  for i in 0 until 2\n    let x = [\"a\", \"b\"][i]\n  end",
    ));
    rejects(
        &with(CENTS, "  let n: Int = -5\n  let c: Cents = n - 1"),
        "L023",
    );
}

#[test]
fn out_of_order_arguments_are_bound_in_source_order() {
    use crate::tir::{TirBody, TirExpr, TirKind, TirStmt};
    let noisy = "fn noisy(n: Int) -> Int\n  pure\n  example \"e\"\n    n: 1\n    -> 1\n  end\n\n  log(\"{n}\")\n  return n\nend fn noisy\n\n";
    let diff = "fn diff(a: Int, b: Int) -> Int\n  pure\n  example \"e\"\n    a: 3\n    b: 1\n    -> 2\n  end\n\n  return a - b\nend fn diff\n\n";
    // The initializer of `let d = CALL` in `main`
    let initializer = |call: &str| -> TirExpr {
        let body = format!("  let d = {call}\n  log(\"{{d}}\")");
        let source = format!("{noisy}{diff}{}", main(&body));
        let mut program = link(&[package(&[("m.lf", &source)])], &Options::default()).unwrap();
        let main_id = program.main;
        let module = program.modules.pop().unwrap();
        let f = module
            .functions
            .into_iter()
            .find(|f| f.id == main_id)
            .unwrap();
        let TirBody::Stmts(mut stmts) = f.body else {
            panic!("main has statements")
        };
        let TirStmt::Let(_, e) = stmts.remove(0) else {
            panic!("main starts with the let")
        };
        e
    };
    // `n` in `noisy(n)`
    let noisy_arg = |e: &TirExpr| match &e.kind {
        TirKind::Call(_, args) => match args[..] {
            [
                TirExpr {
                    kind: TirKind::Int(n),
                    ..
                },
            ] => n,
            _ => panic!("noisy takes one literal"),
        },
        _ => panic!("expected a call of noisy"),
    };
    let local = |e: &TirExpr| match e.kind {
        TirKind::Local(id) => id,
        _ => panic!("expected a temporary"),
    };
    // In parameter order, or out of order but moving only a literal: a plain call
    for call in ["diff(a: noisy(3), b: noisy(1))", "diff(b: 1, a: noisy(3))"] {
        assert!(
            matches!(initializer(call).kind, TirKind::Call(..)),
            "{call}"
        );
    }
    // Out of order: `b`'s argument is bound first, and the call takes the temporaries as `a, b`
    let TirKind::Let(binds, call) = initializer("diff(b: noisy(1), a: noisy(3))").kind else {
        panic!("expected the arguments bound first")
    };
    assert_eq!(
        binds.iter().map(|(_, e)| noisy_arg(e)).collect::<Vec<_>>(),
        [1, 3]
    );
    let TirKind::Call(_, args) = &call.kind else {
        panic!("expected the call last")
    };
    assert_eq!(
        args.iter().map(local).collect::<Vec<_>>(),
        [binds[1].0, binds[0].0]
    );
}

// ---- generative types, package `comptime` blocks, and the provider cache

const COLUMNS: &str = "[Column(name: \"id\", sql_type: \"integer\"), Column(name: \"name\", sql_type: \"text\"), Column(name: \"active\", sql_type: \"boolean\")]";

// A generative `type Row` with effect `effect` and body `body` (indented by the caller)
fn generative(effect: &str, body: &str) -> String {
    format!("type Row\n  {effect}\n  comptime\n{body}\n  end\nend type Row\n\n")
}

fn cache_of(root: &std::path::Path, key: &str) -> Option<String> {
    std::fs::read_to_string(root.join("provided").join(format!("{key}.lf"))).ok()
}

fn check_with(root: &std::path::Path, cache: super::Cache) -> Vec<&'static str> {
    let options = Options {
        cache,
        ..Options::default()
    };
    diagnostics(check(&[root.to_path_buf()], &options).map(|_| ()))
        .iter()
        .map(|d| d.code)
        .collect()
}

#[test]
fn a_generative_type_is_an_ordinary_product_to_the_rest_of_the_module() {
    let row = generative(
        "pure",
        &format!("    return record_from_columns({COLUMNS})"),
    );
    let uses = "fn label(r: Row) -> Text\n  pure\n  example \"e\"\n    r: Row(id: 1, name: \"a\", active: true)\n    -> \"a\"\n  end\n\n  return r.name\nend fn label\n";
    let root = package(&[("m.lf", &format!("{row}{uses}"))]);
    assert_eq!(check_with(&root, super::Cache::Default), Vec::<&str>::new());
    assert_eq!(
        cache_of(&root, "m").as_deref(),
        Some("type Row\n  id: Int\n  name: Text\n  active: Bool\nend type Row\n")
    );
    // The `comptime` line is optional, and the body may call ordinary functions and consts
    accepts(&format!(
        "{DOUBLE}const k = double(2)\n\ntype P\n  pure\n  return record_from_columns([Column(name: \"n{{k}}\", sql_type: \"int4\")])\nend\nend type P\n"
    ));
    // A field that does not exist is the usual diagnostic at the use
    rejects(
        &format!("{row}const r = Row(id: 1, nom: \"a\", active: true)\n"),
        "L028",
    );
}

#[test]
fn record_from_columns_failures_abort_the_check_with_l058() {
    for (columns, message) in [
        ("[]", "no columns"),
        (
            "[Column(name: \"x\", sql_type: \"json\")]",
            "unknown sql type",
        ),
        (
            "[Column(name: \"end\", sql_type: \"text\")]",
            "bad column name",
        ),
        (
            "[Column(name: \"x\", sql_type: \"text\"), Column(name: \"x\", sql_type: \"text\")]",
            "duplicate column",
        ),
    ] {
        let source = generative(
            "pure",
            &format!("    return record_from_columns({columns})"),
        );
        let root = package(&[("m.lf", &source)]);
        let Err(Error::Diagnostics(d)) = check(std::slice::from_ref(&root), &Options::default())
        else {
            panic!("{columns} checked clean")
        };
        assert_eq!(
            d.iter().map(|d| d.code).collect::<Vec<_>>(),
            ["L058"],
            "{columns}"
        );
        assert!(
            d[0].summary.contains(&format!("\"{message}\"")),
            "{}",
            d[0].summary
        );
        assert_eq!(cache_of(&root, "m"), None);
    }
    rejects(&generative("pure", "    fail \"no schema\""), "L058");
}

#[test]
fn generative_body_rules() {
    // Falling off the body, or returning something other than a `Type`
    rejects(&generative("pure", "    const x = 1"), "L012");
    rejects(&generative("pure", "    return 1"), "L020");
    // `let` and `var` are `L062`; `provide` is `L067` here
    rejects(
        &generative(
            "pure",
            &format!("    let c = {COLUMNS}\n    return record_from_columns(c)"),
        ),
        "L062",
    );
    rejects(
        &generative(
            "pure",
            &format!(
                "    provide X = record_from_columns({COLUMNS})\n    return record_from_columns({COLUMNS})"
            ),
        ),
        "L067",
    );
    // The effect clause: no function effect, no user resource
    for effect in ["reads clock", "reads db", "writes db"] {
        rejects(
            &generative(
                effect,
                &format!("    return record_from_columns({COLUMNS})"),
            ),
            "L025",
        );
    }
    // `Type` is comptime only: a runtime call is `L063`, and so is a runtime use of a const
    // holding one, which a comptime context may use
    rejects(
        &main(&format!("  let t = record_from_columns({COLUMNS})")),
        "L063",
    );
    let t = format!("const t = record_from_columns({COLUMNS})\n\n");
    rejects(&with(&t, "  let u = t"), "L063");
    accepts(&format!(
        "{t}{}",
        generative("pure", "    const u = t\n    return u")
    ));
}

#[test]
fn package_comptime_blocks_provide_types() {
    let block = format!(
        "comptime\n  pure\n  provide A = record_from_columns({COLUMNS})\n  provide B = record_from_columns([Column(name: \"b\", sql_type: \"bool\")])\nend\n\n"
    );
    let uses = "const b = B(b: true)\n";
    let root = package(&[("m.lf", &format!("{block}{uses}"))]);
    assert_eq!(check_with(&root, super::Cache::Default), Vec::<&str>::new());
    assert_eq!(
        cache_of(&root, "m").as_deref(),
        Some(
            "type A\n  id: Int\n  name: Text\n  active: Bool\nend type A\n\ntype B\n  b: Bool\nend type B\n"
        )
    );
    // The effect is optional; `return` is `L012`; a `provide` nested in a statement is `L067`
    accepts(&format!(
        "comptime\n  provide A = record_from_columns({COLUMNS})\nend\n"
    ));
    rejects(
        &format!("comptime\n  return record_from_columns({COLUMNS})\nend\n"),
        "L012",
    );
    rejects(
        &format!(
            "comptime\n  if true\n    provide A = record_from_columns({COLUMNS})\n  end\nend\n"
        ),
        "L067",
    );
    rejects("comptime\n  reads clock\n  log(\"x\")\nend\n", "L025");
    rejects("comptime\n  provide A = 1\nend\n", "L020");
    rejects("comptime\n  assert 1 == 2, \"broken\"\nend\n", "L058");
    // `provide` anywhere else is `L067`
    rejects(
        &main(&format!("  provide A = record_from_columns({COLUMNS})")),
        "L067",
    );
}

#[test]
fn reads_fs_reads_under_the_source_root() {
    let row = generative(
        "reads fs",
        "    const text = fs.read(\"cols.txt\") or fail \"no columns file\"\n    return record_from_columns([Column(name: trim(text), sql_type: \"text\")])",
    );
    let root = package(&[("m.lf", &row), ("cols.txt", "label\n")]);
    assert_eq!(check_with(&root, super::Cache::Default), Vec::<&str>::new());
    assert_eq!(
        cache_of(&root, "m").as_deref(),
        Some("type Row\n  label: Text\nend type Row\n")
    );
    // A file-level const may read too; its errors are the prelude's `FsError`
    let consts = "const text: Text\n  reads fs\n  = fs.read(\"cols.txt\") or fail \"missing\"\n\nconst missing: Bool\n  reads fs\n  = match fs.read(\"nope.txt\")\n    Err(NotFound(\"nope.txt\")) -> true\n    Ok(_) -> false\n    Err(_) -> false\n  end\n\nconst escapes: Bool\n  reads fs\n  = match fs.read(\"../cols.txt\")\n    Err(EscapesRoot(_)) -> true\n    Ok(_) -> false\n    Err(_) -> false\n  end\n\nexample \"text\"\n  -> text == \"label\\n\"\nend\n\nexample \"missing\"\n  -> missing\nend\n\nexample \"escapes\"\n  -> escapes\nend\n";
    let root = package(&[("c.lf", consts), ("cols.txt", "label\n")]);
    assert_eq!(check_with(&root, super::Cache::Default), Vec::<&str>::new());
    // `fs.read` needs `reads fs`: not in a pure const
    rejects("const t = fs.read(\"x\")\n", "L025");
}

#[test]
fn the_cache_policy() {
    let row = generative(
        "pure",
        &format!("    return record_from_columns({COLUMNS})"),
    );
    let expanded = "type Row\n  id: Int\n  name: Text\n  active: Bool\nend type Row\n";
    let edited = "type Row\n  other: Text\nend type Row\n";
    let root = package(&[("m.lf", &row)]);
    // Offline with no cache: one `L071` per missing declaration, even a pure one, and
    // nothing written
    assert_eq!(check_with(&root, super::Cache::Offline), ["L071"]);
    assert_eq!(cache_of(&root, "m"), None);
    // The default writes it; later checks reuse it without running the body
    assert_eq!(check_with(&root, super::Cache::Default), Vec::<&str>::new());
    assert_eq!(cache_of(&root, "m").as_deref(), Some(expanded));
    std::fs::write(root.join("provided/m.lf"), edited).unwrap();
    for policy in [super::Cache::Default, super::Cache::Offline] {
        assert_eq!(check_with(&root, policy), Vec::<&str>::new());
        assert_eq!(cache_of(&root, "m").as_deref(), Some(edited));
    }
    // ...and what it reuses is what the module sees
    let uses = format!("{row}const r = Row(other: \"x\")\n");
    let reuse = package(&[("m.lf", &uses)]);
    std::fs::create_dir_all(reuse.join("provided")).unwrap();
    std::fs::write(reuse.join("provided/m.lf"), edited).unwrap();
    assert_eq!(
        check_with(&reuse, super::Cache::Default),
        Vec::<&str>::new()
    );
    // Refresh reruns it and replaces the entry
    assert_eq!(check_with(&root, super::Cache::Refresh), Vec::<&str>::new());
    assert_eq!(cache_of(&root, "m").as_deref(), Some(expanded));
    // A failed provider leaves the cache file alone
    let failing = generative("pure", "    return record_from_columns([])");
    std::fs::write(root.join("m.lf"), failing).unwrap();
    assert_eq!(check_with(&root, super::Cache::Refresh), ["L058"]);
    assert_eq!(cache_of(&root, "m").as_deref(), Some(expanded));
}

// ---- `sum_from_variants` and `record_from_fields`

// `type Name` built by `builder` over `items` (the list's elements, comma-separated)
fn built(name: &str, builder: &str, items: &str) -> String {
    format!(
        "type {name}\n  pure\n  comptime\n    return {builder}([{items}])\n  end\nend type {name}\n\n"
    )
}

// `t` as a `TypeExpr` value: `Nothing` for no payload, a bare name, or `type(...)`
fn type_value(t: &str) -> String {
    if t.is_empty() {
        "Nothing".into()
    } else if t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        t.into()
    } else {
        format!("type({t})")
    }
}

fn variant(name: &str, payload: &str) -> String {
    format!(
        "SumVariant(name: \"{name}\", payload: {})",
        type_value(payload)
    )
}

fn field(name: &str, ty: &str) -> String {
    format!(
        "RecordField(name: \"{name}\", field_type: {})",
        type_value(ty)
    )
}

fn promo() -> String {
    let variants = [
        variant("NoPromo", ""),
        variant("PercentOff", "Int in 1 through 100"),
        variant("AmountOff", "Cents"),
    ];
    built("Promo", "sum_from_variants", &variants.join(", "))
}

fn offer() -> String {
    let fields = [
        field("id", "Int"),
        field("price", "Cents"),
        field("quantity", "Int in 1 through 100"),
        field("promo", "Promo"),
    ];
    built("Offer", "record_from_fields", &fields.join(", "))
}

const OFF: &str = "fn off(p: Promo) -> Text\n  pure\n  example \"none\"\n    p: NoPromo\n    -> \"none\"\n  end\n  example \"percent\"\n    p: PercentOff(5)\n    -> \"5%\"\n  end\n\n  return match p\n    NoPromo -> \"none\"\n    PercentOff(n) -> \"{n}%\"\n    AmountOff(c) -> \"{c}\"\n  end\nend fn off\n";

#[test]
fn the_promo_and_offer_fixtures_are_an_ordinary_sum_and_product() {
    let promo_lf = format!("import Cents from \"money\"\n\n{}{}{OFF}", promo(), offer());
    let importer = "import Offer, Promo from \"promo\"\n\nfn label(o: Offer) -> Text\n  pure\n  example \"amount\"\n    o: Offer(id: 1, price: 50, quantity: 2, promo: AmountOff(7))\n    -> \"2 x 50 less 7\"\n  end\n\n  let off = match o.promo\n    NoPromo -> \"0\"\n    PercentOff(n) -> \"{n}%\"\n    AmountOff(c) -> \"{c}\"\n  end\n  return \"{o.quantity} x {o.price} less {off}\"\nend fn label\n";
    let root = package(&[
        ("money.lf", CENTS),
        ("promo.lf", &promo_lf),
        ("use.lf", importer),
    ]);
    assert_eq!(check_with(&root, super::Cache::Default), Vec::<&str>::new());
    assert_eq!(
        cache_of(&root, "promo").as_deref(),
        Some(
            "type Promo\n  NoPromo\n  PercentOff(Int in 1 through 100)\n  AmountOff(Cents)\nend type Promo\n\ntype Offer\n  id: Int\n  price: Cents\n  quantity: Int in 1 through 100\n  promo: Promo\nend type Offer\n"
        )
    );
    // The same from the cache, without running a body
    assert_eq!(check_with(&root, super::Cache::Offline), Vec::<&str>::new());
    // A match missing a generated variant is the usual `L030`
    let partial = "import Promo from \"promo\"\n\nfn f(p: Promo) -> Int\n  pure\n  example \"e\"\n    p: NoPromo\n    -> 0\n  end\n\n  return match p\n    NoPromo -> 0\n    PercentOff(_) -> 1\n  end\nend fn f\n";
    std::fs::write(root.join("use.lf"), partial).unwrap();
    let missing = check_with(&root, super::Cache::Default);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert_ne!(missing[0], "L011");
}

#[test]
fn the_builders_fail_with_l058_and_the_spec_messages() {
    let cases = [
        ("sum_from_variants", String::new(), "no variants"),
        ("sum_from_variants", variant("Ok", ""), "bad variant name"),
        (
            "sum_from_variants",
            format!("{}, {}", variant("A", ""), variant("A", "Int")),
            "duplicate variant",
        ),
        ("record_from_fields", String::new(), "no fields"),
        ("record_from_fields", field("end", "Int"), "bad field name"),
        (
            "record_from_fields",
            format!("{}, {}", field("a", "Int"), field("a", "Text")),
            "duplicate field",
        ),
    ];
    for (builder, items, message) in cases {
        let root = package(&[("m.lf", &built("T", builder, &items))]);
        let Err(Error::Diagnostics(d)) = check(std::slice::from_ref(&root), &Options::default())
        else {
            panic!("{items} checked clean")
        };
        assert_eq!(
            d.iter().map(|d| d.code).collect::<Vec<_>>(),
            ["L058"],
            "{items}"
        );
        assert!(
            d[0].summary.contains(&format!("\"{message}\"")),
            "{}",
            d[0].summary
        );
        assert_eq!(cache_of(&root, "m"), None);
    }
}

// The one diagnostic of `source`, which must point at `type T`'s name on line 1
#[track_caller]
fn at_the_generated_name(source: &str, code: &str) {
    let root = package(&[("m.lf", source)]);
    let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    assert_eq!(
        d.iter().map(|d| d.code).collect::<Vec<_>>(),
        [code],
        "{source}"
    );
    let text = d[0].to_string();
    assert!(text.contains("m.lf:1:6\n"), "{text}");
}

// The one diagnostic of `source`, which must point at the builder argument on line 4
#[track_caller]
fn at_the_argument(source: &str, code: &str) {
    let root = package(&[("m.lf", source)]);
    let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    assert_eq!(
        d.iter().map(|d| d.code).collect::<Vec<_>>(),
        [code],
        "{source}"
    );
    let text = d[0].to_string();
    assert!(text.contains("m.lf:4:"), "{text}");
}

#[test]
fn a_builder_argument_resolves_where_it_is_written() {
    // The code of the same type in a written field, at the argument, before the body runs
    let rest = "fn f() -> Int\n  pure\n  example \"e\"\n    -> 1\n  end\n\n  return 1\nend fn f\n";
    for (text, code) in [
        ("Centz", "L011"),
        ("List<Centz>", "L011"),
        ("Int in 1 through 1 / 0", "L076"),
        ("Int in 5 through 1", "L024"),
        ("List<Int, Int>", "L028"),
    ] {
        rejects(&format!("type T\n  x: {text}\nend type T\n\n{rest}"), code);
        at_the_argument(
            &format!(
                "{}{rest}",
                built("T", "record_from_fields", &field("x", text))
            ),
            code,
        );
        at_the_argument(
            &format!(
                "{}{rest}",
                built("T", "sum_from_variants", &variant("X", text))
            ),
            code,
        );
    }
    // A string where a `TypeExpr` is expected says to write the type itself
    at_the_argument(
        &built(
            "T",
            "sum_from_variants",
            "SumVariant(name: \"A\", payload: \"Int\")",
        ),
        "L020",
    );
    // A bound folds in the module: consts, functions
    accepts(&format!(
        "const top = 9\n\n{}",
        built(
            "T",
            "record_from_fields",
            &field("x", "Int in 1 through top + 1")
        )
    ));
}

#[test]
fn a_generative_body_is_checked_on_a_cache_hit() {
    let source = built("T", "sum_from_variants", &variant("A", "Centz"));
    let root = package(&[("m.lf", &source)]);
    std::fs::create_dir_all(root.join("provided")).unwrap();
    std::fs::write(root.join("provided/m.lf"), "type T\n  A(Int)\nend type T\n").unwrap();
    for cache in [super::Cache::Default, super::Cache::Offline] {
        assert_eq!(check_with(&root, cache), ["L011"], "{cache:?}");
    }
}

// `promos.lf` from docs/types-as-values.md: a helper that builds variants and fields
const PROMOS: &str = "import Cents from \"money\"\n\nfn amount_off(name: Text) -> SumVariant\n  pure\n  example \"pays in cents\"\n    name: \"AmountOff\"\n    -> SumVariant(name: \"AmountOff\", payload: Cents)\n  end\n\n  return SumVariant(name: name, payload: Cents)\nend fn amount_off\n\nfn list_field(name: Text, element: TypeExpr) -> RecordField\n  pure\n  example \"a list of ints\"\n    name: \"lines\"\n    element: Int\n    -> RecordField(name: \"lines\", field_type: type(List<Int>))\n  end\n\n  return RecordField(name: name, field_type: type(List<unquote(element)>))\nend fn list_field\n";

fn shop(imports: &str) -> String {
    format!(
        "{imports}\ntype Promo\n  pure\n  comptime\n    return sum_from_variants([\n      SumVariant(name: \"NoPromo\", payload: Nothing),\n      amount_off(\"AmountOff\"),\n    ])\n  end\nend type Promo\n"
    )
}

#[test]
fn l079_a_generated_declaration_names_a_type_its_module_cannot_see() {
    let root = package(&[
        ("money.lf", CENTS),
        ("promos.lf", PROMOS),
        ("shop.lf", &shop("import amount_off from \"promos\"\n")),
    ]);
    let d = diagnostics(check(std::slice::from_ref(&root), &Options::default()).map(|_| ()));
    assert_eq!(d.iter().map(|d| d.code).collect::<Vec<_>>(), ["L079"]);
    let text = d[0].to_string();
    assert!(
        text.starts_with(
            "L079: `type Promo` names `Cents`, which shop.lf cannot see\n  --> shop.lf:3:6\n"
        ),
        "{text}"
    );
    assert!(
        text.ends_with("= help: import Cents from \"money\"\n"),
        "{text}"
    );
    let shop_source = std::fs::read_to_string(root.join("shop.lf")).unwrap();
    assert_eq!(d[0].edits.len(), 1);
    assert_eq!(d[0].edits[0].path, "shop.lf");
    assert_eq!(d[0].edits[0].title, "import Cents from \"money\"");
    assert_eq!(
        apply(&shop_source, &d[0].edits[0]),
        format!("import Cents from \"money\"\n{shop_source}")
    );
    assert_eq!(cache_of(&root, "shop"), None);
    // With the import, it expands under the module's spelling
    let imports = "import Cents from \"money\"\nimport amount_off from \"promos\"\n";
    std::fs::write(root.join("shop.lf"), shop(imports)).unwrap();
    assert_eq!(check_with(&root, super::Cache::Default), Vec::<&str>::new());
    assert_eq!(
        cache_of(&root, "shop").as_deref(),
        Some("type Promo\n  NoPromo\n  AmountOff(Cents)\nend type Promo\n")
    );
    // A name bound to a different type in the module is `L079` too
    let own = "import amount_off from \"promos\"\n\ntype Cents = Int at least 5\n";
    std::fs::write(root.join("shop.lf"), shop(own)).unwrap();
    assert_eq!(check_with(&root, super::Cache::Refresh), ["L079"]);
    // A helper's `type(List<unquote(element)>)` keeps the caller's element
    std::fs::write(
        root.join("shop.lf"),
        "import list_field from \"promos\"\n\ntype Line\n  n: Int\nend type Line\n\ntype Order\n  pure\n  comptime\n    return record_from_fields([list_field(\"lines\", Line)])\n  end\nend type Order\n",
    )
    .unwrap();
    assert_eq!(check_with(&root, super::Cache::Refresh), Vec::<&str>::new());
    assert_eq!(
        cache_of(&root, "shop").as_deref(),
        Some("type Order\n  lines: List<Line>\nend type Order\n")
    );
}

#[test]
fn a_generated_variant_that_clashes_is_l017() {
    for name in ["OutOfRange", "Column", "f", "T"] {
        at_the_generated_name(
            &format!(
                "{}fn f() -> Int\n  pure\n  example \"e\"\n    -> 1\n  end\n\n  return 1\nend fn f\n",
                built("T", "sum_from_variants", &variant(name, ""))
            ),
            "L017",
        );
    }
    // ...and so does one of another generated sum
    let a = built("A", "sum_from_variants", &variant("X", ""));
    let b = built("B", "sum_from_variants", &variant("X", ""));
    rejects(&format!("{a}{b}"), "L017");
}

#[test]
fn generated_types_may_be_recursive_and_name_each_other() {
    let tree = built(
        "Tree",
        "sum_from_variants",
        &[variant("Leaf", "Int"), variant("Node", "List<Tree>")].join(", "),
    );
    let forest = built(
        "Forest",
        "record_from_fields",
        &field("trees", "List<Tree>"),
    );
    let sum = "fn total(t: Tree) -> Int\n  pure\n  example \"leaf\"\n    t: Leaf(3)\n    -> 3\n  end\n\n  return match t\n    Leaf(n) -> n\n    Node(_) -> 0\n  end\nend fn total\n";
    accepts(&format!("{tree}{forest}{sum}"));
    // A record that refers to itself through a list, and a block that provides two types,
    // one naming the other
    accepts(&built(
        "Node",
        "record_from_fields",
        &[field("v", "Int"), field("kids", "List<Node>")].join(", "),
    ));
    accepts(&format!(
        "comptime\n  pure\n  provide A = sum_from_variants([{}])\n  provide B = record_from_fields([{}])\nend\n\nconst b = B(a: Hit(1))\n",
        variant("Hit", "Int"),
        field("a", "A")
    ));
}

#[test]
fn the_builders_are_comptime_only() {
    rejects(
        &main(&format!(
            "  let t = sum_from_variants([{}])",
            variant("A", "")
        )),
        "L063",
    );
    rejects(
        &main(&format!(
            "  let t = record_from_fields([{}])",
            field("a", "Int")
        )),
        "L063",
    );
    // Each product's two fields have distinct types, so positional construction is legal
    accepts(&built(
        "T",
        "sum_from_variants",
        "SumVariant(\"A\", Nothing), SumVariant(\"B\", Int)",
    ));
}

// ---- macros: `quote`, `unquote`, and the splice

fn corpus(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/corpus")
            .join(name),
    )
    .unwrap()
}

// `assert_nonzero` from the normative `assert.lf`: a statement macro
fn nonzero() -> String {
    let assert = corpus("assert.lf");
    let end = assert.find("end fn assert_nonzero\n").unwrap();
    format!("{}end fn assert_nonzero\n\n", &assert[..end])
}

// An expression macro
const TWICE: &str = "fn twice(value: Expr) -> Expr\n  pure\n  example \"doubles\"\n    value: quote(2)\n    -> quote(2 + 2)\n  end\n\n  return quote(unquote(value) + unquote(value))\nend fn twice\n\n";

#[test]
fn assert_lf_checks_clean() {
    assert_eq!(
        codes_of(&[("assert.lf", &corpus("assert.lf"))]),
        Vec::<&str>::new()
    );
}

#[test]
fn the_function_example_compares_trees() {
    // A wrong expected tree fails the example
    let wrong = corpus("assert.lf").replacen("assert 1 != 0", "assert 2 != 0", 1);
    assert_eq!(codes_of(&[("assert.lf", &wrong)]), ["L043"]);
    accepts(TWICE);
    rejects(&TWICE.replace("-> quote(2 + 2)", "-> quote(2 + 3)"), "L043");
}

#[test]
fn a_package_example_splices_its_comptime_call() {
    let nonzero = nonzero();
    accepts(&format!(
        "{nonzero}example \"one\"\n  comptime assert_nonzero(1)\n  -> true\nend\n"
    ));
    // The marker is redundant in a comptime context
    accepts(&format!(
        "{nonzero}example \"one\"\n  assert_nonzero(1)\n  -> true\nend\n"
    ));
    rejects(
        &format!(
            "{nonzero}example \"one\"\n  comptime assert_nonzero(1)\n  -> exception \"nonzero\"\nend\n"
        ),
        "L059",
    );
}

#[test]
fn a_splice_runs_in_a_runtime_body() {
    let nonzero = nonzero();
    // The argument is the caller's AST: `n`, not its value
    accepts(&format!(
        "{nonzero}{TWICE}fn f(n: Int) -> Int\n  pure\n  example \"three\"\n    n: 3\n    -> 6\n  end\n  example \"zero\"\n    n: 0\n    -> exception \"nonzero\"\n  end\n\n  comptime assert_nonzero(n)\n  let d = comptime twice(n)\n  return d\nend fn f\n"
    ));
}

#[test]
fn l063_expr_and_type_are_comptime_only() {
    let nonzero = nonzero();
    // A runtime call without `comptime`
    rejects(&with(&nonzero, "  assert_nonzero(1)"), "L063");
    // `Expr` as a runtime type, and `quote` in a runtime body
    rejects(
        "fn f(e: Expr) -> Int\n  pure\n  example \"e\"\n    e: quote(1)\n    -> 1\n  end\n\n  return 1\nend fn f\n",
        "L063",
    );
    rejects(&main("  let e = quote(1)"), "L063");
    // A function that returns `Type` is a comptime context too
    let mk = format!(
        "fn mk() -> Type\n  pure\n  example \"e\"\n    -> record_from_columns({COLUMNS})\n  end\n\n  return record_from_columns({COLUMNS})\nend fn mk\n\n"
    );
    accepts(&format!("{mk}{}", generative("pure", "    return mk()")));
    rejects(&with(&mk, "  let t = mk()"), "L063");
}

#[test]
fn l062_let_in_a_macro_body() {
    rejects(
        "fn m() -> Expr\n  pure\n  example \"e\"\n    -> quote(1)\n  end\n\n  let x = quote(1)\n  return x\nend fn m\n",
        "L062",
    );
}

#[test]
fn l064_a_statement_in_an_expression_slot() {
    rejects(
        "fn bad() -> Expr\n  pure\n  example \"e\"\n    -> quote(1)\n  end\n\n  const s = quote(\n    fail \"x\"\n  )\n  return quote(1 + unquote(s))\nend fn bad\n",
        "L064",
    );
}

#[test]
fn l065_splice_kind_mismatch() {
    let nonzero = nonzero();
    rejects(
        &with(&nonzero, "  let x = comptime assert_nonzero(1)"),
        "L065",
    );
    rejects(&with(TWICE, "  comptime twice(1)"), "L065");
}

#[test]
fn l066_unquote_outside_quote() {
    rejects(
        "fn m(value: Expr) -> Expr\n  pure\n  example \"e\"\n    value: quote(1)\n    -> quote(1)\n  end\n\n  return unquote(value)\nend fn m\n",
        "L066",
    );
}

#[test]
fn splices_are_hygienic() {
    // The quote's `t` is a fresh binder: it does not clash with, or capture, the caller's
    // `t`, and two splices get two binders
    let positive = "fn positive(value: Expr) -> Expr\n  pure\n  example \"loops\"\n    value: quote(1)\n    -> quote(\n      for t in 0 until 1\n        assert 1 > t, \"positive\"\n      end\n    )\n  end\n\n  return quote(\n    for t in 0 until 1\n      assert unquote(value) > t, \"positive\"\n    end\n  )\nend fn positive\n\n";
    accepts(&format!(
        "{positive}fn f(t: Int) -> Int\n  pure\n  example \"five\"\n    t: 5\n    -> 5\n  end\n  example \"zero\"\n    t: 0\n    -> exception \"positive\"\n  end\n\n  comptime positive(t)\n  comptime positive(t)\n  return t\nend fn f\n"
    ));
}

// A macro `m` over one `Expr` parameter `value`, whose body is `return quote(template)`; its
// example passes `1`, and `expected` is the tree it builds
fn macro_of(template: &str, expected: &str) -> String {
    format!(
        "fn m(value: Expr) -> Expr\n  pure\n  example \"e\"\n    value: quote(1)\n    -> quote({expected})\n  end\n\n  return quote({template})\nend fn m\n\n"
    )
}

const SIZE: &str =
    "fn size() -> Int\n  pure\n  example \"seven\"\n    -> 7\n  end\n\n  return 7\nend fn size\n\n";

// `template` with `unquote(value)` as the macro's argument in its own example
fn same_macro(template: &str) -> String {
    macro_of(template, &template.replace("unquote(value)", "1"))
}

#[test]
fn a_quote_binder_covers_only_its_own_scope() {
    // `size` is a binder in one branch and the macro module's function in its sibling, and in
    // the binder's own initializer
    let branches = same_macro(
        "\n    if unquote(value) == 1\n      let size = size()\n      log(\"{size}\")\n    else\n      log(\"{size()}\")\n    end\n  ",
    );
    accepts(&with(&format!("{SIZE}{branches}"), "  comptime m(2)"));
    // The same spelling bound in both branches
    let both = same_macro(
        "\n    if unquote(value) == 1\n      let t = 1\n      log(\"{t}\")\n    else\n      let t = \"b\"\n      log(t)\n    end\n  ",
    );
    accepts(&with(&both, "  let t = 1\n  comptime m(t)"));
    // A loop's bound is outside its binder's scope
    let bound = same_macro(
        "\n    for size in unquote(value) until size()\n      log(\"{size}\")\n    end\n  ",
    );
    accepts(&with(&format!("{SIZE}{bound}"), "  comptime m(2)"));
    // Match arms, each with its own pattern binder
    let arms = same_macro(
        "\n    for i in 0 until 1\n      let n = match int_in(\"{unquote(value)}\", 1 through 9)\n        Ok(size) -> \"{size}\"\n        Err(_) -> \"{size()}\"\n      end\n      log(n)\n    end\n  ",
    );
    accepts(&with(&format!("{SIZE}{arms}"), "  comptime m(2)"));
    // A use after the binder's scope ends is `L011` on the macro, not at the splice
    let d = only(&macro_of(
        "\n    for i in 0 until 1\n      if i == 0\n        let tmp = i\n      end\n      log(\"{tmp}\")\n    end\n  ",
        "1",
    ));
    assert_eq!((d.code, d.span.unwrap().start.line), ("L011", 13));
}

#[test]
fn a_macros_locals_are_on_the_quotes_scope_stack() {
    // The quote's binder is innermost, so it hides the parameter in its body
    let hides = same_macro("\n    for value in 0 until 2\n      log(\"{value}\")\n    end\n  ");
    accepts(&with(&hides, "  comptime m(2)"));
    // ...and outside its body the parameter is what the name means: not the module's, not
    // the caller's, and not the binder
    let source = with(
        &macro_of(
            "\n    for value in 0 until value\n      log(\"{value}\")\n    end\n  ",
            "1",
        ),
        "  let value = 2\n  comptime m(value)",
    );
    let d = only(&source);
    assert_eq!(d.span.unwrap().start.line, 9);
    assert!(d.summary.contains("the macro's local `value`"), "{d}");
    assert!(d.summary.contains("unquote(value)"), "{d}");
}

#[test]
fn a_quote_inside_a_quote_is_its_own_template() {
    // The inner `unquote` belongs to the inner quote and the one inside it to the outer
    let nest = macro_of(
        "quote(unquote(unquote(value)) + 1)",
        "quote(unquote(1) + 1)",
    );
    let user = "const tree = comptime m(quote(2))\n\nfn get() -> Expr\n  pure\n  example \"sum\"\n    -> quote(2 + 1)\n  end\n\n  return tree\nend fn get\n";
    accepts(&format!("{nest}{user}"));
    rejects(&format!("{nest}{}", user.replace("2 + 1", "2 + 2")), "L043");
    // Names in the inner quote resolve on the macro's scope too: `size` is not imported here
    let lib = format!(
        "{SIZE}{}",
        macro_of(
            "quote(\n    for t in 0 until size()\n      log(\"{t}\")\n    end\n  )",
            "quote(\n    for t in 0 until size()\n      log(\"{t}\")\n    end\n  )",
        )
    );
    assert_eq!(
        codes_of(&[
            ("lib.lf", &lib),
            (
                "user.lf",
                "import m from \"lib\"\n\nconst tree = comptime m(2)\n"
            ),
        ]),
        Vec::<&str>::new()
    );
    rejects(&macro_of("quote(nope())", "1"), "L011");
    // An inner binder is not in scope in the inner `unquote`, which is the outer template's
    rejects(
        &macro_of(
            "quote(\n    for t in 0 until 1\n      log(unquote(t))\n    end\n  )",
            "1",
        ),
        "L011",
    );
}

#[test]
fn a_quoted_free_name_resolves_on_the_macros_scope() {
    let lib = "fn helper() -> Int\n  pure\n  example \"one\"\n    -> 1\n  end\n\n  return 1\nend fn helper\n\nfn call_helper() -> Expr\n  pure\n  example \"quotes\"\n    -> quote(helper())\n  end\n\n  return quote(helper())\nend fn call_helper\n";
    // `helper` is not imported here, and the caller's `helper` is a local
    let user = "import call_helper from \"lib\"\n\nfn g(helper: Int) -> Int\n  pure\n  example \"e\"\n    helper: 5\n    -> 1\n  end\n\n  return comptime call_helper()\nend fn g\n";
    assert_eq!(
        codes_of(&[("lib.lf", lib), ("user.lf", user)]),
        Vec::<&str>::new()
    );
    // An unresolved name is `L011` on the macro
    rejects(
        "fn m() -> Expr\n  pure\n  example \"e\"\n    -> quote(1)\n  end\n\n  return quote(nope())\nend fn m\n",
        "L011",
    );
}

#[test]
fn a_macro_is_not_emitted() {
    let source = format!("{}{}", nonzero(), main("  comptime assert_nonzero(1)"));
    let program = link(&[package(&[("m.lf", &source)])], &Options::default()).unwrap();
    let names: Vec<&str> = program
        .modules
        .iter()
        .flat_map(|m| &m.functions)
        .map(|f| program.symbols[f.id as usize].name.as_str())
        .collect();
    assert_eq!(names, ["main"]);
}

// The one diagnostic of `source`
#[track_caller]
fn only(source: &str) -> Diagnostic {
    let root = package(&[("m.lf", source)]);
    let mut d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
    assert_eq!(d.len(), 1, "{source}\n{d:?}");
    d.remove(0)
}

// A function that returns a `TypeExpr` it writes as `value`
fn returns_type(value: &str, expected: &str) -> String {
    format!(
        "fn money_type() -> TypeExpr\n  pure\n  example \"e\"\n    -> {expected}\n  end\n\n  return {value}\nend fn money_type\n\n"
    )
}

#[test]
fn a_bare_type_name_is_a_type_expr_in_every_comptime_context() {
    // Consts, annotated or not, over builtin, declared, and prelude types
    accepts(&format!(
        "{CENTS}{SUM}const a = Cents\nconst b: TypeExpr = Int\nconst c: List<TypeExpr> = [Cents, Light, Nothing, BoundsError]\nconst d = [Cents, Text]\nconst e: TypeExpr = a\n\n{}",
        main("  const inner: TypeExpr = Cents")
    ));
    // Both kinds of example, and the body of a function that returns one
    accepts(&format!(
        "{CENTS}fn same(t: TypeExpr) -> TypeExpr\n  pure\n  example \"cents\"\n    t: Cents\n    -> Cents\n  end\n\n  return t\nend fn same\n\nexample \"names a type\"\n  const t = same(Cents)\n  -> true\nend\n"
    ));
    // A generative body and a const from a function call
    accepts(&format!(
        "{CENTS}{}const t = money_type()\n\n{}",
        returns_type("Cents", "Cents"),
        generative(
            "pure",
            &format!("    const u: TypeExpr = Cents\n    return record_from_columns({COLUMNS})")
        )
    ));
}

#[test]
fn l063_a_bare_type_name_in_a_runtime_body() {
    let d = only(&with(CENTS, "  let t = Cents"));
    assert_eq!(
        (d.code, d.summary.as_str()),
        (
            "L063",
            "`Cents` here is a `TypeExpr`, which only exists at compile time"
        )
    );
    let start = d.span.unwrap().start;
    assert_eq!((start.line, start.column), (6, 11));
    // The enclosing expression reports nothing more
    for body in [
        "  let t = Int",
        "  let t = List",
        "  let t = TypeExpr",
        "  let b = Cents == Cents\n",
        "  log(Text)",
        "  Cents",
        "  let t: TypeExpr = Cents",
        "  let t = comptime Cents",
        "  let t: Int = comptime length([Cents]) + Cents",
    ] {
        assert!(
            codes(&with(CENTS, body)).iter().all(|c| *c == "L063"),
            "{body}: {:?}",
            codes(&with(CENTS, body))
        );
    }
    // A runtime use of a const that holds one, alone or in a list
    rejects(&with("const t = Int\n\n", "  let u = t"), "L063");
    rejects(&with("const ts = [Int, Text]\n\n", "  let u = ts"), "L063");
    // A runtime call of a function that returns one, a runtime parameter, a field
    rejects(
        &format!(
            "{CENTS}{}{}",
            returns_type("Cents", "Cents"),
            main("  let t = money_type()")
        ),
        "L063",
    );
    rejects(
        "fn f(t: TypeExpr) -> Int\n  pure\n  example \"e\"\n    t: Int\n    -> 1\n  end\n\n  return 1\nend fn f\n",
        "L063",
    );
    rejects("type R\n  t: TypeExpr\nend type R\n", "L063");
    // `quote(Cents)` is an `Expr`; its splice in a runtime body is a type name there
    let cents = format!(
        "{CENTS}fn cents() -> Expr\n  pure\n  example \"e\"\n    -> quote(Cents)\n  end\n\n  return quote(Cents)\nend fn cents\n\n"
    );
    accepts(&cents);
    rejects(&with(&cents, "  let t = comptime cents()"), "L063");
}

#[test]
fn a_type_name_gets_the_codes_of_a_written_type_where_it_is_written() {
    let d = only(&format!("{CENTS}const t: TypeExpr = Cnets\n"));
    assert_eq!(
        (d.code, d.summary.as_str()),
        ("L011", "unknown type `Cnets`")
    );
    let help = d.help.unwrap();
    assert!(
        help.contains("Cents") && !help.contains("trim"),
        "only types: {help}"
    );
    rejects("const t = List\n", "L028");
    rejects("const t: TypeExpr = Result\n", "L028");
    // A comptime-only type is not one a generated declaration could name
    rejects("const t = Expr\n", "L063");
    rejects("const t = TypeExpr\n", "L063");
    // A name that is not a type
    rejects("const n = 1\nconst t: TypeExpr = n\n", "L020");
    rejects("const t: TypeExpr = trim\n", "L020");
}

#[test]
fn l020_text_and_type_are_not_type_exprs() {
    let d = only("const t: TypeExpr = \"Int\"\n");
    assert_eq!(d.code, "L020");
    assert!(d.summary.contains("write the type itself"), "{}", d.summary);
    rejects(
        &format!("const t: TypeExpr = record_from_columns({COLUMNS})\n"),
        "L020",
    );
    rejects(&generative("pure", "    return Int"), "L020");
    rejects("const t: Int = Int\n", "L020");
    // No operation reads one
    rejects("const t = Int == Int\n", "L034");
    rejects("const t = \"{Int}\"\n", "L022");
    rejects("example \"e\"\n  Int\n  -> true\nend\n", "L029");
}

#[test]
fn type_exprs_in_examples_compare_by_symbol() {
    // Two types with one structure are different types
    let two = format!("{CENTS}type Grams = Int at least 0\n\n");
    accepts(&format!("{two}{}", returns_type("Cents", "Cents")));
    let d = only(&format!("{two}{}", returns_type("Cents", "Grams")));
    let text = d.to_string();
    assert!(text.contains("Cents") && text.contains("Grams"), "{text}");
}

#[test]
fn naming_a_type_does_not_expand_it() {
    // Each body names both types, neither of which is expanded yet
    let body = |name: &str| {
        format!(
            "type {name}\n  pure\n  comptime\n    const both = [Left, Right]\n    return record_from_columns({COLUMNS})\n  end\nend type {name}\n\n"
        )
    };
    accepts(&format!("{}{}", body("Left"), body("Right")));
}

#[test]
fn a_function_that_returns_a_type_expr_is_not_emitted() {
    let root = package(&[(
        "m.lf",
        &format!(
            "{CENTS}{}{}",
            returns_type("Cents", "Cents"),
            main("  log(\"hi\")")
        ),
    )]);
    let program = link(&[root], &Options::default()).unwrap();
    assert_eq!(program.modules[0].functions.len(), 1);
}

#[test]
fn the_tir_dump_prints_a_type_expr() {
    let source = format!(
        "{CENTS}const t = Cents\n\nexample \"two types\"\n  -> length([Cents, Int]) == 2\nend\n\n{}",
        main("  log(\"hi\")")
    );
    let program = link(&[package(&[("m.lf", &source)])], &Options::default()).unwrap();
    let text = crate::tir::dump(&program);
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    for want in [
        "(const \"t\" type-expr-ast)",
        "(type-expr (nominal \"Cents\") : type-expr-ast)",
        "(type-expr int : type-expr-ast)",
    ] {
        assert!(flat.contains(want), "{want}\n{text}");
    }
}

#[test]
fn a_const_type_expr_expands_as_written() {
    let source = format!("{CENTS}const t = Cents\n");
    let (text, d) = super::expand(
        &[package(&[("m.lf", &source)]).join("m.lf")],
        &Options::default(),
    )
    .unwrap();
    assert_eq!((text.as_str(), d), (source.as_str(), Vec::new()));
}

// ---- `type(...)` and the `unquote` type atom

// `list_of(t)`, which wraps the type it is given
const LIST_OF: &str = "fn list_of(t: TypeExpr) -> TypeExpr\n  pure\n  example \"ints\"\n    t: Int\n    -> type(List<Int>)\n  end\n\n  return type(List<unquote(t)>)\nend fn list_of\n\n";

#[test]
fn a_type_quote_is_a_type_expr_in_every_comptime_context() {
    accepts(&format!(
        "{CENTS}{SUM}const a = type(Cents)\nconst b: TypeExpr = type(Int in 1 through 100)\nconst c = [Cents, type(List<Light>), type(Result<Cents, BoundsError>)]\nconst d = type(\n  Int at least 0\n)\n\n{}",
        main("  const inner = type(List<Cents>)")
    ));
    // The body and the example of a function that returns one, and a generative body
    accepts(&format!(
        "{CENTS}{}{}",
        returns_type("type(List<Cents>)", "type(List<Cents>)"),
        generative(
            "pure",
            &format!("    const u = type(List<Cents>)\n    return record_from_columns({COLUMNS})")
        )
    ));
    // `type(Cents)` means `Cents`, and a bound is its folded integers
    accepts(&format!("{CENTS}{}", returns_type("type(Cents)", "Cents")));
    accepts(&returns_type(
        "type(Int in 1 through comptime length([1, 2]))",
        "type(Int in 2 - 1 through 2)",
    ));
    rejects(
        &returns_type("type(Int in 1 through 2)", "type(Int in 1 through 3)"),
        "L043",
    );
}

#[test]
fn l063_a_type_quote_in_a_runtime_body() {
    let d = only(&with(CENTS, "  let t = type(List<Cents>)"));
    assert_eq!(
        (d.code, d.summary.as_str()),
        (
            "L063",
            "`type(...)` here is a `TypeExpr`, which only exists at compile time"
        )
    );
    let start = d.span.unwrap().start;
    assert_eq!((start.line, start.column), (6, 11));
    // Neither its type nor the enclosing expression reports anything more
    rejects(&main("  let t = type(Nope)"), "L063");
    rejects(&main("  log(type(Int))"), "L063");
    rejects(&main("  type(Int)"), "L063");
    rejects(&main("  let t = comptime type(Int)"), "L063");
    // A comptime-only type inside one
    rejects("const t = type(List<Expr>)\n", "L063");
    rejects("const t = type(Result<Int, TypeExpr>)\n", "L063");
}

// A function that returns the comptime-only `ret`, built from `variant` and `field`
fn returns_builder(ret: &str, value: &str) -> String {
    format!(
        "fn make() -> {ret}\n  pure\n  example \"e\"\n    -> {value}\n  end\n\n  return {value}\nend fn make\n\n"
    )
}

#[test]
fn sum_variant_and_record_field_are_comptime_values() {
    let v = variant("A", "Int");
    let f = field("a", "Int");
    // Consts, alone and in lists, and `const` in a runtime body
    accepts(&format!(
        "const v = {v}\nconst f: RecordField = {f}\nconst vs: List<SumVariant> = [v]\n\n{}",
        main(&format!("  const inner = {v}"))
    ));
    // A function that returns one, or a list or result of them, has a comptime body and is
    // callable from a generative body
    for (ret, value) in [
        ("SumVariant", v.clone()),
        ("RecordField", f.clone()),
        ("List<SumVariant>", format!("[{v}]")),
        ("Result<RecordField, Text>", format!("Ok({f})")),
    ] {
        accepts(&returns_builder(ret, &value));
    }
    accepts(&format!(
        "{}type T\n  pure\n  comptime\n    return sum_from_variants(make())\n  end\nend type T\n",
        returns_builder("List<SumVariant>", &format!("[{v}]"))
    ));
    // A parameter in a function that returns one is comptime too
    accepts(
        "fn rename(v: SumVariant) -> SumVariant\n  pure\n  example \"e\"\n    v: SumVariant(name: \"A\", payload: Nothing)\n    -> SumVariant(name: \"A\", payload: Nothing)\n  end\n\n  return v\nend fn rename\n",
    );
}

#[test]
fn l063_sum_variant_and_record_field_are_comptime_only() {
    let v = variant("A", "Int");
    let f = field("a", "Int");
    // A runtime call of a function that returns one, alone or in a list or result
    for (ret, value) in [
        ("SumVariant", v.clone()),
        ("RecordField", f.clone()),
        ("List<SumVariant>", format!("[{v}]")),
        ("Result<RecordField, Text>", format!("Ok({f})")),
    ] {
        let d = only(&format!(
            "{}{}",
            returns_builder(ret, &value),
            main("  let t = make()")
        ));
        assert_eq!(
            (d.code, d.summary.as_str()),
            (
                "L063",
                format!("`make` returns `{ret}`, which only exists at compile time").as_str()
            )
        );
    }
    // Construction in a runtime body, and a runtime use of a const that holds one
    rejects(&main(&format!("  let t = {v}")), "L063");
    rejects(&main(&format!("  log({f}.name)")), "L063");
    rejects(&with(&format!("const v = {v}\n\n"), "  let u = v"), "L063");
    rejects(
        &with(&format!("const rs = [{f}]\n\n"), "  let u = rs"),
        "L063",
    );
    rejects(&main(&format!("  let t = comptime {v}")), "L063");
    // As a runtime type: a parameter, a field, a payload, a `let` annotation
    rejects(
        "fn f(v: SumVariant) -> Int\n  pure\n  example \"e\"\n    v: SumVariant(name: \"A\", payload: Nothing)\n    -> 1\n  end\n\n  return 1\nend fn f\n",
        "L063",
    );
    rejects("type R\n  f: RecordField\nend type R\n", "L063");
    rejects("type R\n  rs: List<RecordField>\nend type R\n", "L063");
    rejects("type S\n  V(SumVariant)\nend type S\n", "L063");
    // In a type, and as a type value
    rejects("const t = type(List<SumVariant>)\n", "L063");
    rejects("const t = RecordField\n", "L063");
    // `let` in the body of a function that returns one is `L062`
    rejects(
        &format!(
            "fn make() -> SumVariant\n  pure\n  example \"e\"\n    -> {v}\n  end\n\n  let n = \"A\"\n  return {v}\nend fn make\n"
        ),
        "L062",
    );
}

#[test]
fn l063_text_names_every_comptime_only_type() {
    let d = only("type R\n  f: SumVariant\nend type R\n");
    assert_eq!(d.code, "L063");
    let help = d.help.unwrap();
    for name in ["Expr", "Type", "TypeExpr", "SumVariant", "RecordField"] {
        assert!(help.contains(name), "{help}");
    }
    let meaning = super::catalog::explain("L063").unwrap();
    for name in ["`TypeExpr`", "`SumVariant`", "`RecordField`", "in a type"] {
        assert!(meaning.contains(name), "{meaning}");
    }
}

#[test]
fn a_type_quote_gets_the_codes_of_a_written_type_where_it_is_written() {
    let d = only(&format!("{CENTS}const t = type(List<Cnets>)\n"));
    assert_eq!(
        (d.code, d.summary.as_str()),
        ("L011", "unknown type `Cnets`")
    );
    assert_eq!(d.span.unwrap().start.column, 21);
    for (ty, code) in [
        ("List", "L028"),
        ("List<Int, Int>", "L028"),
        ("Result<Int>", "L028"),
        ("Cents<Int>", "L020"),
        ("trim", "L020"),
        ("Text at least 1", "L020"),
        ("Cents at least 1", "L020"),
        ("Int in 1 through \"a\"", "L020"),
        ("Int in 5 through 1", "L024"),
        ("Int at least 1 / 0", "L076"),
    ] {
        rejects(&format!("{CENTS}const t = type({ty})\n"), code);
    }
    // Text, `Type`, and other types do not mix with it
    rejects("const t: Int = type(Int)\n", "L020");
    rejects("const t = type(Int) == type(Int)\n", "L034");
    rejects("example \"e\"\n  type(Int)\n  -> true\nend\n", "L029");
}

#[test]
fn a_bound_in_a_type_quote_folds_at_its_site() {
    // Consts are in scope, file-level and inner
    accepts(&format!(
        "const top = 9\n\n{}",
        main("  const low = 1\n  const t = type(Int in low through top)")
    ));
    // A parameter is not known where the bound is checked
    rejects(
        "fn up_to(n: Int) -> TypeExpr\n  pure\n  example \"e\"\n    n: 9\n    -> type(Int in 1 through 9)\n  end\n\n  return type(Int in 1 through n)\nend fn up_to\n",
        "L060",
    );
    // A cycle through a const that the bound reads
    rejects("const n = length([type(Int at least n)])\n", "L061");
}

#[test]
fn a_type_quote_does_not_expand_the_types_it_names() {
    let body = |name: &str| {
        format!(
            "type {name}\n  pure\n  comptime\n    const both = type(Result<List<Left>, Right>)\n    return record_from_columns({COLUMNS})\n  end\nend type {name}\n\n"
        )
    };
    accepts(&format!("{}{}", body("Left"), body("Right")));
    // Nor does a bound on one, which is wrong whatever it expands to
    rejects(
        &generative(
            "pure",
            &format!(
                "    const t = type(Row at least 1)\n    return record_from_columns({COLUMNS})"
            ),
        ),
        "L020",
    );
}

#[test]
fn unquote_in_a_type_quote_inserts_a_type_expr() {
    accepts(LIST_OF);
    rejects(
        &LIST_OF.replace("-> type(List<Int>)", "-> type(List<Text>)"),
        "L043",
    );
    // Anywhere a type atom goes, of any `TypeExpr` expression, and through a call
    accepts(&format!(
        "{CENTS}{LIST_OF}const a = type(unquote(Cents))\nconst b = type(Result<unquote(list_of(a)), unquote(type(Int at least 1))>)\n\n{}",
        returns_type(
            "type(List<List<unquote(list_of(Cents))>>)",
            "type(List<List<List<Cents>>>)"
        )
    ));
    // Of anything else
    rejects("const t = type(List<unquote(1)>)\n", "L020");
    rejects("const t = type(unquote(quote(Int)))\n", "L020");
    let d = only("const t = type(unquote(\"Int\"))\n");
    assert_eq!(d.code, "L020");
    assert!(d.summary.contains("write the type itself"), "{}", d.summary);
    // A parameter needs `unquote`
    let d = only(&LIST_OF.replace("unquote(t)", "t"));
    assert_eq!(d.code, "L020");
    assert!(d.help.unwrap().contains("unquote(t)"));
}

#[test]
fn l020_a_bound_on_an_unquote_atom() {
    for bound in ["at least 1", "in 1 through 2"] {
        // Even one that is always `Int`: the base is not known where the bound is checked
        let d = only(&format!("const t = type(unquote(Int) {bound})\n"));
        assert_eq!(d.code, "L020");
        assert!(d.summary.contains("`unquote`"), "{}", d.summary);
        assert_eq!(d.span.unwrap().start.column, 16);
        rejects(
            &LIST_OF.replace(
                "type(List<unquote(t)>)",
                &format!("type(List<unquote(t)> {bound})"),
            ),
            "L020",
        );
    }
}

#[test]
fn l066_an_unquote_atom_outside_a_type_quote() {
    let d = only(&main("  let x: List<unquote(Int)> = []"));
    assert_eq!(
        (d.code, d.summary.as_str()),
        ("L066", "`unquote` outside `quote` or `type(...)`")
    );
    assert_eq!(d.span.unwrap().start.column, 15);
    rejects("type A = unquote(Int)\n", "L066");
    rejects("type A = unquote(Int) at least 1\n", "L066");
    rejects("type R\n  a: unquote(Int)\nend type R\n", "L066");
    rejects("const t: unquote(Int) = 1\n", "L066");
    let source = "fn f(a: unquote(Int)) -> Int\n  pure\n  example \"e\"\n    a: 1\n    -> 1\n  end\n\n  return 1\nend fn f\n";
    // An unresolved parameter type also fails the example that binds it
    assert_eq!(codes(source)[0], "L066");
    // An `unquote` in a bound is an expression, not a type atom
    rejects("const t = type(Int at least unquote(1))\n", "L066");
    // An annotation inside `quote`, reported at the macro even when nothing splices it
    let d = only(
        "fn bad(t: TypeExpr) -> Expr\n  pure\n  example \"e\"\n    t: Int\n    -> quote(1)\n  end\n\n  return quote(\n    let x: List<unquote(t)> = []\n  )\nend fn bad\n",
    );
    assert_eq!((d.code, d.span.unwrap().start.line), ("L066", 9));
}

#[test]
fn a_type_quote_inside_quote_is_checked_at_the_splice() {
    let lib = "type Cents = Int at least 0\n\nfn cents() -> Expr\n  pure\n  example \"e\"\n    -> quote(type(List<Cents>))\n  end\n\n  return quote(type(List<Cents>))\nend fn cents\n\nfn wrap(e: Expr) -> Expr\n  pure\n  example \"e\"\n    e: quote(Int)\n    -> quote(type(List<unquote(Int)>))\n  end\n\n  return quote(type(List<unquote(unquote(e))>))\nend fn wrap\n";
    // `Cents` is the macro module's; the caller does not import it
    let user = |body: &str| format!("import cents, wrap from \"lib\"\n\n{body}");
    let good = user("const t = comptime cents()\nconst u = comptime wrap(Text)\n");
    assert_eq!(
        codes_of(&[("lib.lf", lib), ("user.lf", &good)]),
        Vec::<&str>::new()
    );
    let bad = user(&main("  let t = comptime cents()"));
    assert_eq!(codes_of(&[("lib.lf", lib), ("user.lf", &bad)]), ["L063"]);
    // An unknown name in one is `L011` on the macro
    rejects(
        "fn m() -> Expr\n  pure\n  example \"e\"\n    -> quote(1)\n  end\n\n  return quote(type(Nope))\nend fn m\n",
        "L011",
    );
}

#[test]
fn a_type_built_by_recursion_stays_within_the_limits() {
    let grow = |body: &str, n: usize| {
        format!(
            "fn grow(t: TypeExpr, n: Int) -> TypeExpr\n  pure\n  example \"stop\"\n    t: Int\n    n: 0\n    -> Int\n  end\n\n  if n == 0\n    return t\n  end\n  return grow(type({body}), n - 1)\nend fn grow\n\nconst grown = grow(Int, {n})\n"
        )
    };
    accepts(&grow("List<unquote(t)>", 64));
    // A type nested deeper than source may be
    rejects(&grow("List<unquote(t)>", 65), "L047");
    // One that doubles at each step
    rejects(&grow("Result<unquote(t), unquote(t)>", 60), "L047");
}

#[test]
fn the_tir_dump_and_expand_print_a_type_quote() {
    let source = format!(
        "{CENTS}{LIST_OF}const pair = type(Result<Cents, Int in 1 through 9>)\n\nexample \"unquotes\"\n  -> length([type(Result<Int, unquote(list_of(pair))>)]) == 1\nend\n\n{}",
        main("  log(\"hi\")")
    );
    let root = package(&[("m.lf", &source)]);
    let program = link(std::slice::from_ref(&root), &Options::default()).unwrap();
    let text = crate::tir::dump(&program);
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    for want in [
        "(type-expr (result (nominal \"Cents\") (bound 1 9)) : type-expr-ast)",
        "(type-result (type-expr int : type-expr-ast) (call \"list_of\"",
    ] {
        assert!(flat.contains(want), "{want}\n{text}");
    }
    let (text, d) = super::expand(&[root.join("m.lf")], &Options::default()).unwrap();
    assert_eq!(d, Vec::new());
    for want in [
        "const pair = type(Result<Cents, Int in 1 through 9>)\n",
        "  return type(List<unquote(t)>)\n",
    ] {
        assert!(text.contains(want), "{want}\n{text}");
    }
}

// ---- `types_from_openapi` and `schema`

// `types_from_openapi` of an object `T` whose field `x` has the schema `x`, as Lingua source
fn openapi_of(x: &str) -> String {
    let spec = format!(
        r#"{{"components": {{"schemas": {{"T": {{"type": "object", "properties": {{"x": {x}}}, "required": ["x"]}}}}}}}}"#
    );
    format!("types_from_openapi({})", crate::eval::quote(&spec))
}

#[test]
fn schema_takes_one_type_of_a_module_type() {
    let int = openapi_of(r#"{"type": "integer"}"#);
    accepts(&generative(
        "pure",
        &format!("    return schema({int}, \"T\")"),
    ));
    // A module may be a const, and its value prints
    let module = format!("const spec = {int}\n\n");
    accepts(&format!(
        "{module}{}",
        generative("pure", "    return schema(spec, \"T\")")
    ));
    rejects(
        &generative("pure", &format!("    return schema({int}, \"U\")")),
        "L058",
    );
    // One type has no schemas to take
    rejects(
        &generative(
            "pure",
            &format!("    return schema(schema({int}, \"T\"), \"T\")"),
        ),
        "L058",
    );
    at_the_generated_name(&generative("pure", &format!("    return {int}")), "L073");
    rejects(&format!("comptime\n  provide A = {int}\nend\n"), "L073");
    // The document is text, and a `Type` is comptime only
    rejects(
        &generative("pure", "    return schema(\"{{}}\", \"T\")"),
        "L020",
    );
    rejects(&main(&format!("  let t = {int}")), "L063");
}

#[test]
fn a_ref_resolves_where_the_type_is_generated() {
    let own = openapi_of(r##"{"$ref": "#/components/schemas/T"}"##);
    // A schema the module does not declare, then a recursive type, legal as a written one is
    rejects(
        &generative("pure", &format!("    return schema({own}, \"T\")")),
        "L011",
    );
    accepts(&format!(
        "comptime\n  provide T = schema({own}, \"T\")\nend\n"
    ));
}

// ---- `type_from_text`: pending `TypeExpr` values

// A function that returns `type_from_text(s)`, with one example of `s` and its result
fn from_text(s: &str, expected: &str) -> String {
    format!(
        "fn from_text(s: Text) -> TypeExpr\n  pure\n  example \"e\"\n    s: {s}\n    -> {expected}\n  end\n\n  return type_from_text(s)\nend fn from_text\n\n"
    )
}

#[test]
fn type_from_text_is_a_pending_type_expr_compared_by_text() {
    // Two pending values are equal when their formatted text is
    accepts(&from_text(
        "\"Int in 1 through  100\"",
        "type_from_text(\"Int in 1 through 100\")",
    ));
    // A pending value never equals a resolved one
    rejects(&from_text("\"Int\"", "Int"), "L043");
    rejects(&from_text("\"Int\"", "type_from_text(\"Text\")"), "L043");
    // Text that is not exactly one `type-expr` fails
    for bad in [
        "\"\"",
        "\"Int Int\"",
        "\"List<\"",
        "\"Int in 1 through 100 crates\"",
    ] {
        accepts(&from_text(bad, "exception \"bad type text\""));
    }
    // It is comptime only, as every `TypeExpr` is
    rejects(&main("  let t = type_from_text(\"Int\")"), "L063");
}

#[test]
fn a_pending_value_resolves_where_the_type_is_generated() {
    let offer = "import Cents from \"money\"\n\ntype Offer\n  reads fs\n  comptime\n    const cap = fs.read(\"max_quantity.txt\") or fail \"limits unavailable\"\n    return record_from_fields([\n      RecordField(name: \"price\", field_type: Cents),\n      RecordField(name: \"quantity\", field_type: type_from_text(\"Int in 1 through {trim(cap)}\")),\n    ])\n  end\nend type Offer\n";
    let root = package(&[
        ("money.lf", CENTS),
        ("offer.lf", offer),
        ("max_quantity.txt", "100\n"),
    ]);
    assert_eq!(check_with(&root, super::Cache::Default), Vec::<&str>::new());
    assert_eq!(
        cache_of(&root, "offer").as_deref(),
        Some("type Offer\n  price: Cents\n  quantity: Int in 1 through 100\nend type Offer\n")
    );
    // A name in the text resolves in the declaring module, with a written type's codes at
    // the generated name
    let unknown = built(
        "T",
        "record_from_fields",
        "RecordField(name: \"x\", field_type: type_from_text(\"Cnets\"))",
    );
    at_the_generated_name(&format!("{unknown}{CENTS}"), "L011");
    at_the_generated_name(
        &format!(
            "{}fn f() -> Int\n  pure\n  example \"e\"\n    -> 1\n  end\n\n  return 1\nend fn f\n",
            built(
                "T",
                "sum_from_variants",
                "SumVariant(name: \"A\", payload: type_from_text(\"f\"))"
            )
        ),
        "L020",
    );
    // A helper's text resolves in the caller, so a type only the caller sees is fine
    let helper = "fn line_field() -> RecordField\n  pure\n  example \"e\"\n    -> RecordField(name: \"lines\", field_type: type_from_text(\"List<Line>\"))\n  end\n\n  return RecordField(name: \"lines\", field_type: type(List<unquote(type_from_text(\"Line\"))>))\nend fn line_field\n";
    let root = package(&[
        ("helper.lf", helper),
        (
            "m.lf",
            "import line_field from \"helper\"\n\ntype Line\n  n: Int\nend type Line\n\ntype Order\n  pure\n  comptime\n    return record_from_fields([line_field()])\n  end\nend type Order\n",
        ),
    ]);
    assert_eq!(check_with(&root, super::Cache::Default), Vec::<&str>::new());
    assert_eq!(
        cache_of(&root, "m").as_deref(),
        Some("type Order\n  lines: List<Line>\nend type Order\n")
    );
}

#[test]
fn bad_type_text_in_a_generative_body_is_l058_at_the_call() {
    let source = built(
        "T",
        "record_from_fields",
        "\n      RecordField(name: \"x\", field_type: type_from_text(\"two words\")),\n    ",
    );
    let root = package(&[("m.lf", &source)]);
    let d = diagnostics(check(std::slice::from_ref(&root), &Options::default()).map(|_| ()));
    assert_eq!(d.iter().map(|d| d.code).collect::<Vec<_>>(), ["L058"]);
    let text = d[0].to_string();
    assert!(text.contains("\"bad type text\""), "{text}");
    assert!(text.contains("at m.lf:5:42\n"), "{text}");
    assert_eq!(cache_of(&root, "m"), None);
}

#[test]
fn the_tir_dump_prints_a_pending_type_expr() {
    let source = format!(
        "const t = type_from_text(\"Int  at least 0\")\nconst u = type(List<unquote(t)>)\n\nexample \"pending\"\n  -> length([t, u]) == 2\nend\n\n{}",
        main("  log(\"hi\")")
    );
    let program = link(&[package(&[("m.lf", &source)])], &Options::default()).unwrap();
    let text = crate::tir::dump(&program);
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    for want in [
        "(type-expr (pending \"Int at least 0\") : type-expr-ast)",
        "(type-expr (pending \"List<Int at least 0>\") : type-expr-ast)",
    ] {
        assert!(flat.contains(want), "{want}\n{text}");
    }
}

// The dump of `source` from its first `let x`, on one line
fn dump_from_let_x(source: &str) -> String {
    let dump = crate::tir::dump(&super::link_source("m", source).unwrap());
    let flat = dump.split_whitespace().collect::<Vec<_>>().join(" ");
    flat[flat.find("(let \"x\"").unwrap()..].to_owned()
}

#[test]
fn exact_ranges_show_in_the_tir_beside_unchanged_types() {
    for (body, want) in [
        (
            "  let x = a + a",
            r#"(let "x" (range 2 20) (add (local "a" : (nominal "Small")) (local "a" : (nominal "Small")) : (bound 0 int-max) (range 2 20)))"#,
        ),
        (
            "  let x = -a",
            r#"(let "x" (range -10 -1) (neg (local "a" : (nominal "Small")) : int (range -10 -1)))"#,
        ),
        (
            "  let y = a - 1\n  let x = y",
            r#"(let "x" (range 0 9) (local "y" : int (range 0 9)))"#,
        ),
        (
            "  let x = limit - a",
            r#"(let "x" (range 40 49) (sub (int 50 : int) (local "a" : (nominal "Small")) : int (range 40 49)))"#,
        ),
        (
            "  let x = max(a: a, b: 3)",
            r#"(let "x" (call "max" (local "a" : (nominal "Small")) (int 3 : int) : (bound 3 10)))"#,
        ),
        (
            "  let x = max(a: a - 1, b: 3)",
            r#"(let "x" (range 3 9) (call "max""#,
        ),
        (
            "  let x = min(a: a, b: 3)",
            r#"(let "x" (call "min" (local "a" : (nominal "Small")) (int 3 : int) : (bound 1 3)))"#,
        ),
        // The type is `Int` if a lower bound is `INT_MIN`; the upper bound is in the range
        (
            "  let x = min(a: n, b: 3)",
            r#"(let "x" (range int-min 3) (call "min" (local "n" : int) (int 3 : int) : int (range int-min 3)))"#,
        ),
        ("  let x = abs(-a)", r#"(let "x" (range 1 10) (call "abs""#),
        // A literal is its own range, which the `let` keeps
        ("  let x = 5", r#"(let "x" (range 5 5) (int 5 : int))"#),
        // The type already says it
        ("  let x = n + n", r#"(let "x" (add (local "n" : int)"#),
        (
            "  let x = a",
            r#"(let "x" (local "a" : (nominal "Small")))"#,
        ),
        // An annotation and a `var` reset the range
        ("  let x: Int = a + a", r#"(let "x" (add "#),
        (
            "  let y: Int = a\n  let x = y",
            r#"(let "x" (local "y" : int))"#,
        ),
        (
            "  var y = a + a\n  let x = y",
            r#"(let "x" (local "y" : (bound 0 int-max)))"#,
        ),
    ] {
        let got = dump_from_let_x(&format!(
            "type Small = Int in 1 through 10\n\nconst limit = 50\n\nfn f(a: Small, n: Int) -> Int\n  pure\n  example \"one\"\n    a: 1\n    n: 1\n    -> 0\n  end\n\n{body}\n  return 0\nend fn f\n\n{}",
            main("")
        ));
        assert!(got.starts_with(want), "{body}\nwant {want}\ngot {got}");
    }
}

#[test]
fn a_for_binder_carries_its_exact_range() {
    let binder = |params: &str, header: &str| -> String {
        let source = format!(
            "fn f({params}) -> Int\n  pure\n  example \"zero\"\n    n: 1\n    -> 0\n  end\n\n  {header}\n    let x = i\n    log(\"{{x}}\")\n  end\n  return 0\nend fn f\n\n{}",
            main("")
        );
        let dump = dump_from_let_x(&source);
        dump[..dump.find(" (expr").unwrap()].to_owned()
    };
    let bounded = "n: Int in 1 through 50";
    assert_eq!(
        binder(bounded, "for i in 0 until n"),
        "(let \"x\" (range 0 49) (local \"i\" : (bound 0 int-max) (range 0 49)))"
    );
    assert_eq!(
        binder(bounded, "for i in -n until 3"),
        "(let \"x\" (range -50 2) (local \"i\" : int (range -50 2)))"
    );
    // A body that never runs, legal only for constants, keeps the type's range
    assert_eq!(
        binder(bounded, "const top = 3\n  for i in 5 until top"),
        "(let \"x\" (local \"i\" : (bound 5 int-max)))"
    );
}

// `f` with bounded parameters, whose body is `body` then `return 0`
fn ranged(body: &str) -> String {
    format!(
        "type Cents = Int at least 0\ntype Small = Int in 1 through 10\n\nconst limit = 50\n\nfn take(xs: List<Int at least 0>) -> Int\n  pure\n  example \"one\"\n    xs: [1]\n    -> 1\n  end\n\n  return length(xs)\nend fn take\n\nfn f(a: Small, b: Int in 1 through 10, d: Int in -4 through 4, c: Cents, n: Int) -> Int\n  pure\n  example \"one\"\n    a: 1\n    b: 1\n    d: 1\n    c: 1\n    n: 1\n    -> 0\n  end\n\n{body}\n  return 0\nend fn f\n\n{}",
        main("")
    )
}

// Each operator's exact range, and an `Int` name with that range
const RANGED: [(&str, i64, i64); 22] = [
    ("a + b", 2, 20),
    ("a - b", -9, 9),
    ("100 - a", 90, 99),
    ("a * d", -40, 40),
    ("-a", -10, -1),
    ("-d", -4, 4),
    ("a / 3", 0, 3),
    ("a / d", -10, 10),
    ("d / b", -4, 4),
    ("a % 100", 1, 10),
    ("n % d", -3, 3),
    ("max(a: d, b: 2)", 2, 4),
    ("max(a: a - 1, b: b - 2)", 0, 9),
    ("min(a: d, b: 2)", -4, 2),
    ("min(a: a - 1, b: b - 2)", -1, 8),
    ("abs(a)", 1, 10),
    ("abs(-a)", 1, 10),
    ("abs(d)", 0, 4),
    ("abs(a - b)", 0, 9),
    ("limit - a", 40, 49),
    ("(a + b) / 2", 1, 10),
    ("a - b + 9", 0, 18),
];

#[test]
fn elimination_reads_the_exact_range_of_every_operator() {
    for (e, lo, hi) in RANGED {
        for value in [e, "x"] {
            let bound = |lo: i64, hi: i64| {
                ranged(&format!(
                    "  let x = {e}\n  let y: Int in {lo} through {hi} = {value}"
                ))
            };
            accepts(&bound(lo, hi));
            rejects(&bound(lo + 1, hi), "L023");
            rejects(&bound(lo, hi - 1), "L023");
        }
    }
}

#[test]
fn adoption_reads_the_exact_range_of_every_operator() {
    for (e, lo, hi) in RANGED {
        let nominal = |lo: i64, hi: i64, body: &str| {
            format!("type T = Int in {lo} through {hi}\n\n{}", ranged(body))
        };
        let direct = format!("  let y: T = {e}");
        accepts(&nominal(lo, hi, &direct));
        rejects(&nominal(lo + 1, hi, &direct), "L023");
        rejects(&nominal(lo, hi - 1, &direct), "L023");
        // A name is not an adoption form, whatever its range
        let named = format!("  let x = {e}\n  let y: T = x");
        rejects(&nominal(lo, hi, &named), "L023");
    }
}

#[test]
fn an_exact_range_decides_in_every_checking_position() {
    for body in [
        // `set` and `+=`
        "  var x: Int in 0 through 20 = 0\n  set x = a + b",
        "  var x: Int in 0 through 20 = 0\n  set x += 0",
        // An element, an argument, a payload, and an arm
        "  let xs: List<Int in 2 through 20> = [a + b]",
        "  let m = take([b - 1, limit])",
        "  let r: Result<Int in 2 through 20, Text> = Ok(a + b)",
        "  let x: Small = match d\n    0 -> 1\n    _ -> (a + b) / 2\n  end",
        // A `for` binder, a `const`, and `length`
        "  for i in 0 until b\n    let y: Int in 0 through 9 = i\n  end",
        "  let y: Int in 50 through 50 = limit",
        "  let y: Int at least 1 = length([1]) + 1",
    ] {
        accepts(&ranged(body));
    }
    for body in [
        "  var x: Int in 0 through 20 = 0\n  set x += a",
        "  for i in 0 until b\n    let y: Int in 0 through 8 = i\n  end",
        // An annotation and a `var` reset the range
        "  let x: Int = a + b\n  let y: Int in 2 through 20 = x",
        "  var x = a + b\n  let y: Int in 2 through 20 = x",
        // The success range of `int_in` must equal the nominal's
        "  let y: Cents = int_in(n, 1 through 10) or return 0",
        // A `const` is a name
        "  let y: Cents = limit",
    ] {
        rejects(&ranged(body), "L023");
    }
}

#[test]
fn exact_ranges_change_no_type() {
    for body in [
        "  var x = 1 + 1\n  set x += 1",
        "  let xs = [a + 1, b + 2]\n  let ys: List<Int at least 0> = xs",
        "  let xs = [a + b]\n  let m = take(xs)",
        "  let x = [10, 20, 30][1 + 1] or fail \"no such element\"",
    ] {
        accepts(&ranged(body));
    }
}

#[test]
fn l023_prints_a_range_narrower_than_the_type() {
    for (body, want) in [
        (
            "  let y: Int in 0 through 5 = a - b",
            "implicit narrowing from `Int` (-9 through 9) to `Int in 0 through 5`",
        ),
        (
            "  let x = a + b\n  let y: Small = x",
            "implicit narrowing from `Int at least 0` (2 through 20) to `Small`",
        ),
        (
            "  let y: Small = n",
            "implicit narrowing from `Int` to `Small`",
        ),
        (
            "  let y: Int in 2 through 5 = a",
            "implicit narrowing from `Small` to `Int in 2 through 5`",
        ),
    ] {
        let root = package(&[("m.lf", &ranged(body))]);
        let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
        assert_eq!(d.len(), 1, "{body}");
        let text = d[0].to_string();
        assert!(text.contains(want), "{body}\n{text}");
        assert!(
            text.contains(
                "`max` / `min` / `abs` / `+` / binary or unary `-` / `*` / `/` / `%` whose exact range already fits"
            ),
            "{text}"
        );
    }
}

// ---- `L082`: statements that never run

#[test]
fn l082_follows_each_row_of_the_decided_condition_table() {
    // `b` is 1 through 10, `d` is -4 through 4, and `five` is 5. An always-false condition, an
    // always-true one, and neighbors that depend on the values
    for (never, always, open) in [
        ("b < 1", "b < 11", ["b < 2", "b < 10"]),
        ("b <= 0", "b <= 10", ["b <= 1", "b <= 9"]),
        ("b > 10", "b > 0", ["b > 9", "b > 1"]),
        ("b >= 11", "b >= 1", ["b >= 10", "b >= 2"]),
        ("d == 5", "five == 5", ["d == 4", "b == five"]),
        ("five != 5", "d != 5", ["d != 4", "b != five"]),
        // A literal on the left, two names, and arithmetic
        ("10 < b", "0 < b", ["9 < b", "1 < b"]),
        ("d >= five", "d < five", ["d >= n", "d < b"]),
        ("a + b == 21", "a + b >= 2", ["a + b == 20", "a + b > 2"]),
    ] {
        let ifs = |cond: &str| {
            let then = format!("  let five = 5\n  if {cond}\n    log(\"then\")\n");
            [
                ranged(&format!("{then}  end")),
                ranged(&format!("{then}  else\n    log(\"else\")\n  end")),
            ]
        };
        for source in ifs(never) {
            rejects(&source, "L082");
        }
        // Without an `else`, an `if` that always runs is redundant, not dead
        let [alone, with_else] = ifs(always);
        accepts(&alone);
        rejects(&with_else, "L082");
        for source in open.into_iter().flat_map(ifs) {
            accepts(&source);
        }
    }
}

#[test]
fn l082_reports_each_kind_of_dead_statement() {
    for (body, want) in [
        (
            "  if b > 10\n    return 1\n  end",
            "L082: `b > 10` is always false, so this block never runs\n  --> m.lf:27:6\n   |\n27 |   if b > 10\n   |      ^^^^^^\n   |\n   = help: `b` is 1 through 10; remove the block, or widen the type if the check is needed\n",
        ),
        (
            "  if c >= 0\n    log(\"then\")\n  else\n    log(\"else\")\n  end",
            "L082: `c >= 0` is always true, so its `else` never runs\n  --> m.lf:27:6\n   |\n27 |   if c >= 0\n   |      ^^^^^^\n   |\n   = help: `c` is at least 0; remove the `else`, or widen the type if the check is needed\n",
        ),
        (
            "  if a + 10 > b\n    fail \"always\"\n  end",
            "L082: `a + 10 > b` is always true, so the statements after this `if` never run\n  --> m.lf:27:6\n   |\n27 |   if a + 10 > b\n   |      ^^^^^^^^^^\n   |\n   = help: `a + 10` is 11 through 20 and `b` is 1 through 10; remove those statements, or widen the type if the check is needed\n",
        ),
        (
            "  for i in a until d - 3\n    log(\"{i}\")\n  end",
            "L082: `a until d - 3` is always empty, so this block never runs\n  --> m.lf:27:12\n   |\n27 |   for i in a until d - 3\n   |            ^^^^^^^^^^^^^\n   |\n   = help: `a` is 1 through 10 and `d - 3` is -7 through 1; remove the loop, or widen the type if the loop is needed\n",
        ),
        (
            "  if 1 > 2\n    log(\"never\")\n  end",
            "L082: `1 > 2` is always false, so this block never runs\n  --> m.lf:27:6\n   |\n27 |   if 1 > 2\n   |      ^^^^^\n   |\n   = help: remove the block\n",
        ),
    ] {
        let root = package(&[("m.lf", &ranged(body))]);
        let d = diagnostics(check(&[root], &Options::default()).map(|_| ()));
        let text: String = d.iter().map(ToString::to_string).collect();
        assert_eq!(text, want, "{body}");
    }
}

#[test]
fn l082_needs_statements_that_are_dead() {
    for body in [
        // Nothing follows the `if` in its block, and the path around the block is live
        "  if n > 1\n    if b > 0\n      return 1\n    end\n  end",
        "  for i in 0 until n\n    if i >= 0\n      return 0\n    end\n  end",
        // The `if` always runs and falls through
        "  if b > 0\n    if n > 1\n      return 1\n    end\n  end",
        // Nothing is written in the block
        "  if b > 10\n  end",
        "  for i in 5 until 5\n  end",
        // One value is left
        "  for i in 9 until a\n    log(\"{i}\")\n  end",
    ] {
        accepts(&ranged(body));
    }
    // A dead block is still checked, and is dead at any depth
    let nested = "  for i in 0 until n\n    if b > 10\n      let x: Int = \"text\"\n    end\n  end";
    assert_eq!(codes(&ranged(nested)), ["L082", "L020"]);
}

#[test]
fn l082_exempts_constants_macros_asserts_and_bools() {
    let twice = "fn cap(n: Int) -> Int\n  pure\n  example \"one\"\n    n: 1\n    -> 1\n  end\n\n  return n\nend fn cap\n\n";
    let body = |body: &str| format!("{twice}{}", ranged(body));
    for exempt in [
        // At least one `const` and no runtime name
        "  if limit > 60\n    log(\"big\")\n  end",
        "  if limit * 2 == max(a: limit, b: 3)\n    log(\"same\")\n  end",
        "  const level = 0\n  if level > 1\n    log(\"debug\")\n  end",
        "  if limit > 1\n    log(\"on\")\n  else\n    log(\"off\")\n  end",
        "  if limit > 1\n    return 0\n  end",
        "  if comptime cap(limit) > 60\n    log(\"big\")\n  end",
        "  for i in limit until 50\n    log(\"{i}\")\n  end",
        // `assert` has no branch, and a `Bool` has no range
        "  if n > 1\n    assert b > 0, \"positive\"\n    assert b > 10, \"big\"\n  end",
        "  let on = b > 10\n  if on\n    log(\"on\")\n  end",
        "  if (b > 10) == true\n    log(\"on\")\n  end",
        // An annotation and a `var` reset the range, and an `if` narrows nothing
        "  let x: Int = a\n  if x > 10\n    log(\"big\")\n  end",
        "  var x = 1\n  if x > 10\n    log(\"big\")\n  end",
    ] {
        accepts(&body(exempt));
    }
    for reported in [
        // A runtime name beside the `const`, or no `const` at all
        "  if b > limit\n    log(\"big\")\n  end",
        "  for i in limit until a\n    log(\"{i}\")\n  end",
        "  for i in 5 until 5\n    log(\"{i}\")\n  end",
        // A call is not a constant
        "  if cap(1) - cap(1) > 9223372036854775807 - limit + limit\n    log(\"big\")\n  end",
        "  if comptime cap(3) > 60\n    log(\"big\")\n  end",
    ] {
        rejects(&body(reported), "L082");
    }

    // The same quoted `if` serves calls with different ranges, whatever is nested in it
    let check_low = "fn check_low(value: Expr) -> Expr\n  pure\n  example \"low\"\n    value: quote(1)\n    -> quote(\n      if 1 > 10\n        for i in 1 until 1\n          log(\"{i}\")\n        end\n      end\n    )\n  end\n\n  return quote(\n    if unquote(value) > 10\n      for i in 1 until 1\n        log(\"{i}\")\n      end\n    end\n  )\nend fn check_low\n\n";
    let is_low = "fn is_low(value: Expr) -> Expr\n  pure\n  example \"low\"\n    value: quote(1)\n    -> quote(1 < 11)\n  end\n\n  return quote(unquote(value) < 11)\nend fn is_low\n\n";
    accepts(&format!(
        "{check_low}{is_low}{}",
        ranged(
            "  comptime check_low(b)\n  if comptime is_low(b)\n    log(\"low\")\n  else\n    log(\"high\")\n  end"
        )
    ));
    // The caller's own statements after a splice are not in it
    rejects(
        &format!(
            "{check_low}{}",
            ranged("  comptime check_low(b)\n  if b > 10\n    log(\"high\")\n  end")
        ),
        "L082",
    );
}

#[test]
fn l082_in_a_comptime_body_counts_the_statements_after_each_one() {
    let check = |cond: &str| {
        format!(
            "example \"small\"\n  if {cond}\n    fail \"stop\"\n  end\n  assert true, \"after\"\n  -> true\nend\n\n{}",
            main("")
        )
    };
    let limit = |cond| format!("const limit = 0\n\n{}", check(cond));
    accepts(&limit("limit > 1"));
    rejects(&check("1 > 2"), "L082");
}

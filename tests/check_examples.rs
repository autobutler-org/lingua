//! Function examples through the real binary: a failing example is a diagnostic and exit 1
//! from both `lingua check` and `lingua build`. Goldens live in `tests/check_examples/`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/check_examples")
}

// A fresh, empty working directory for one test
fn workdir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("check_examples")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn lingua(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lingua"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

#[test]
fn a_failing_example_fails_check_and_build_with_the_l043_golden() {
    let golden = std::fs::read_to_string(fixtures().join("two_cups.stderr")).unwrap();
    for command in ["check", "build"] {
        let dir = workdir(command);
        std::fs::copy(fixtures().join("two_cups.lf"), dir.join("two_cups.lf")).unwrap();
        let output = lingua(&dir, &[command, "two_cups.lf"]);
        assert_eq!(output.status.code(), Some(1), "{command}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), golden, "{command}");
        assert!(!dir.join("lingua-out").exists());
    }
}

#[test]
fn passing_examples_check_silently() {
    let dir = workdir("passing");
    let source = std::fs::read_to_string(fixtures().join("two_cups.lf")).unwrap();
    std::fs::write(dir.join("cups.lf"), source.replace("-> 1000", "-> 500")).unwrap();
    let output = lingua(&dir, &["check", "cups.lf"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}

#[test]
fn help_no_longer_says_examples_do_not_run() {
    let output = lingua(&fixtures(), &["--help"]);
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(!help.contains("Examples do not run yet"), "{help}");
    assert!(help.contains("Function examples run"), "{help}");
    assert!(help.contains("then package examples"), "{help}");
}

// `lingua check --format json` in a fresh directory holding `m.lf`
fn check_json(name: &str, source: &str) -> (Option<i32>, String, String) {
    let dir = workdir(name);
    std::fs::write(dir.join("m.lf"), source).unwrap();
    let output = lingua(&dir, &["check", "--format", "json", "m.lf"]);
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn json_format_prints_an_empty_array_when_clean() {
    let source = std::fs::read_to_string(fixtures().join("two_cups.lf")).unwrap();
    let (code, stdout, stderr) = check_json("json-clean", &source.replace("-> 1000", "-> 500"));
    assert_eq!(code, Some(0));
    assert_eq!(stdout, "[]\n");
    assert_eq!(stderr, "");
}

#[test]
fn json_format_prints_example_type_syntax_and_fault_diagnostics() {
    let source = std::fs::read_to_string(fixtures().join("two_cups.lf")).unwrap();
    let (code, stdout, stderr) = check_json("json-example", &source);
    assert_eq!(code, Some(1));
    assert_eq!(stderr, "");
    assert_eq!(
        stdout,
        "[{\"code\":\"L043\",\"kind\":\"error\",\"summary\":\"example \\\"two cups\\\" expected 1000 got 500\",\"path\":\"m.lf\",\"span\":{\"start_line\":11,\"start_col\":5,\"end_line\":11,\"end_col\":12},\"help\":null,\"edits\":[]}]\n"
    );
    let (code, stdout, _) = check_json(
        "json-type",
        "fn f() -> Int\n  pure\n\n  return \"a\"\nend fn f\n",
    );
    assert_eq!(code, Some(1));
    assert!(stdout.starts_with("[{\"code\":\"L"), "{stdout}");
    assert!(stdout.contains("\"kind\":\"error\""), "{stdout}");
    let (code, stdout, _) = check_json("json-syntax", "fn f(\n");
    assert_eq!(code, Some(1));
    assert!(stdout.starts_with("[{\"code\":\"L"), "{stdout}");
    assert!(stdout.ends_with("}]\n"), "{stdout}");
    let (code, stdout, _) = check_json(
        "json-fault",
        "fn f(n: Int) -> Int\n  pure\n  example \"zero\"\n    n: 0\n    -> 1\n  end\n\n  return 1 / n\nend fn f\n",
    );
    assert_eq!(code, Some(1));
    assert!(
        stdout
            .starts_with("[{\"code\":\"L076\",\"kind\":\"fault\",\"summary\":\"division by zero\""),
        "{stdout}"
    );
}

#[test]
fn json_format_carries_the_l031_edit() {
    let (code, stdout, _) = check_json(
        "json-l031",
        "type D\n  A\n  B\nend type D\n\nfn f(d: D) -> Int\n  pure\n  example \"a\"\n    d: A\n    -> 1\n  end\n\n  return match d\n    A -> 1\n  end\nend fn f\n",
    );
    assert_eq!(code, Some(1));
    assert!(
        stdout.contains("\"edits\":[{\"path\":\"m.lf\",\"start_line\":15,\"start_col\":1,\"end_line\":15,\"end_col\":1,\"replacement\":\"    B -> ...\\n\","),
        "{stdout}"
    );
}

#[test]
fn an_unknown_format_is_a_usage_error() {
    let dir = workdir("json-unknown");
    let output = lingua(&dir, &["check", "--format", "yaml"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("`--format yaml`"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = lingua(&dir, &["check", "--format"]);
    assert_eq!(output.status.code(), Some(2));
    let output = lingua(&dir, &["build", "--format", "json"]);
    assert_eq!(output.status.code(), Some(2));
}

// `lingua check ARGS m.lf` in a fresh directory holding `m.lf`: exit code, stdout, stderr
fn check_with(name: &str, source: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let dir = workdir(name);
    std::fs::write(dir.join("m.lf"), source).unwrap();
    let args = [&["check"], args, &["m.lf"]].concat();
    let output = lingua(&dir, &args);
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

const BIG: &str = "fn big(n: Int) -> Bool
  pure
  example \"ten\"
    n: 10
    -> true
  end

  return n >= 5
end fn big
";

#[test]
fn mutate_reports_a_boundary_the_examples_miss_and_a_boundary_example_kills_it() {
    assert_eq!(
        check_with("mutate-weak", BIG, &["--mutate"]),
        (
            Some(1),
            "m.lf:8:12: survived: changed '>=' to '>'
m.lf:8:15: survived: changed '5' to '6'
m.lf:8:15: survived: changed '5' to '4'
mutation score: 0 / 3
"
            .to_owned(),
            String::new()
        )
    );
    let five = BIG.replace(
        "    -> true\n  end\n",
        "    -> true\n  end\n  example \"five\"\n    n: 5\n    -> true\n  end\n",
    );
    assert_eq!(
        check_with("mutate-five", &five, &["--mutate"]),
        (
            Some(1),
            "m.lf:12:15: survived: changed '5' to '4'\nmutation score: 2 / 3\n".to_owned(),
            String::new()
        )
    );
    // A package example counts too
    let strong = format!("{five}\nexample \"four is not\"\n  -> big(4) == false\nend\n");
    assert_eq!(
        check_with("mutate-strong", &strong, &["--mutate"]),
        (Some(0), "mutation score: 3 / 3\n".to_owned(), String::new())
    );
}

#[test]
fn mutate_covers_arithmetic_if_and_compound_assignment_at_the_operator() {
    let source = "const step: Int = 2

fn f(n: Int) -> Int
  pure
  example \"below\"
    n: -1
    -> 0
  end

  if n < 0
    return 0
  end
  var t = n * (n + 0)
  set t += step
  if (t) > n
    return t - -1
  end
  return n
end fn f
";
    let (code, stdout, stderr) = check_with("mutate-kinds", source, &["--mutate"]);
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    // `step` is not a literal here, and 0 only becomes 1
    assert_eq!(
        stdout,
        "m.lf:10:8: survived: changed '<' to '<='
m.lf:10:10: survived: changed '0' to '1'
m.lf:13:13: survived: changed '*' to '/'
m.lf:13:18: survived: changed '+' to '-'
m.lf:13:20: survived: changed '0' to '1'
m.lf:14:9: survived: changed '+' to '-'
m.lf:15:6: survived: negated the 'if' condition
m.lf:15:10: survived: changed '>' to '>='
m.lf:16:14: survived: changed '-' to '+'
m.lf:16:16: survived: changed '-1' to '0'
m.lf:16:16: survived: changed '-1' to '-2'
mutation score: 2 / 13
"
    );
}

#[test]
fn mutate_skips_what_no_example_can_see_or_the_checker_would_reject() {
    // A literal stays in its type's range, `log` text and resource arguments reach no
    // example, and `main` is skipped. Negating `n == 1` is the same mutant as `!=`.
    let source = "type Small = Int in 1 through 3

resource db
  fn find(id: Int) -> Int
    reads
end resource db

fn f(n: Int) -> Small
  pure
  example \"below\"
    n: -1
    -> 2
  end

  if n < 0
    return 2
  end
  log(\"{n + 1}\")
  if n == 1
    return 1
  end
  return 3
end fn f

fn g() -> Int
  reads db
  example \"found\"
    db: [1]
    -> 1
  end

  return db.find(7)
end fn g

fn main() -> Nothing
  pure

  log(\"{1 + 1}\")
  return nothing
end fn main
";
    let (code, stdout, stderr) = check_with("mutate-skips", source, &["--mutate"]);
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    assert_eq!(
        stdout,
        "m.lf:15:8: survived: changed '<' to '<='
m.lf:15:10: survived: changed '0' to '1'
m.lf:19:8: survived: changed '==' to '!='
m.lf:19:11: survived: changed '1' to '2'
m.lf:19:11: survived: changed '1' to '0'
m.lf:20:12: survived: changed '1' to '2'
m.lf:22:10: survived: changed '3' to '2'
mutation score: 3 / 10
"
    );
}

#[test]
fn mutate_kills_an_endless_mutant_and_keeps_the_fuel_an_example_needs() {
    // `i - 1` never reaches `n`. The example alone uses more than a mutant's usual fuel, so
    // a mutant that does not change the result must still survive.
    let source = "fn count(n: Int, i: Int) -> Int
  pure
  example \"many\"
    n: 3000
    i: 0
    -> 3000
  end

  if i >= n
    return i
  end
  return count(n: n, i: i + 1)
end fn count
";
    let (code, stdout, _) = check_with("mutate-endless", source, &["--mutate"]);
    assert_eq!(code, Some(1));
    // `i + 2` lands on 3000 too
    assert_eq!(
        stdout,
        "m.lf:12:29: survived: changed '1' to '2'\nmutation score: 4 / 5\n"
    );
}

#[test]
fn mutate_takes_one_function_and_reports_a_name_it_cannot_mutate() {
    let two = format!("{BIG}\n{}", BIG.replace("big", "huge"));
    let (code, stdout, _) = check_with("mutate-fn", &two, &["--mutate", "--fn", "huge"]);
    assert_eq!(code, Some(1));
    assert!(
        stdout.starts_with("m.lf:18:12: survived: ") && stdout.ends_with("score: 0 / 3\n"),
        "{stdout}"
    );
    for (args, says) in [
        (&["--mutate", "--fn", "tiny"][..], "`tiny`"),
        (&["--fn", "big"], "--mutate"),
        (&["--mutate", "--format", "json"], "--format json"),
    ] {
        let (code, stdout, stderr) = check_with("mutate-usage", BIG, args);
        assert_eq!((code, stdout.as_str()), (Some(2), ""), "{args:?}");
        assert!(stderr.lines().next().unwrap().contains(says), "{stderr}");
    }
    let output = lingua(&fixtures(), &["check", "--mutate", "--fn"]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn mutate_does_not_run_when_the_check_fails() {
    let wrong = BIG.replace("-> true", "-> false");
    let plain = check_with("mutate-plain", &wrong, &[]);
    assert_eq!(plain.0, Some(1));
    assert_eq!(check_with("mutate-failed", &wrong, &["--mutate"]), plain);
}

#[test]
fn mutating_the_order_corpus_is_quick_and_deterministic() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let start = std::time::Instant::now();
    let first = lingua(&corpus, &["check", "--mutate", "order.lf"]);
    let took = start.elapsed();
    assert!(took < std::time::Duration::from_secs(1), "{took:?}");
    let stdout = String::from_utf8_lossy(&first.stdout);
    assert!(stdout.contains("mutation score: "), "{stdout}");
    // Only the module named, not its imports
    assert!(!stdout.contains("money.lf"), "{stdout}");
    let second = lingua(&corpus, &["check", "--mutate", "order.lf"]);
    assert_eq!(first.stdout, second.stdout);
}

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

// `lingua check` with `flags` on `m.lf` holding `source`, in a fresh directory
fn check_with(name: &str, source: &str, flags: &[&str]) -> (Option<i32>, String, String) {
    let dir = workdir(name);
    std::fs::write(dir.join("m.lf"), source).unwrap();
    let output = lingua(&dir, &[&["check"], flags, &["m.lf"]].concat());
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

// Every kind of branch, each function with only a happy-path example; `EXAMPLES` marks where
// `COVERED` goes. `main` has no example, so its branches do not count.
const BRANCHES: &str = "type Step
  Go(Int)
  Stop(Int)
end type Step

fn sign(n: Int) -> Int
  pure
  example \"positive\"
    n: 5
    -> 1
  end
  SIGN

  if n < 0
    return -1
  else
    return 1
  end
end fn sign

fn cap(n: Int) -> Int
  pure
  example \"over\"
    n: 11
    -> 10
  end
  CAP

  var out: Int = n
  if n > 10
    set out = 10
  end
  return out
end fn cap

fn small(raw: Text) -> Result<Int in 1 through 9, BoundsError>
  pure
  example \"a digit\"
    raw: \"3\"
    -> Ok(3)
  end
  SMALL

  let n = int_in(raw, 1 through 9) or return
  return Ok(n)
end fn small

fn must(raw: Text) -> Int
  pure
  example \"a digit\"
    raw: \"3\"
    -> 3
  end
  MUST

  let n = int_in(raw, 1 through 9) or fail \"not a digit\"
  return n
end fn must

fn finish(start: Step) -> Int
  pure
  example \"runs\"
    start: Go(1)
    -> 4
  end
  FINISH

  var step: Step = start
  while step is Go(n)
    if n > 3
      set step = Stop(n)
    else
      set step = Go(n + 1)
    end
  end
  return match step
    Stop(n) -> n
    Go(_) -> 0
  end
end fn finish

fn main() -> Nothing
  pure

  if sign(1) == 1
    log(\"one\")
  end
  return nothing
end fn main
";

fn branches(covered: bool) -> String {
    [
        ("SIGN", "n: -5\n    -> -1"),
        ("CAP", "n: 3\n    -> 3"),
        ("SMALL", "raw: \"x\"\n    -> Err(NotAnInteger)"),
        ("MUST", "raw: \"x\"\n    -> exception \"not a digit\""),
        ("FINISH", "start: Stop(7)\n    -> 7"),
    ]
    .iter()
    .fold(BRANCHES.to_owned(), |source, (slot, example)| {
        let example = if covered {
            format!("  example \"the other branch\"\n    {example}\n  end\n")
        } else {
            String::new()
        };
        source.replace(&format!("  {slot}\n"), &example)
    })
}

#[test]
fn coverage_lists_every_kind_of_uncovered_branch() {
    let (code, stdout, stderr) = check_with("coverage", &branches(false), &["--coverage"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!(
        stdout,
        "coverage: 8 of 14 branches (57%)
branches  percent  function
     1/2      50%  sign in m.lf
     1/2      50%  cap in m.lf
     1/2      50%  small in m.lf
     1/2      50%  must in m.lf
     4/6      66%  finish in m.lf
 skipped        -  main in m.lf (no examples)
uncovered `if` branch in sign at m.lf:13:3
uncovered implicit `else` branch in cap at m.lf:28:3
uncovered match arm Err in small at m.lf:41:11
uncovered match arm Err in must at m.lf:52:11
uncovered skipped `while` body in finish at m.lf:64:3
uncovered match arm Go in finish at m.lf:73:5
"
    );
}

#[test]
fn min_coverage_fails_below_the_threshold_and_passes_once_branches_are_covered() {
    let (code, stdout, stderr) =
        check_with("coverage-min", &branches(false), &["--min-coverage", "100"]);
    assert_eq!(code, Some(1));
    assert!(stdout.starts_with("coverage: "), "{stdout}");
    assert!(stderr.contains("is below `--min-coverage 100`"), "{stderr}");
    // The `Go` arm after the loop is the one branch no example can reach
    let covered = branches(true).replace("    Stop(n) -> n\n    Go(_) -> 0\n", "    _ -> 7\n");
    let covered = covered.replace("return match step\n    _ -> 7\n  end", "return 7");
    let covered = covered.replace("-> 4", "-> 7");
    let (code, stdout, stderr) = check_with("coverage-full", &covered, &["--min-coverage", "100"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert!(
        stdout.starts_with("coverage: 12 of 12 branches (100%)\n"),
        "{stdout}"
    );
    assert!(!stdout.contains("uncovered"), "{stdout}");
}

#[test]
fn min_coverage_is_a_whole_percent() {
    let dir = workdir("coverage-usage");
    for value in [&["101"][..], &["-1"], &["half"], &["99.5"], &[]] {
        let output = lingua(&dir, &[&["check", "--min-coverage"], value].concat());
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(2), "{value:?}");
        assert!(stderr.contains("`--min-coverage` needs"), "{stderr}");
    }
}

#[test]
fn coverage_with_json_is_one_object() {
    let source = "fn f(n: Int) -> Int\n  pure\n  example \"zero\"\n    n: 0\n    -> 0\n  end\n\n  if n > 0\n    return 1\n  end\n  return 0\nend fn f\n";
    let flags = ["--coverage", "--format", "json"];
    let (code, stdout, stderr) = check_with("coverage-json", source, &flags);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!(
        stdout,
        "{\"diagnostics\":[],\"coverage\":{\"covered\":1,\"total\":2,\"percent\":50,\
         \"functions\":[{\"name\":\"f\",\"path\":\"m.lf\",\"skipped\":false,\"covered\":1,\"total\":2,\"percent\":50}],\
         \"uncovered\":[{\"kind\":\"`if` branch\",\"function\":\"f\",\"path\":\"m.lf\",\"line\":8,\"col\":3}]}}\n"
    );
    // A failed check has no coverage to report: some examples did not run to their end
    let failing = source.replace("-> 0\n", "-> 9\n");
    let (code, stdout, _) = check_with("coverage-json-failing", &failing, &flags);
    assert_eq!(code, Some(1));
    assert!(
        stdout.starts_with("{\"diagnostics\":[{\"code\":\"L043\""),
        "{stdout}"
    );
    assert!(stdout.ends_with("],\"coverage\":null}\n"), "{stdout}");
    let (code, stdout, stderr) = check_with("coverage-failing", &failing, &["--coverage"]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.starts_with("L043"), "{stderr}");
}

#[test]
fn a_module_without_branches_is_fully_covered() {
    let source = "fn f(n: Int) -> Int\n  pure\n  example \"zero\"\n    n: 0\n    -> 0\n  end\n\n  return n\nend fn f\n";
    let (code, stdout, _) = check_with("coverage-none", source, &["--min-coverage", "100"]);
    assert_eq!(code, Some(0));
    assert_eq!(stdout, "coverage: 0 of 0 branches (100%)\n");
}

#[test]
fn coverage_of_the_corpus_pinpoints_the_uncovered_arms_of_order() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = lingua(root, &["check", "--coverage", "tests/corpus/order.lf"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "coverage: 12 of 19 branches (63%)
branches  percent  function
     4/6      66%  next_pow2 in money.lf
     3/3     100%  order_total in order.lf
    5/10      50%  parse_discount in order.lf
uncovered skipped `while` body in next_pow2 at money.lf:50:3
uncovered match arm Go in next_pow2 at money.lf:59:5
uncovered `if` branch in parse_discount at order.lf:81:3
uncovered match arm [\"none\"] in parse_discount at order.lf:85:5
uncovered match arm [\"off\", n] in parse_discount at order.lf:89:5
uncovered match arm Ok in parse_discount at order.lf:90:22
uncovered match arm Err in parse_discount at order.lf:90:22
"
    );
    let plain = lingua(root, &["check", "tests/corpus/order.lf"]);
    assert_eq!(plain.status.code(), Some(0));
    assert_eq!((plain.stdout, plain.stderr), (Vec::new(), Vec::new()));
}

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

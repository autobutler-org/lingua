//! `lingua run` through the real binary: it checks and links like `build`, then runs `main` on
//! the interpreter on any host and writes no executable.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

// A fresh, empty working directory for one test
fn workdir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("run_cli")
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

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn manifest() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

const SPIN: &str = "type Loop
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

#[test]
fn run_prints_hello_and_writes_nothing() {
    let dir = workdir("hello");
    let hello = manifest().join("tests/e2e/hello.lf");
    let output = lingua(&dir, &["run", hello.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stderr(&output), "hello, world\n");
    assert_eq!(output.stdout, [] as [u8; 0]);
    assert!(!dir.join("lingua-out").exists());
}

#[test]
fn run_defaults_to_the_current_directory() {
    let dir = workdir("default_path");
    std::fs::copy(manifest().join("tests/e2e/hello.lf"), dir.join("hello.lf")).unwrap();
    let output = lingua(&dir, &["run"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stderr(&output), "hello, world\n");
}

#[test]
fn run_forwards_arguments_after_the_separator_into_process() {
    let dir = workdir("args");
    std::fs::write(
        dir.join("echo.lf"),
        "fn main(process: Process) -> Nothing
  pure

  log(\"program {process.program}\")
  for arg in process.args
    log(arg)
  end
  log(\"thread {process.thread.name}\")
  if process.pid > 0
    log(\"pid positive\")
  end
  if process.parallelism > 0
    log(\"parallelism positive\")
  end
  return nothing
end fn main
",
    )
    .unwrap();
    let output = lingua(
        &dir,
        &["run", "echo.lf", "--", "foo", "-bar", "--fuel", "--", "baz"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        "program echo.lf\nfoo\n-bar\n--fuel\n--\nbaz\nthread main\npid positive\nparallelism positive\n"
    );
}

#[test]
fn run_reports_the_host_os_and_arch() {
    let dir = workdir("os_arch");
    let output = lingua(
        &dir,
        &[
            "run",
            manifest()
                .join("tests/e2e/main_param_name.lf")
                .to_str()
                .unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        format!("{}/{}\n", std::env::consts::OS, std::env::consts::ARCH)
    );
}

#[test]
fn run_reads_the_live_clock() {
    let dir = workdir("clock");
    std::fs::write(
        dir.join("now.lf"),
        "fn main() -> Nothing
  reads clock

  let now = clock.now()
  if now > 1700000000
    log(\"after 2023\")
  end
  return nothing
end fn main
",
    )
    .unwrap();
    let output = lingua(&dir, &["run", "now.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stderr(&output), "after 2023\n");
}

#[test]
fn run_without_fuel_finishes_the_euler_solutions() {
    let dir = workdir("euler");
    let euler = manifest().join("euler/euler.lf");
    let output = lingua(&dir, &["run", euler.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("problem 10: "),
        "{}",
        stderr(&output)
    );
}

#[test]
fn run_fuel_stops_a_loop_with_l042() {
    let dir = workdir("fuel");
    std::fs::write(dir.join("spin.lf"), SPIN).unwrap();
    let output = lingua(&dir, &["run", "--fuel", "10", "spin.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).starts_with("fault L042: fuel exceeded (10 steps)\n"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn run_rejects_a_bad_fuel_value() {
    let dir = workdir("bad_fuel");
    std::fs::write(dir.join("spin.lf"), SPIN).unwrap();
    for args in [
        &["run", "--fuel", "0", "spin.lf"][..],
        &["run", "--fuel", "ten", "spin.lf"],
        &["run", "--fuel", "-3", "spin.lf"],
        &["run", "spin.lf", "--fuel"],
        &["run", "--bogus", "spin.lf"],
        &["run", "a.lf", "b.lf"],
        &["run", "--refresh", "--offline", "spin.lf"],
    ] {
        let output = lingua(&dir, args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).starts_with("error: "),
            "{}",
            stderr(&output)
        );
    }
}

#[test]
fn run_reports_a_diagnostic_and_does_not_run() {
    let dir = workdir("diagnostic");
    std::fs::write(
        dir.join("bad.lf"),
        "fn main() -> Nothing\n  pure\n\n  log(\"ran\")\n  let n: Text = 1\n  return nothing\nend fn main\n",
    )
    .unwrap();
    let output = lingua(&dir, &["run", "bad.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).starts_with("L020: "), "{}", stderr(&output));
    assert!(!stderr(&output).contains("ran"));
}

#[test]
fn run_help_documents_the_subcommand() {
    let dir = workdir("help");
    let output = lingua(&dir, &["run", "--help"]);
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("  run [PATH] [-- ARGS...]"), "{text}");
    assert!(text.contains("--fuel N"), "{text}");
}

// Every e2e fixture the interpreter can reproduce matches the native binary's stderr and exit
// code byte for byte: exceptions (`assert`, `fail`) and faults (`L040`, `L076`, `L046`).
#[test]
fn run_matches_the_e2e_fixtures() {
    // Native-only: `L077`; slow: tail calls 100000000 deep; host-specific `Process` fields
    const SKIP: [&str; 5] = [
        "deep_recursion",
        "tail_recursion",
        "mutual_recursion",
        "process_fields",
        "main_param_name",
    ];
    let e2e = manifest().join("tests/e2e");
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&e2e)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "lf"))
        .collect();
    cases.sort();
    let dir = workdir("e2e");
    let mut problems = Vec::new();
    let mut ran = 0;
    for case in &cases {
        let name = case.file_stem().unwrap().to_str().unwrap();
        if SKIP.contains(&name) {
            continue;
        }
        let output = lingua(&dir, &["run", case.to_str().unwrap()]);
        let want = std::fs::read(case.with_extension("stderr")).unwrap_or_default();
        if output.stderr != want {
            problems.push(format!(
                "{name}: stderr\nwant {:?}\ngot  {:?}",
                String::from_utf8_lossy(&want),
                stderr(&output)
            ));
        }
        let exit = std::fs::read_to_string(case.with_extension("exit"))
            .map_or(0, |text| text.trim().parse().unwrap());
        if output.status.code() != Some(exit) {
            problems.push(format!(
                "{name}: exit want {exit}, got {:?}",
                output.status.code()
            ));
        }
        ran += 1;
    }
    for code in [
        "assert_fail",
        "fail_stmt",
        "overflow_add",
        "div_zero",
        "split_empty_separator",
        "exit_zero",
        "exit_seven",
        "exit_max",
        "exit_exception",
    ] {
        assert!(
            cases.iter().any(|c| c.file_stem().unwrap() == code),
            "{code}"
        );
    }
    assert!(ran > 40, "only {ran} fixtures ran");
    assert!(!dir.join("lingua-out").exists());
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

const TRACED: &str = "fn count(n: Int, sum: Int) -> Int
  pure
  example \"three\"
    n: 3
    sum: 0
    -> 6
  end

  if n == 0
    return sum
  end
  return count(n: n - 1, sum: sum + n)
end fn count

fn label(n: Int) -> Text
  pure
  example \"six\"
    n: 6
    -> \"sum 6\"
  end

  return \"sum {n}\"
end fn label

fn main() -> Nothing
  pure

  log(label(count(n: 3, sum: 0)))
  log(label(count(n: 1, sum: 0)))
  return nothing
end fn main
";

#[test]
fn run_trace_prints_each_function_after_the_program() {
    let dir = workdir("trace");
    std::fs::write(dir.join("traced.lf"), TRACED).unwrap();
    let plain = lingua(&dir, &["run", "traced.lf"]);
    assert_eq!(stderr(&plain), "sum 6\nsum 1\n");
    let output = lingua(&dir, &["run", "--trace", "traced.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, [] as [u8; 0]);
    assert_eq!(
        stderr(&output),
        "sum 6
sum 1
trace: 82 steps, 32 bytes allocated, 16 bytes live at the peak
fuel  calls  tail calls  alloc bytes  peak live  function
  60      2           4            0          0  traced.count
  14      1           0            0         16  traced.main
   8      2           0           32         16  traced.label
"
    );
}

#[test]
fn run_trace_accounts_for_every_step_of_a_fault() {
    let dir = workdir("trace_fuel");
    std::fs::write(dir.join("spin.lf"), SPIN).unwrap();
    let output = lingua(&dir, &["run", "--trace", "--fuel", "10", "spin.lf"]);
    assert_eq!(output.status.code(), Some(1));
    let text = stderr(&output);
    assert!(text.starts_with("fault L042: "), "{text}");
    assert!(text.contains("\ntrace: 10 steps, "), "{text}");
}

#[test]
fn check_profile_examples_ranks_examples_and_comptime_roots() {
    let dir = workdir("profile_examples");
    std::fs::write(
        dir.join("m.lf"),
        "const big = sum_to(100)

fn sum_to(n: Int) -> Int
  pure
  example \"ten\"
    n: 10
    -> 55
  end
  example \"too far\"
    n: 1000000
    -> 0
  end

  var sum = 0
  for i in 0 until n + 1
    set sum = sum + i
  end
  return sum
end fn sum_to
",
    )
    .unwrap();
    let plain = lingua(&dir, &["check", "m.lf"]);
    let output = lingua(&dir, &["check", "--profile-examples", "m.lf"]);
    assert_eq!(output.status.code(), Some(1));
    let text = stderr(&output);
    assert!(text.starts_with(&stderr(&plain)), "{text}");
    assert_eq!(
        &text[stderr(&plain).len()..],
        "  fuel  of limit  example or comptime root
100000      100%  m.lf:9:3 sum_to example \"too far\"
   516        0%  m.lf:1:13 `big`
    66        0%  m.lf:5:3 sum_to example \"ten\"
"
    );

    // The table is not part of the JSON
    let json = lingua(
        &dir,
        &["check", "--format", "json", "--profile-examples", "m.lf"],
    );
    let plain = lingua(&dir, &["check", "--format", "json", "m.lf"]);
    assert_eq!(json.stdout, plain.stdout);
    assert!(stderr(&json).contains("100000"), "{}", stderr(&json));
}

#[test]
fn check_profile_examples_shows_the_top_ten() {
    let dir = workdir("profile_top");
    let consts: Vec<String> = (0..13).map(|i| format!("const c{i} = {i} + 1\n")).collect();
    std::fs::write(dir.join("m.lf"), consts.concat()).unwrap();
    let output = lingua(&dir, &["check", "--profile-examples", "m.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stderr(&output);
    assert_eq!(text.matches("m.lf:").count(), 10, "{text}");
    assert!(text.ends_with("3 more not shown\n"), "{text}");
    let output = lingua(&dir, &["expand", "--profile-examples", "m.lf"]);
    assert_eq!(output.status.code(), Some(2));
}

// Runs `args` with `stdin` through a pipe
fn piped(dir: &Path, args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lingua"))
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    child.wait_with_output().unwrap()
}

// `sum.lf`, the normative `stdio` program
#[test]
fn run_sum_filters_stdin_to_stdout() {
    let dir = workdir("sum");
    let doc = std::fs::read_to_string(manifest().join("docs/runtime-resources.md")).unwrap();
    let (_, rest) = doc.split_once("#### A filter").unwrap();
    let (_, rest) = rest.split_once("```lingua\n").unwrap();
    std::fs::write(dir.join("sum.lf"), rest.split_once("```").unwrap().0).unwrap();
    for (stdin, exit, stdout, log) in [
        (&b"3\n4\n"[..], 0, "7\n", ""),
        (b"3\n4", 0, "7\n", ""),
        (b" 3 \r\n4\r\n", 0, "7\n", ""),
        (b"", 0, "0\n", ""),
        (b"3\nfour\n", 2, "", "not a number: four\n"),
        // A blank line is a line
        (b"3\n\n4\n", 2, "", "not a number: \n"),
        (b"3\n\xff\n", 1, "", "cannot read stdin\n"),
    ] {
        let output = piped(&dir, &["run", "sum.lf"], stdin);
        assert_eq!(output.status.code(), Some(exit), "{stdin:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), stdout, "{stdin:?}");
        assert_eq!(stderr(&output), log, "{stdin:?}");
    }
    // The native backend has no `stdio` yet, and says so
    let output = lingua(&dir, &["build", "sum.lf"]);
    assert_eq!(output.status.code(), Some(1));
    let text = stderr(&output);
    assert!(text.contains("not supported"), "{text}");
    assert!(text.contains("lingua run"), "{text}");
    assert!(!text.contains("bug in lingua"), "{text}");
}

// Prints what each read returns: two lines, the rest, then a line
const READS: &str = "fn show(line: Result<StdinLine, IoError>) -> Text
  pure
  example \"a line\"
    line: Ok(NextLine(\"a\"))
    -> \"<a>\"
  end

  match line
    Ok(NextLine(text)) -> return \"<{text}>\"
    Ok(EndOfInput) -> return \"end\"
    Err(NotUtf8(what)) -> return \"not utf8: {what}\"
    Err(IoFailed(what)) -> return \"failed: {what}\"
    Err(PathNotFound(_)) -> return \"not found\"
    Err(AccessDenied(_)) -> return \"denied\"
  end
end fn show

fn main() -> Int in 0 through 255
  writes stdio

  let a = show(stdio.read_line())
  let b = show(stdio.read_line())
  let rest = match stdio.read_all()
    Ok(text) -> \"[{text}]\"
    Err(_) -> \"bad rest\"
  end
  let c = show(stdio.read_line())
  stdio.write_stdout(\"{a} {b} {rest} {c}\") or return 3
  return 0
end fn main
";

#[test]
fn run_reads_lines_and_the_rest_from_one_position() {
    let dir = workdir("reads");
    std::fs::write(dir.join("reads.lf"), READS).unwrap();
    for (stdin, stdout) in [
        (&b""[..], "end end [] end"),
        (b"\n", "<> end [] end"),
        (b"a\r\nb", "<a\r> <b> [] end"),
        (b"a\n\nc\nd", "<a> <> [c\nd] end"),
        // Bytes that are not UTF-8 are consumed: that line, or the rest
        (b"\xff\nb\nc", "not utf8: stdin <b> [c] end"),
        (b"a\nb\nc\xff\nd", "<a> <b> bad rest end"),
    ] {
        let output = piped(&dir, &["run", "reads.lf"], stdin);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(String::from_utf8_lossy(&output.stdout), stdout, "{stdin:?}");
    }
    // Reading a directory is an error, not the end of input
    let output = Command::new(env!("CARGO_BIN_EXE_lingua"))
        .args(["run", "reads.lf"])
        .current_dir(&dir)
        .stdin(std::fs::File::open(&dir).unwrap())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "failed: stdin failed: stdin bad rest failed: stdin"
    );
}

const WRITES: &str = "fn main() -> Int in 0 through 255
  writes stdio

  log(\"before\")
  match stdio.write_stdout(\"out;\")
    Ok(_) ->
      log(\"after\")
      return 0
    Err(IoFailed(what)) ->
      log(\"failed: {what}\")
      return 3
    Err(PathNotFound(_)) -> return 4
    Err(AccessDenied(_)) -> return 4
    Err(NotUtf8(_)) -> return 4
  end
end fn main
";

#[test]
fn run_writes_stdout_in_order_with_log_and_reports_a_failed_write() {
    let dir = workdir("writes");
    std::fs::write(dir.join("writes.lf"), WRITES).unwrap();
    let run = |stdout: Stdio, stderr: Stdio| {
        Command::new(env!("CARGO_BIN_EXE_lingua"))
            .args(["run", "writes.lf"])
            .current_dir(&dir)
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .unwrap()
            .wait_with_output()
            .unwrap()
    };
    // Both into one file: nothing is buffered past a `log`
    let both = std::fs::File::create(dir.join("both.txt")).unwrap();
    let output = run(both.try_clone().unwrap().into(), both.into());
    assert_eq!(output.status.code(), Some(0));
    let text = std::fs::read_to_string(dir.join("both.txt")).unwrap();
    assert_eq!(text, "before\nout;after\n");
    // A closed pipe
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = run(writer.into(), Stdio::piped());
    assert_eq!(stderr(&output), "before\nfailed: stdout\n");
    assert_eq!(output.status.code(), Some(3));
    // A stdout that is open only for reading
    let output = run(
        std::fs::File::open(dir.join("writes.lf")).unwrap().into(),
        Stdio::piped(),
    );
    assert_eq!(stderr(&output), "before\nfailed: stdout\n");
    assert_eq!(output.status.code(), Some(3));
}

#[test]
fn run_input_over_the_heap_is_l047() {
    let dir = workdir("big_input");
    std::fs::write(dir.join("reads.lf"), READS).unwrap();
    let big = std::fs::File::create(dir.join("big")).unwrap();
    big.set_len((64 << 20) + 1).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_lingua"))
        .args(["run", "reads.lf"])
        .current_dir(&dir)
        .stdin(std::fs::File::open(dir.join("big")).unwrap())
        .output()
        .unwrap();
    std::fs::remove_file(dir.join("big")).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stderr(&output), "fault L047: out of memory\n");
}

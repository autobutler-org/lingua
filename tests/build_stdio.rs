//! `stdio` and runtime `fs` in a native binary against `lingua run`: for each program and way of starting it, both
//! must write the same stdout and stderr and exit with the same code. Every link mode of this host
//! runs, each in both profiles.
#![cfg(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(target_os = "macos", target_arch = "aarch64")
))]

use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// `write_stdout` between two `log`s; exits 3 after `IoFailed`.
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

/// A `StdinLine` in a program that reads nothing.
const UNREAD: &str = "fn shown(line: StdinLine) -> Text
  pure
  example \"the end\"
    line: EndOfInput
    -> \"end\"
  end

  match line
    NextLine(text) -> return text
    EndOfInput -> return \"end\"
  end
end fn shown

fn main() -> Nothing
  pure

  log(shown(EndOfInput))
  return nothing
end fn main
";

/// Reads the file stdin names, writes it trimmed to that path and `.out`, and says what happened.
const FILES: &str = "fn shown(error: IoError) -> Text
  pure
  example \"a refused file\"
    error: AccessDenied(\"a\")
    -> \"denied <a>\"
  end

  match error
    PathNotFound(path) -> return \"not found <{path}>\"
    AccessDenied(path) -> return \"denied <{path}>\"
    NotUtf8(path) -> return \"not utf8 <{path}>\"
    IoFailed(path) -> return \"failed <{path}>\"
  end
end fn shown

fn main() -> Int in 0 through 255
  writes stdio
  writes fs

  let path = stdio.read_all() or return 9
  let read = fs.read_text(path)
  let text = match read
    Ok(got) -> trim(got)
    Err(_) -> \"new\"
  end
  let said = match read
    Ok(_) -> \"\"
    Err(error) -> \"read: {shown(error)}\\n\"
  end
  stdio.write_stdout(said) or return 9
  match fs.write_text(path: \"{path}.out\", text: text)
    Ok(_) -> return 0
    Err(error) ->
      stdio.write_stdout(\"write: {shown(error)}\\n\") or return 9
      return 1
  end
end fn main
";

fn e2e(name: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e");
    std::fs::read_to_string(dir.join(name)).unwrap()
}

// Writes `source` to a fresh directory and builds it in each mode. The commands to compare:
// `lingua run` first, then each binary
fn commands(name: &str, source: &str) -> (PathBuf, Vec<Vec<String>>) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("build_stdio")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("m.lf"), source).unwrap();
    let lingua = env!("CARGO_BIN_EXE_lingua");
    let mut commands = vec![vec![lingua.to_owned(), "run".to_owned(), "m.lf".to_owned()]];
    let links: &[&str] = if cfg!(target_os = "macos") {
        &["--dynamic"]
    } else {
        &["", "--dynamic"]
    };
    for link in links {
        for profile in ["debug", "release"] {
            let output = Command::new(lingua)
                .args(["build", "--profile", profile, "m.lf"])
                .args(link.split_whitespace())
                .current_dir(&dir)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{stderr}");
            let built = match profile {
                "debug" => "lingua-out",
                _ => "lingua-out-release",
            };
            // The next link mode writes the same file
            let exe = dir.join(format!("built{link}-{profile}"));
            std::fs::rename(dir.join(built), &exe).unwrap();
            commands.push(vec![exe.to_str().unwrap().to_owned()]);
        }
    }
    (dir, commands)
}

// Runs each command with `run`, and returns what they all did
fn same(commands: &[Vec<String>], run: impl Fn(&[String]) -> Output) -> (String, String, i32) {
    let mut outputs = commands.iter().map(|command| {
        let output = run(command);
        assert!(
            output.status.code().is_some(),
            "{command:?}: {}",
            output.status
        );
        (command, output)
    });
    let (_, want) = outputs.next().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    for (command, got) in outputs {
        assert!(got.stdout == want.stdout, "{command:?}: stdout differs");
        assert_eq!(text(&got.stderr), text(&want.stderr), "{command:?}");
        assert_eq!(got.status, want.status, "{command:?}");
    }
    let code = want.status.code().unwrap();
    (text(&want.stdout), text(&want.stderr), code)
}

fn command(dir: &Path, command: &[String]) -> Command {
    let mut new = Command::new(&command[0]);
    new.args(&command[1..])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    new
}

fn piped(dir: &Path, words: &[String], stdin: &[u8]) -> Output {
    let mut child = command(dir, words).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn sum_filters_stdin_to_stdout() {
    let doc = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/runtime-resources.md");
    let doc = std::fs::read_to_string(doc).unwrap();
    assert!(
        doc.contains(&e2e("stdio_sum.lf")),
        "it is the design's `sum.lf`"
    );
    let (dir, commands) = commands("sum", &e2e("stdio_sum.lf"));
    let many: String = (1..=20_000)
        .flat_map(|n| [n.to_string(), "\n".to_owned()])
        .collect();
    for (stdin, stdout, stderr, exit) in [
        (&b"3\n4\n"[..], "7\n", "", 0),
        (b"3\n4", "7\n", "", 0),
        (b"", "0\n", "", 0),
        (b"3\nfour\n", "", "not a number: four\n", 2),
        (b"3\n\n4\n", "", "not a number: \n", 2),
        (b"3\n\xff\n", "", "cannot read stdin\n", 1),
        (many.as_bytes(), "200010000\n", "", 0),
    ] {
        let got = same(&commands, |words| piped(&dir, words, stdin));
        assert_eq!(got, (stdout.to_owned(), stderr.to_owned(), exit));
    }
}

#[test]
fn lines_and_the_rest_share_one_position() {
    let (dir, commands) = commands("reads", &e2e("stdio_reads.lf"));
    // Lines longer than the 64 KiB buffer, and one that ends where it does
    let long = "é".repeat(100_000);
    let long = format!("{long}\n{}\n{long}\n\n{long}", "x".repeat(65_535 - 3393));
    let edge = format!("{}\nb\nc", "x".repeat(65_535));
    for stdin in [
        &b""[..],
        b"\n",
        b"a\r\nb",
        b"a\n\nc\nd",
        b"\xff\nb\nc",
        b"a\nb\nc\xff\nd",
        b"nul \0 byte\n\0",
        long.as_bytes(),
        edge.as_bytes(),
    ] {
        let (stdout, _, exit) = same(&commands, |words| piped(&dir, words, stdin));
        assert_eq!(exit, 0);
        assert!(stdout.len() >= stdin.len() / 2, "{} bytes", stdout.len());
    }
    // A directory cannot be read, and that is not the end of input
    let (stdout, _, _) = same(&commands, |words| {
        let mut command = command(&dir, words);
        command.stdin(File::open(&dir).unwrap()).output().unwrap()
    });
    assert_eq!(stdout, "failed: stdin failed: stdin bad rest failed: stdin");
}

#[test]
fn a_failed_write_is_an_err_and_not_a_signal() {
    let (dir, commands) = commands("writes", WRITES);
    let failed = (String::new(), "before\nfailed: stdout\n".to_owned(), 3);
    // A closed pipe
    let got = same(&commands, |words| {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        command(&dir, words).stdout(writer).output().unwrap()
    });
    assert_eq!(got, failed);
    // A stdout that is open only for reading
    let got = same(&commands, |words| {
        let file = File::open(dir.join("m.lf")).unwrap();
        command(&dir, words).stdout(file).output().unwrap()
    });
    assert_eq!(got, failed);
}

#[test]
fn writes_and_logs_stay_in_call_order() {
    let (dir, commands) = commands("order", WRITES);
    for words in &commands {
        let both = File::create(dir.join("both")).unwrap();
        let status = command(&dir, words)
            .stdout(both.try_clone().unwrap())
            .stderr(both)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(0));
        let text = std::fs::read_to_string(dir.join("both")).unwrap();
        assert_eq!(text, "before\nout;after\n", "{words:?}");
    }
}

// A shell can start a program with a descriptor closed. /dev/null takes its place
#[test]
fn a_closed_stdin_is_empty_and_a_closed_stdout_takes_every_write() {
    let closed = |dir: &Path, words: &[String], redirect: &str| {
        let shell = [
            "sh".to_owned(),
            "-c".to_owned(),
            format!("exec \"$@\" {redirect}"),
        ];
        let words = [&shell[..], &["sh".to_owned()], words].concat();
        command(dir, &words).output().unwrap()
    };
    let (dir, writes) = commands("closed_out", WRITES);
    let got = same(&writes, |words| closed(&dir, words, ">&-"));
    assert_eq!(got, (String::new(), "before\nafter\n".to_owned(), 0));
    let got = same(&writes, |words| closed(&dir, words, "<&- >&- 2>&-"));
    assert_eq!(got, (String::new(), String::new(), 0));
    let (dir, reads) = commands("closed_in", &e2e("stdio_reads.lf"));
    let got = same(&reads, |words| closed(&dir, words, "<&-"));
    assert_eq!(got, ("end end [] end".to_owned(), String::new(), 0));
}

#[test]
fn a_program_can_name_the_end_of_input_without_stdio() {
    let (dir, commands) = commands("unread", UNREAD);
    let got = same(&commands, |words| command(&dir, words).output().unwrap());
    assert_eq!(got, (String::new(), "end\n".to_owned(), 0));
}

#[test]
fn files_are_read_and_written_the_same_way() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, commands) = commands("files", FILES);
    let path = |name: &str| dir.join(name);
    let long = "é".repeat(200_000);
    std::fs::write(path("long"), format!(" {long}\n")).unwrap();
    std::fs::write(path("empty"), "").unwrap();
    std::fs::write(path("bad"), b"a\xff").unwrap();
    std::fs::write(path("refused"), "x").unwrap();
    std::fs::create_dir(path("dir")).unwrap();
    std::fs::create_dir(path("dir2.out")).unwrap();
    std::fs::set_permissions(path("refused"), PermissionsExt::from_mode(0o000)).unwrap();
    let absolute = path("long").to_str().unwrap().to_owned();
    // The path, what the program prints, and what it leaves in `PATH.out`
    let mut cases = vec![
        ("long", String::new(), Some(&*long)),
        (&*absolute, String::new(), Some(&*long)),
        ("./dir/../empty", String::new(), Some("")),
        (
            "missing",
            "read: not found <missing>\n".to_owned(),
            Some("new"),
        ),
        ("bad", "read: not utf8 <bad>\n".to_owned(), Some("new")),
        ("dir", "read: failed <dir>\n".to_owned(), Some("new")),
        (
            "dir2",
            "read: not found <dir2>\nwrite: failed <dir2.out>\n".to_owned(),
            None,
        ),
        (
            "none/a",
            "read: not found <none/a>\nwrite: not found <none/a.out>\n".to_owned(),
            None,
        ),
        (
            "long/a",
            "read: failed <long/a>\nwrite: failed <long/a.out>\n".to_owned(),
            None,
        ),
        // Cut at the U+0000, this would read `long` and write over it
        (
            "long\0",
            "read: not found <long\0>\nwrite: not found <long\0.out>\n".to_owned(),
            None,
        ),
    ];
    // Nothing is refused to root
    if File::open(path("refused")).is_err() {
        cases.push((
            "refused",
            "read: denied <refused>\n".to_owned(),
            Some("new"),
        ));
    }
    for (name, stdout, left) in cases {
        let out = path(&format!("{}.out", name.replace('\0', "")));
        let got = same(&commands, |words| {
            // Longer than what replaces it, which is truncated
            if left.is_some() {
                std::fs::write(&out, "x".repeat(500_000)).unwrap();
            }
            let output = piped(&dir, words, name.as_bytes());
            if let Some(left) = left {
                assert!(
                    std::fs::read_to_string(&out).unwrap() == left,
                    "{words:?}: {name:?}"
                );
            }
            output
        });
        assert_eq!(
            got,
            (stdout, String::new(), i32::from(left.is_none())),
            "{name:?}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(path("long")).unwrap(),
        format!(" {long}\n")
    );
}

#[test]
fn a_refused_write_and_the_mode_of_a_new_file() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, commands) = commands("modes", FILES);
    let out = dir.join("a.out");
    let expected = dir.join("expected");
    File::create(&expected).unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode();
    let got = same(&commands, |words| {
        let _ = std::fs::remove_file(&out);
        let output = piped(&dir, words, b"a");
        assert_eq!(mode(&out), mode(&expected), "{words:?}");
        output
    });
    assert_eq!(got.2, 0);
    std::fs::set_permissions(&out, PermissionsExt::from_mode(0o444)).unwrap();
    // Nothing is refused to root
    if File::options().write(true).open(&out).is_err() {
        let got = same(&commands, |words| piped(&dir, words, b"a"));
        let stdout = "read: not found <a>\nwrite: denied <a.out>\n";
        assert_eq!(got, (stdout.to_owned(), String::new(), 1));
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "new");
    }
}

// In a closed stdout's place, the file would receive what the program prints
#[test]
fn a_file_does_not_take_a_closed_descriptor() {
    let (dir, commands) = commands("closed_files", FILES);
    let got = same(&commands, |words| {
        let shell = ["sh", "-c", "exec \"$@\" >&-", "sh"].map(str::to_owned);
        let output = piped(&dir, &[&shell[..], words].concat(), b"a");
        assert_eq!(std::fs::read_to_string(dir.join("a.out")).unwrap(), "new");
        output
    });
    assert_eq!(got, (String::new(), String::new(), 0));
}

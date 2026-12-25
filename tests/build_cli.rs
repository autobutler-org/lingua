//! `lingua build`, `lingua tir`, `lingua lir`, and `lingua asm` through the real binary. These run on every
//! host; running the executable is `tests/e2e.rs`'s job.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use lingua::build::{Link, Profile, Target, build_target, check};

const HELLO: &str =
    "fn main() -> Nothing\n  pure\n\n  log(\"hello, world\")\n  return nothing\nend fn main\n";

// The first bytes of an executable for this host, which `lingua build` targets by default
const MAGIC: &[u8] = if cfg!(target_os = "macos") {
    b"\xcf\xfa\xed\xfe"
} else {
    b"\x7fELF"
};

const TARGETS: [&str; 3] = ["linux/amd64", "linux/arm64", "darwin/arm64"];

// This host as a `--target`
fn host() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux/amd64",
        ("linux", "aarch64") => "linux/arm64",
        ("macos", "aarch64") => "darwin/arm64",
        other => panic!("the tests need a supported host, not {other:?}"),
    }
}

// A fresh, empty working directory for one test
fn workdir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("build_cli")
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

#[test]
fn build_writes_an_executable_lingua_out() {
    let dir = workdir("hello");
    std::fs::write(dir.join("hello.lf"), HELLO).unwrap();
    let output = lingua(&dir, &["build", "hello.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let image = std::fs::read(dir.join("lingua-out")).unwrap();
    assert_eq!(&image[..4], MAGIC);
    assert!(!dir.join("lingua-out.tmp").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("lingua-out"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }
    assert_eq!(stderr(&output), "", "the host can run it");
}

#[test]
fn an_unsupported_program_is_a_diagnostic_and_leaves_no_output() {
    let dir = workdir("unsupported");
    std::fs::write(
        dir.join("count.lf"),
        "fn main() -> Nothing\n  pure\n\n  let n: Text = 1\n  return nothing\nend fn main\n",
    )
    .unwrap();
    let output = lingua(&dir, &["build", "count.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr(&output),
        "L020: expected `Text`, found an integer literal\n  --> count.lf:4:17\n   |\n 4 |   let n: Text = 1\n   |                 ^\n"
    );
    assert!(!dir.join("lingua-out").exists());
    assert!(!dir.join("lingua-out.tmp").exists());
}

#[test]
fn no_main_is_l074() {
    let dir = workdir("no_main");
    std::fs::write(dir.join("empty.lf"), "").unwrap();
    let output = lingua(&dir, &["build", "empty.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr(&output),
        "L074: no `main` function to build\n  --> empty.lf:1:1\n   |\n 1 | \n   | ^\n   |\n   = help: add `fn main() -> Nothing`\n"
    );
    assert!(!dir.join("lingua-out").exists());
}

// A well-formed compile program: its `main` is checked, not linked
const COMPILE: &str = "fn main() -> Nothing\n  writes build\n\n  build.submit(Job([\"main.lf\"], Debug, Default, \"app\"))\n  return nothing\nend fn main\n";

#[test]
fn build_lf_is_not_linked() {
    let dir = workdir("build_lf_skipped");
    std::fs::write(dir.join("build.lf"), COMPILE).unwrap();
    std::fs::write(dir.join("main.lf"), HELLO).unwrap();
    let output = lingua(&dir, &["build", "."]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(&std::fs::read(dir.join("app")).unwrap()[..4], MAGIC);
    assert!(!dir.join("lingua-out").exists());
}

#[test]
fn a_main_only_in_build_lf_is_l074() {
    let dir = workdir("build_lf_only_main");
    std::fs::write(
        dir.join("build.lf"),
        COMPILE.replace("\"main.lf\"", "\".\""),
    )
    .unwrap();
    let output = lingua(&dir, &["build"]);
    assert_eq!(output.status.code(), Some(1));
    let err = stderr(&output);
    assert!(err.starts_with("L074: "), "{err}");
    assert!(!err.contains("build.lf"), "{err}");
    assert!(!dir.join("app").exists());
}

// A root with `main.lf` and a compile program whose `main` body is `body`
fn compile_program(name: &str, body: &str) -> PathBuf {
    let dir = workdir(name);
    std::fs::write(
        dir.join("build.lf"),
        format!("fn main() -> Nothing\n  writes build\n\n{body}  return nothing\nend fn main\n"),
    )
    .unwrap();
    std::fs::write(dir.join("main.lf"), HELLO).unwrap();
    std::fs::create_dir_all(dir.join("out")).unwrap();
    dir
}

const EACH_PROFILE: &str = "  for profile in [Debug, Release]
    match profile
      Debug -> build.submit(Job([\"main.lf\"], profile, Default, \"out/debug\"))
      Release -> build.submit(Job([\"main.lf\"], profile, Default, \"out/release\"))
    end
  end
";

const INTERP: &[u8] = b"/lib64/ld-linux-x86-64.so.2\0";

fn has_interp(path: &Path) -> bool {
    std::fs::read(path)
        .unwrap()
        .windows(INTERP.len())
        .any(|window| window == INTERP)
}

#[test]
fn dynamic_writes_an_executable_that_names_the_dynamic_linker() {
    let dir = workdir("dynamic");
    std::fs::write(dir.join("hello.lf"), HELLO).unwrap();
    let output = lingua(&dir, &["build", "--target", "linux/amd64", "hello.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(!has_interp(&dir.join("lingua-out")), "static by default");
    let output = lingua(
        &dir,
        &["build", "--target", "linux/amd64", "--dynamic", "hello.lf"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(has_interp(&dir.join("lingua-out")));
}

#[test]
fn dynamic_applies_to_every_job_a_compile_program_submits() {
    let dir = compile_program("compile_dynamic", EACH_PROFILE);
    let output = lingua(&dir, &["build", "--dynamic", "--target", "linux/amd64"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    for file in ["out/debug", "out/release"] {
        assert!(has_interp(&dir.join(file)), "{file}");
    }
}

#[test]
fn a_compile_program_writes_each_submitted_job() {
    let dir = compile_program("compile_each_profile", EACH_PROFILE);
    let output = lingua(&dir, &["build"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    for file in ["out/debug", "out/release"] {
        assert_eq!(&std::fs::read(dir.join(file)).unwrap()[..4], MAGIC);
    }
    assert!(!dir.join("lingua-out").exists());
}

#[test]
fn a_compile_program_that_drops_a_cell_writes_one() {
    let body = EACH_PROFILE.replace(
        "Release -> build.submit(Job([\"main.lf\"], profile, Default, \"out/release\"))",
        "Release -> nothing",
    );
    let dir = compile_program("compile_drop_cell", &body);
    let output = lingua(&dir, &["build", "."]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(&std::fs::read(dir.join("out/debug")).unwrap()[..4], MAGIC);
    assert!(!dir.join("out/release").exists());
}

#[test]
fn a_compile_program_that_submits_nothing_is_l078() {
    let dir = compile_program("compile_no_jobs", "");
    let output = lingua(&dir, &["build"]);
    assert_eq!(output.status.code(), Some(1));
    let err = stderr(&output);
    assert!(
        err.starts_with("L078: the compile program submitted no job\n  --> build.lf:1:1\n"),
        "{err}"
    );
    assert!(err.contains("help: "), "{err}");
    assert!(!dir.join("lingua-out").exists());
}

#[test]
fn two_jobs_with_one_output_is_l078() {
    let body = EACH_PROFILE.replace("out/release", "out/debug");
    let dir = compile_program("compile_same_output", &body);
    let output = lingua(&dir, &["build"]);
    assert_eq!(output.status.code(), Some(1));
    let err = stderr(&output);
    assert!(
        err.starts_with("L078: two jobs write `out/debug`\n  --> build.lf:1:1\n"),
        "{err}"
    );
    assert!(!dir.join("out/debug").exists());
}

#[test]
fn paths_or_profile_beside_a_compile_program_are_usage_errors() {
    let dir = compile_program("compile_usage", EACH_PROFILE);
    for args in [
        &["build", "--profile", "release"][..],
        &["build", ".", "--profile", "debug"][..],
        &["build", ".", "main.lf"][..],
    ] {
        let output = lingua(&dir, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(
            stderr(&output).starts_with(
                "error: the compile program chooses the jobs; run `lingua build` with no path or `--profile`, or name a file to build it alone\n"
            ),
            "{args:?}: {}",
            stderr(&output)
        );
    }
    assert!(!dir.join("out/debug").exists());
}

#[test]
fn a_file_beside_a_compile_program_builds_alone() {
    let dir = compile_program("compile_one_file", EACH_PROFILE);
    let output = lingua(&dir, &["build", "--profile", "release", "main.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        &std::fs::read(dir.join("lingua-out-release")).unwrap()[..4],
        MAGIC
    );
    assert!(!dir.join("out/debug").exists());
    assert!(!dir.join("out/release").exists());
}

#[test]
fn an_exception_in_the_compile_program_writes_nothing() {
    // The first job is submitted before the exception, and still is not built
    let body = "  for name in [\"debug\", \"release\"]
    build.submit(Job([\"main.lf\"], Debug, Default, \"out/debug\"))
    assert name == \"debug\", \"boom\"
  end
";
    let dir = compile_program("compile_exception", body);
    let output = lingua(&dir, &["build"]);
    assert_eq!(output.status.code(), Some(1));
    let err = stderr(&output);
    assert!(err.starts_with("L058: "), "{err}");
    assert!(!dir.join("out/debug").exists());
    assert!(!dir.join("out/release").exists());
}

// `args` is exit 2, with `message` first and the usage text after it
fn assert_usage(dir: &Path, args: &[&str], message: &str) {
    let output = lingua(dir, args);
    assert_eq!(output.status.code(), Some(2), "{args:?}");
    assert!(stderr(&output).starts_with(message), "{}", stderr(&output));
    assert!(stderr(&output).contains("usage: lingua"), "{args:?}");
}

#[test]
fn usage_errors_say_what_to_do() {
    let dir = workdir("usage");
    for (args, message) in [
        (
            &["build", "--static", "hello.lf"][..],
            "error: static is the default on linux; darwin binaries always link libSystem; remove --static\n",
        ),
        (
            &["check", "--dynamic"][..],
            "error: unknown flag `--dynamic` for check\n",
        ),
        (
            &["build", "--serve", "--dynamic"][..],
            "error: `--serve` does not take `--dynamic`; the submitted job names its link mode\n",
        ),
        (
            &["build", "a.lf", "b.lf"][..],
            "error: path `a.lf` does not exist; check the path and try again\n",
        ),
        (
            &["build", "--refresh", "--offline"][..],
            "error: --refresh and --offline cannot be used together; pick one\n",
        ),
        (
            &["build", "--profile"][..],
            "error: `--profile` needs `debug` or `release`\n",
        ),
        (
            &["build", "--profile", "fast"][..],
            "error: `--profile fast` is not a profile; use `debug` or `release`\n",
        ),
        (
            &["build", "--profile", "debug", "--profile", "debug"][..],
            "error: `--profile debug` was given twice; name each profile once\n",
        ),
        (
            &["check", "--profile", "release"][..],
            "error: unknown flag `--profile` for check\n",
        ),
        (
            &["build", "--serve", "hello.lf"][..],
            "error: `--serve` waits for jobs; run `lingua build PATH` to submit one\n",
        ),
        (
            &["build", "--serve", "--profile", "debug"][..],
            "error: `--serve` does not take `--profile`; the submitted job names its profile\n",
        ),
        (
            &["build", "--serve", "--refresh"][..],
            "error: `--serve` does not take `--refresh` or `--offline`; the submitted job names the cache policy\n",
        ),
        (
            &["build", "--serve", "--stop"][..],
            "error: `--serve` and `--stop` cannot be used together; pick one\n",
        ),
        (
            &["check", "--serve"][..],
            "error: unknown flag `--serve` for check\n",
        ),
        (
            &["lir", "--profile", "fast", "hello.lf"][..],
            "error: `--profile fast` is not a profile; use `debug` or `release`\n",
        ),
        (
            &["asm", "hello.lf", "--profile"][..],
            "error: `--profile` needs `debug` or `release`\n",
        ),
        (
            &["lir", "--dynamic", "hello.lf"][..],
            "error: unknown flag `--dynamic` for lir\n",
        ),
    ] {
        assert_usage(&dir, args, message);
    }
    assert!(!dir.join("lingua-out").exists());
}

#[test]
fn target_usage_errors_list_the_targets() {
    let dir = workdir("usage-target");
    for (args, message) in [
        (
            &["build", "--target", "windows/amd64", "hello.lf"][..],
            "error: `--target windows/amd64` is not a supported target; use `linux/amd64`, `linux/arm64`, `darwin/arm64`, or `wasm32`\n",
        ),
        (
            &["build", "--target"][..],
            "error: `--target` needs `linux/amd64`, `linux/arm64`, `darwin/arm64`, or `wasm32`\n",
        ),
        (
            &[
                "build",
                "--target",
                "linux/amd64",
                "--target",
                "linux/arm64",
            ][..],
            "error: `--target` was given twice; build one target at a time, or submit a job per target from `build.lf`\n",
        ),
        (
            &["asm", "--target", "arm64", "hello.lf"][..],
            "error: `--target arm64` is not a supported target; use `linux/amd64`, `linux/arm64`, `darwin/arm64`, or `wasm32`\n",
        ),
        (
            &["asm", "--target", "linux/arm64"][..],
            "error: asm needs a path, e.g. `lingua asm tests/e2e/hello.lf`\n",
        ),
        (
            &["check", "--target", "linux/arm64"][..],
            "error: unknown flag `--target` for check\n",
        ),
        (
            &["build", "--serve", "--target", "linux/arm64"][..],
            "error: `--serve` does not take `--target`; the submitted job names its target\n",
        ),
    ] {
        assert_usage(&dir, args, message);
    }
    assert!(!dir.join("lingua-out").exists());
}

#[test]
fn named_debug_profile_still_writes_lingua_out() {
    let dir = workdir("profile-debug");
    std::fs::write(dir.join("hello.lf"), HELLO).unwrap();
    let output = lingua(&dir, &["build", "--profile", "debug", "hello.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(&std::fs::read(dir.join("lingua-out")).unwrap()[..4], MAGIC);
    assert!(!dir.join("lingua-out-release").exists());
}

#[test]
fn release_alone_writes_lingua_out_release() {
    let dir = workdir("profile-release");
    std::fs::write(dir.join("hello.lf"), HELLO).unwrap();
    let output = lingua(&dir, &["build", "--profile", "release", "hello.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let image = std::fs::read(dir.join("lingua-out-release")).unwrap();
    assert_eq!(&image[..4], MAGIC);
    assert!(!dir.join("lingua-out").exists());
    assert!(!dir.join("lingua-out-release.tmp").exists());
    assert_eq!(stderr(&output), "", "the host can run it");
}

#[test]
fn both_profiles_write_their_own_files() {
    let dir = workdir("profile-both");
    std::fs::write(dir.join("hello.lf"), HELLO).unwrap();
    let output = lingua(
        &dir,
        &[
            "build",
            "--profile",
            "release",
            "--profile",
            "debug",
            "hello.lf",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let debug = std::fs::read(dir.join("lingua-out")).unwrap();
    let release = std::fs::read(dir.join("lingua-out-release")).unwrap();
    assert_eq!(&debug[..4], MAGIC);
    assert_eq!(&release[..4], MAGIC);
    assert!(
        release.len() < debug.len(),
        "release links only what it reaches"
    );
    assert!(!dir.join("lingua-out.tmp").exists());
    assert!(!dir.join("lingua-out-release.tmp").exists());
    assert_eq!(stderr(&output), "", "the host can run it");
}

#[test]
fn two_profiles_each_report_a_failed_check() {
    let dir = workdir("profile-failed");
    std::fs::write(
        dir.join("count.lf"),
        "fn main() -> Nothing\n  pure\n\n  let n: Text = 1\n  return nothing\nend fn main\n",
    )
    .unwrap();
    let output = lingua(
        &dir,
        &[
            "build",
            "--profile",
            "debug",
            "--profile",
            "release",
            "count.lf",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    let diagnostic = "L020: expected `Text`, found an integer literal\n  --> count.lf:4:17\n   |\n 4 |   let n: Text = 1\n   |                 ^\n";
    assert_eq!(
        stderr(&output),
        format!("./lingua-out:\n{diagnostic}./lingua-out-release:\n{diagnostic}")
    );
    assert!(!dir.join("lingua-out").exists());
    assert!(!dir.join("lingua-out-release").exists());
}

#[test]
fn stop_without_a_runner_says_how_to_start_one() {
    let dir = workdir("stop-absent");
    let output = lingua(&dir, &["build", "--stop"]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let err = stderr(&output);
    let root = dir.canonicalize().unwrap();
    assert!(
        err.contains(&format!("no runner is listening in {}", root.display())),
        "{err}"
    );
    assert!(err.contains("lingua build --serve"), "{err}");
}

// `dir/hello.lf` built through the library, whose containers `tests/build_container.rs` and
// `tests/build_hello.rs` parse back
fn library_image(dir: &Path, target: &str, profile: Profile) -> Vec<u8> {
    let program = check(&[dir.join("hello.lf")], &lingua::check::Options::default()).unwrap();
    build_target(
        &program,
        Target::parse(target).unwrap(),
        Link::Static,
        profile,
    )
    .unwrap()
}

#[test]
fn every_target_builds_from_this_host() {
    let dir = workdir("targets");
    std::fs::write(dir.join("hello.lf"), HELLO).unwrap();
    for target in TARGETS {
        let output = lingua(&dir, &["build", "--target", target, "hello.lf"]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(
            std::fs::read(dir.join("lingua-out")).unwrap()
                == library_image(&dir, target, Profile::Debug),
            "{target}"
        );
        let note = if target == host() {
            String::new()
        } else {
            format!("note: ./lingua-out is a {target} executable; ")
        };
        let err = stderr(&output);
        assert_eq!(err.is_empty(), note.is_empty(), "{err}");
        assert!(err.starts_with(&note), "{err}");
    }
    let output = lingua(&dir, &["build", "hello.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        std::fs::read(dir.join("lingua-out")).unwrap()
            == library_image(&dir, host(), Profile::Debug)
    );
}

#[test]
fn dynamic_changes_nothing_on_darwin() {
    let dir = workdir("darwin-dynamic");
    std::fs::write(dir.join("hello.lf"), HELLO).unwrap();
    let args = ["build", "--target", "darwin/arm64", "--dynamic", "hello.lf"];
    let output = lingua(&dir, &args);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        std::fs::read(dir.join("lingua-out")).unwrap()
            == library_image(&dir, "darwin/arm64", Profile::Debug)
    );
}

#[test]
fn asm_prints_the_target_architecture() {
    let dir = workdir("asm-target");
    std::fs::write(dir.join("hello.lf"), HELLO).unwrap();
    let asm = |args: &[&str]| {
        let output = lingua(&dir, args);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        String::from_utf8(output.stdout).unwrap()
    };
    let [amd64, arm64, darwin] =
        TARGETS.map(|target| asm(&["asm", "--target", target, "hello.lf"]));
    assert!(amd64.contains("MOVQ"), "{amd64}");
    assert!(darwin.contains("MOVD"), "{darwin}");
    assert!(!darwin.contains("MOVQ"), "{darwin}");
    assert_eq!(arm64, darwin);
    let default = asm(&["asm", "hello.lf"]);
    assert_eq!(default, asm(&["asm", "hello.lf", "--target", host()]));
}

#[test]
fn a_compile_program_submits_a_target_matrix() {
    let body = "  build.submit(Job([\"hello.lf\"], Release, LinuxAmd64, \"out/linux-amd64\"))
  build.submit(Job([\"hello.lf\"], Release, LinuxArm64, \"out/linux-arm64\"))
  build.submit(Job([\"hello.lf\"], Release, DarwinArm64, \"out/darwin-arm64\"))
  build.submit(Job([\"hello.lf\"], Release, Default, \"out/default\"))
";
    let dir = compile_program("compile_targets", body);
    std::fs::rename(dir.join("main.lf"), dir.join("hello.lf")).unwrap();
    // `--target` is what `Default` means; a job that names its target keeps it
    for (args, default) in [
        (&["build"][..], host()),
        (&["build", "--target", "linux/arm64"][..], "linux/arm64"),
    ] {
        let output = lingua(&dir, args);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        for (file, target) in [
            ("out/linux-amd64", "linux/amd64"),
            ("out/linux-arm64", "linux/arm64"),
            ("out/darwin-arm64", "darwin/arm64"),
            ("out/default", default),
        ] {
            assert!(
                std::fs::read(dir.join(file)).unwrap()
                    == library_image(&dir, target, Profile::Release),
                "{args:?} {file}"
            );
        }
    }
}

#[test]
fn l077_explains() {
    let output = lingua(&workdir("explain"), &["check", "--explain", "L077"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.starts_with("L077: Stack overflow"), "{text}");
}

struct RemoveDir(PathBuf);

impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct KillChild(Option<Child>);

impl Drop for KillChild {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[test]
fn a_standing_runner_keeps_going_after_a_failed_job() {
    let dir = PathBuf::from(format!("/tmp/lingua-serve-{}-cli", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = RemoveDir(dir.clone());
    std::fs::write(dir.join("hello.lf"), HELLO).unwrap();

    let child = Command::new(env!("CARGO_BIN_EXE_lingua"))
        .args(["build", "--serve"])
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut kill = KillChild(Some(child));
    let child = kill.0.as_mut().unwrap();
    let socket = dir.canonicalize().unwrap().join(".lingua/runner.sock");
    let started = Instant::now();
    while !socket.exists() {
        match child.try_wait() {
            Ok(Some(status)) => panic!("runner exited early: {status}"),
            Ok(None) => {
                assert!(
                    started.elapsed() <= Duration::from_secs(5),
                    "runner did not listen at {}",
                    socket.display()
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(err) => panic!("wait: {err}"),
        }
    }

    let built = lingua(&dir, &["build", "hello.lf"]);
    assert_eq!(built.status.code(), Some(0), "{}", stderr(&built));
    let image = std::fs::read(dir.join("lingua-out")).unwrap();
    assert_eq!(&image[..4], MAGIC);

    // The runner caches encoded functions, which must not cross architectures
    for target in TARGETS {
        let output = lingua(&dir, &["build", "--target", target, "hello.lf"]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(
            std::fs::read(dir.join("lingua-out")).unwrap()
                == library_image(&dir, target, Profile::Debug),
            "{target}"
        );
    }
    let host = lingua(&dir, &["build", "hello.lf"]);
    assert_eq!(host.status.code(), Some(0), "{}", stderr(&host));

    std::fs::write(
        dir.join("count.lf"),
        "fn main() -> Nothing\n  pure\n\n  let n: Text = 1\n  return nothing\nend fn main\n",
    )
    .unwrap();
    let failed = lingua(&dir, &["build", "count.lf"]);
    assert_eq!(failed.status.code(), Some(1), "{}", stderr(&failed));
    assert_eq!(
        stderr(&failed),
        "L020: expected `Text`, found an integer literal\n  --> count.lf:4:17\n   |\n 4 |   let n: Text = 1\n   |                 ^\n"
    );
    assert_eq!(std::fs::read(dir.join("lingua-out")).unwrap(), image);

    let again = lingua(&dir, &["build", "hello.lf"]);
    assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
    assert_eq!(&std::fs::read(dir.join("lingua-out")).unwrap()[..4], MAGIC);

    let stopped = lingua(&dir, &["build", "--stop"]);
    assert_eq!(stopped.status.code(), Some(0), "{}", stderr(&stopped));
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(status.success(), "{status}");
                break;
            }
            Ok(None) => {
                assert!(
                    started.elapsed() <= Duration::from_secs(5),
                    "runner did not exit after --stop"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(err) => panic!("wait: {err}"),
        }
    }
    assert!(!socket.exists());
    kill.0 = None;
}

// `--profile` goes before or after the path. Debug is the default, and
// release prints the optimized text
#[test]
fn lir_and_asm_take_a_profile() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for command in ["lir", "asm"] {
        let debug = lingua(root, &[command, "tests/e2e/fizzbuzz.lf"]);
        assert_eq!(debug.status.code(), Some(0), "{}", stderr(&debug));
        let release = lingua(
            root,
            &[command, "--profile", "release", "tests/e2e/fizzbuzz.lf"],
        );
        assert_eq!(release.status.code(), Some(0), "{}", stderr(&release));
        assert_ne!(release.stdout, debug.stdout, "{command}");
        // Reference counting, which only release has
        let text = String::from_utf8_lossy(&release.stdout);
        assert!(text.contains("rt.drop"), "{command}");
        for (args, want) in [
            (
                [command, "tests/e2e/fizzbuzz.lf", "--profile", "release"],
                &release,
            ),
            (
                [command, "--profile", "debug", "tests/e2e/fizzbuzz.lf"],
                &debug,
            ),
        ] {
            let output = lingua(root, &args);
            assert_eq!(
                output.status.code(),
                Some(0),
                "{args:?}: {}",
                stderr(&output)
            );
            assert_eq!(output.stdout, want.stdout, "{args:?}");
        }
    }
}

// The first line where `got` and `want` differ, 1-based, with both versions of it
fn first_difference(got: &str, want: &str) -> String {
    let (got_lines, want_lines): (Vec<&str>, Vec<&str>) =
        (got.lines().collect(), want.lines().collect());
    let line = (0..got_lines.len().max(want_lines.len()))
        .find(|&i| got_lines.get(i) != want_lines.get(i))
        .unwrap_or(got_lines.len().min(want_lines.len()));
    format!(
        "first difference at line {}:\n    expected: {:?}\n    got:      {:?}",
        line + 1,
        want_lines.get(line).unwrap_or(&"<end of file>"),
        got_lines.get(line).unwrap_or(&"<end of file>")
    )
}

// Every e2e case has a `NAME.tir`, `NAME.lir`, and `NAME.amd64.asm` golden beside it. The dumps
// are text, so this runs on every host. `LINGUA_BLESS=1 cargo test --test build_cli` rewrites
// the goldens.
#[test]
fn stage_dumps_match_goldens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let bless = std::env::var_os("LINGUA_BLESS").is_some();
    let dir = root.join("tests/e2e");
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "lf"))
        .collect();
    cases.sort();
    assert!(!cases.is_empty(), "no .lf cases under tests/e2e");
    let failures: Vec<String> = cases
        .iter()
        .flat_map(|source| {
            [("tir", "tir"), ("lir", "lir"), ("asm", "amd64.asm")].map(|dump| (source, dump))
        })
        .filter_map(|(source, (command, extension))| {
            let golden = source.with_extension(extension);
            let name = golden.file_name().unwrap().to_string_lossy().into_owned();
            let source = source.to_str().unwrap();
            let output = if command == "asm" {
                lingua(root, &[command, "--target", "linux/amd64", source])
            } else {
                lingua(root, &[command, source])
            };
            if output.status.code() != Some(0) {
                return Some(format!(
                    "{name}: lingua {command} failed:\n{}",
                    stderr(&output)
                ));
            }
            let got = String::from_utf8_lossy(&output.stdout);
            if bless {
                std::fs::write(&golden, got.as_bytes()).unwrap();
                return None;
            }
            match std::fs::read_to_string(&golden) {
                Ok(want) if want == got => None,
                Ok(want) => Some(format!("{name}: {}", first_difference(&got, &want))),
                Err(err) => Some(format!("{name}: cannot read the golden: {err}")),
            }
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} dumps differ from their goldens\n{}\n\nif the change is intended, regenerate \
         them with `LINGUA_BLESS=1 cargo test --test build_cli` and review the diff",
        failures.len(),
        cases.len() * 3,
        failures.join("\n")
    );
}

// Release amd64 selection, one golden per program: registers, fused branches, and small frames.
// Blessed like the debug goldens, which stay as they are.
#[test]
fn release_asm_matches_goldens_and_is_far_shorter_than_debug() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    // `euler/helpers.lf` has no `main`, so it is read out of a program that uses it
    for (name, source, function) in [
        ("factorial", "tests/e2e/factorial.lf", ""),
        ("while_collatz", "tests/e2e/while_collatz.lf", ""),
        ("is_prime", "euler/euler.lf", "helpers.is_prime"),
    ] {
        let asm = |profile| {
            let output = lingua(
                root,
                &[
                    "asm",
                    "--target",
                    "linux/amd64",
                    "--profile",
                    profile,
                    source,
                ],
            );
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            String::from_utf8_lossy(&output.stdout)
                .split("\n\n")
                .filter(|text| text.starts_with(&format!("TEXT {function}")))
                .map(|text| format!("{}\n", text.trim_end()))
                .collect::<Vec<_>>()
                .join("\n")
        };
        // Labels and `TEXT` lines start at the margin
        let count = |text: &str| text.lines().filter(|line| line.starts_with("  ")).count();
        let got = asm("release");
        let golden = root.join(format!("tests/release_asm/{name}.amd64.asm"));
        if std::env::var_os("LINGUA_BLESS").is_some() {
            std::fs::write(&golden, &got).unwrap();
        }
        let want = std::fs::read_to_string(&golden).unwrap();
        assert!(got == want, "{name}: {}", first_difference(&got, &want));
        let (release, debug) = (count(&got), count(&asm("debug")));
        assert!(
            10 * release <= 7 * debug,
            "{name}: {release} instructions, {debug} in debug"
        );
    }
}

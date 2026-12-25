//! The backend end to end from hand-built TIR (`tests/support/cases.rs`): every case builds
//! into an executable for every target and profile on every host, and on a host that is one of those targets
//! each one runs and is compared on stdout, stderr, and exit code. The same cases run through
//! the LIR evaluator in `src/build/lower_tests.rs`.

mod support;

use lingua::build;

const PROFILES: [build::Profile; 2] = [build::Profile::Debug, build::Profile::Release];

#[test]
fn every_case_builds() {
    for case in support::cases::all() {
        for (target, magic) in [
            (build::Target::LinuxAmd64, b"\x7fELF"),
            (build::Target::LinuxArm64, b"\x7fELF"),
            (build::Target::DarwinArm64, b"\xcf\xfa\xed\xfe"),
        ] {
            for profile in PROFILES {
                let image =
                    build::build_target(&case.program, target, build::Link::Static, profile)
                        .unwrap_or_else(|err| {
                            panic!("{} {target:?} {profile:?}: {err:?}", case.name)
                        });
                assert_eq!(&image[..4], magic, "{}", case.name);
            }
        }
    }
}

#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "aarch64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
#[test]
fn every_case_runs_natively() {
    use std::os::unix::ffi::OsStrExt;
    use std::process::Command;

    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("build_tir");
    std::fs::create_dir_all(&root).unwrap();
    let mut failures = Vec::new();
    let cases = support::cases::all();
    for (case, profile) in cases
        .iter()
        .flat_map(|case| PROFILES.map(|profile| (case, profile)))
    {
        let target = if cfg!(target_os = "macos") {
            build::Target::DarwinArm64
        } else if cfg!(target_arch = "aarch64") {
            build::Target::LinuxArm64
        } else {
            build::Target::LinuxAmd64
        };
        let image =
            build::build_target(&case.program, target, build::Link::Static, profile).unwrap();
        let dir = root.join(format!("{profile:?}")).join(case.name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = build::write_output(&dir, &image).unwrap();
        let output = Command::new(&exe)
            .args(case.args.iter().map(|arg| std::ffi::OsStr::from_bytes(arg)))
            .output()
            .unwrap();
        let got = (
            output.status.code().map(i64::from),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            output.stdout.is_empty(),
        );
        // The cases expect linux/amd64's `Process.os` and `Process.arch`
        let stderr = case
            .stderr
            .replace("x86_64", std::env::consts::ARCH)
            .replace("linux", std::env::consts::OS);
        if got != (Some(case.exit), stderr.clone(), true) {
            failures.push(format!(
                "{} ({profile:?}): expected exit {} and {stderr:?}\n  got {got:?}",
                case.name, case.exit
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

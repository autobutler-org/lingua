//! A compile job writes the executable it was given, and a failed job writes nothing.

use std::path::PathBuf;

use lingua::build::{self, Error, Job, Outcome, Profile, Runner, Stage};
use lingua::check::Options;

const HELLO: &str =
    "fn main() -> Nothing\n  pure\n\n  log(\"hello, world\")\n  return nothing\nend fn main\n";

fn workdir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("job")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn hello(dir: &std::path::Path) -> PathBuf {
    let source = dir.join("hello.lf");
    std::fs::write(&source, HELLO).unwrap();
    source
}

#[test]
fn a_job_writes_its_own_output() {
    let dir = workdir("own-output");
    let source = hello(&dir);
    let output = dir.join("bin").join("hello");
    let outcome = Job::new(vec![source], Options::default(), Profile::Debug, &output).run();
    assert_eq!(outcome, Outcome::Wrote(output.clone()));
    let image = std::fs::read(&output).unwrap();
    assert_eq!(&image[..4], b"\x7fELF");
    assert!(!dir.join("bin").join("hello.tmp").exists());
    assert!(!dir.join("lingua-out").exists());
}

#[test]
fn a_failed_job_writes_nothing() {
    let dir = workdir("failed");
    let source = dir.join("count.lf");
    std::fs::write(
        &source,
        "fn main() -> Nothing\n  pure\n\n  let n: Text = 1\n  return nothing\nend fn main\n",
    )
    .unwrap();
    let output = dir.join("count-out");
    let outcome = Job::new(vec![source], Options::default(), Profile::Debug, &output).run();
    assert!(
        matches!(outcome, Outcome::Failed(Error::Diagnostics(ref diagnostics)) if diagnostics.iter().any(|d| d.code == "L020"))
    );
    assert!(!output.exists());
    assert!(!PathBuf::from(format!("{}.tmp", output.display())).exists());
}

#[test]
fn two_jobs_keep_their_own_artifacts() {
    let dir = workdir("two");
    let source = hello(&dir);
    let first = dir.join("first");
    let second = dir.join("second");
    let one = Job::new(
        vec![source.clone()],
        Options::default(),
        Profile::Debug,
        &first,
    )
    .run();
    let two = Job::new(vec![source], Options::default(), Profile::Debug, &second).run();
    assert_eq!(one, Outcome::Wrote(first.clone()));
    assert_eq!(two, Outcome::Wrote(second.clone()));
    assert_eq!(
        std::fs::read(&first).unwrap(),
        std::fs::read(&second).unwrap()
    );
}

#[test]
fn the_runner_keeps_submission_order_when_the_second_job_finishes_first() {
    let good_dir = workdir("order-good");
    let bad_dir = workdir("order-bad");
    let good = hello(&good_dir);
    let bad = bad_dir.join("count.lf");
    std::fs::write(
        &bad,
        "fn main() -> Nothing\n  pure\n\n  let n: Text = 1\n  return nothing\nend fn main\n",
    )
    .unwrap();
    let good_out = good_dir.join("out");
    let bad_out = bad_dir.join("out");
    let mut runner = Runner::with_workers(2);
    runner.submit(Job::new(
        vec![good],
        Options::default(),
        Profile::Debug,
        &good_out,
    ));
    runner.submit(Job::new(
        vec![bad],
        Options::default(),
        Profile::Debug,
        &bad_out,
    ));
    let outcomes = runner.run();
    assert_eq!(outcomes.len(), 2);
    assert_eq!(outcomes[0], Outcome::Wrote(good_out));
    assert!(matches!(
        outcomes[1],
        Outcome::Failed(Error::Diagnostics(_))
    ));
    assert!(!bad_out.exists());
}

#[test]
fn two_jobs_of_one_package_both_write() {
    let dir = workdir("same-root");
    let source = hello(&dir);
    let first = dir.join("first");
    let second = dir.join("second");
    let mut runner = Runner::with_workers(2);
    runner.submit(Job::new(
        vec![source.clone()],
        Options::default(),
        Profile::Debug,
        &first,
    ));
    runner.submit(Job::new(
        vec![source],
        Options::default(),
        Profile::Debug,
        &second,
    ));
    let outcomes = runner.run();
    assert_eq!(
        outcomes,
        vec![
            Outcome::Wrote(first.clone()),
            Outcome::Wrote(second.clone())
        ]
    );
    assert_eq!(
        std::fs::read(first).unwrap(),
        std::fs::read(second).unwrap()
    );
}

#[test]
fn debug_and_release_of_one_package_write_the_same_image() {
    let dir = workdir("profiles");
    let source = hello(&dir);
    let debug_out = dir.join(Profile::Debug.output_name());
    let release_out = dir.join(Profile::Release.output_name());
    let mut runner = Runner::with_workers(2);
    runner.submit(Job::new(
        vec![source.clone()],
        Options::default(),
        Profile::Debug,
        &debug_out,
    ));
    runner.submit(Job::new(
        vec![source],
        Options::default(),
        Profile::Release,
        &release_out,
    ));
    let outcomes = runner.run();
    assert_eq!(
        outcomes,
        vec![
            Outcome::Wrote(debug_out.clone()),
            Outcome::Wrote(release_out.clone())
        ]
    );
    assert_eq!(
        std::fs::read(debug_out).unwrap(),
        std::fs::read(release_out).unwrap()
    );
}

#[test]
fn a_job_stopped_at_a_stage_returns_its_view_and_writes_nothing() {
    let dir = workdir("stopped");
    let source = hello(&dir);
    let output = dir.join("hello-out");
    let program = build::check(std::slice::from_ref(&source), &Options::default()).unwrap();
    for stage in [Stage::Check, Stage::Tir, Stage::Lir, Stage::Asm] {
        let job = Job {
            stop: stage,
            ..Job::new(
                vec![source.clone()],
                Options::default(),
                Profile::Debug,
                &output,
            )
        };
        let expected = if stage == Stage::Check {
            String::new()
        } else {
            build::view(stage, &program).unwrap()
        };
        assert_eq!(job.run(), Outcome::Stopped(expected), "{stage:?}");
        assert!(!output.exists(), "{stage:?} wrote an artifact");
    }
    assert!(
        build::view(Stage::Tir, &program)
            .unwrap()
            .contains("hello.lf")
    );
}

#[test]
fn a_check_job_does_not_apply_link_rules() {
    let dir = workdir("check-no-main");
    let source = dir.join("lib.lf");
    std::fs::write(
        &source,
        "fn one() -> Int\n  pure\n  example \"one\"\n    -> 1\n  end\n\n  return 1\nend fn one\n",
    )
    .unwrap();
    let job = |stop| Job {
        stop,
        ..Job::new(
            vec![source.clone()],
            Options::default(),
            Profile::Debug,
            dir.join("out"),
        )
    };
    assert_eq!(job(Stage::Check).run(), Outcome::Stopped(String::new()));
    assert!(matches!(
        job(Stage::Tir).run(),
        Outcome::Failed(Error::Diagnostics(ref d)) if d.iter().any(|d| d.code == "L074")
    ));
}

#[test]
fn an_in_memory_job_hands_back_its_checked_program() {
    let job = |stop| Job {
        stop,
        ..Job::memory("hello", HELLO)
    };
    let Outcome::Program(program) = job(Stage::Program).run() else {
        panic!("a program job hands back the checked program");
    };
    let tir = build::view(Stage::Tir, &program).unwrap();
    assert!(tir.contains("hello.lf"), "{tir}");
    for stage in [Stage::Tir, Stage::Lir, Stage::Asm] {
        assert_eq!(
            job(stage).run(),
            Outcome::Stopped(build::view(stage, &program).unwrap()),
            "{stage:?}"
        );
    }
}

#[test]
fn an_in_memory_check_job_does_not_apply_link_rules() {
    let source =
        "fn one() -> Int\n  pure\n  example \"one\"\n    -> 1\n  end\n\n  return 1\nend fn one\n";
    let job = |stop| Job {
        stop,
        ..Job::memory("lib", source)
    };
    assert_eq!(job(Stage::Check).run(), Outcome::Stopped(String::new()));
    assert!(matches!(
        job(Stage::Program).run(),
        Outcome::Failed(Error::Diagnostics(ref d)) if d.iter().any(|d| d.code == "L074")
    ));
}

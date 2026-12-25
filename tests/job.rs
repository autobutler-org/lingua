//! A compile job writes the executable it was given, and a failed job writes nothing.

use std::path::PathBuf;

use lingua::build::{self, Error, Job, Outcome, Profile, Runner, Stage};
use lingua::check::{Cache, Options};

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
fn release_of_one_package_writes_a_smaller_image_than_debug() {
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
    let [debug, release] = [debug_out, release_out].map(|out| std::fs::read(out).unwrap().len());
    assert!(release < debug, "release {release}, debug {debug}");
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

const LIB: &str = "fn greeting() -> Text\n  pure\n  example \"greets\"\n    -> \"hello\"\n  end\n\n  return \"hello\"\nend fn greeting\n";
const APP: &str = "import greeting from \"lib\"\n\nfn main() -> Nothing\n  pure\n\n  log(greeting())\n  return nothing\nend fn main\n";

// Runs one job of `dir` on `runner`; the image it wrote, or its diagnostics
fn build_on(
    runner: &mut Runner,
    dir: &std::path::Path,
    cache: Cache,
    profile: Profile,
) -> Result<Vec<u8>, Vec<lingua::check::Diagnostic>> {
    let output = dir.join("bin").join(profile.output_name());
    let options = Options {
        cache,
        ..Options::default()
    };
    runner.submit(Job::new(vec![dir.to_path_buf()], options, profile, &output));
    match runner.run().remove(0) {
        Outcome::Wrote(path) => Ok(std::fs::read(path).unwrap()),
        Outcome::Failed(Error::Diagnostics(diagnostics)) => Err(diagnostics),
        other => panic!("unexpected outcome: {other:?}"),
    }
}

fn package(name: &str) -> PathBuf {
    let dir = workdir(name);
    std::fs::write(dir.join("lingua.toml"), "version = \"lingua1\"\n").unwrap();
    std::fs::write(dir.join("lib.lf"), LIB).unwrap();
    std::fs::write(dir.join("app.lf"), APP).unwrap();
    dir
}

// What a runner with no cache does with `dir` now
fn cold(dir: &std::path::Path) -> Result<Vec<u8>, Vec<lingua::check::Diagnostic>> {
    cold_as(dir, Profile::Debug)
}

fn cold_as(
    dir: &std::path::Path,
    profile: Profile,
) -> Result<Vec<u8>, Vec<lingua::check::Diagnostic>> {
    build_on(&mut Runner::new(), dir, Cache::Default, profile)
}

#[test]
fn a_cached_runner_shares_one_check_between_profiles_and_repeats() {
    let dir = package("cache-share");
    let mut runner = Runner::with_workers(2).cached();
    let debug = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    let first = runner.stats();
    assert_eq!((first.parse_hits, first.parse_misses), (0, 2));
    assert_eq!((first.check_hits, first.check_misses), (0, 1));
    let release = build_on(&mut runner, &dir, Cache::Default, Profile::Release).unwrap();
    let second = runner.stats();
    assert_eq!((second.parse_hits, second.parse_misses), (2, 2));
    assert_eq!((second.check_hits, second.check_misses), (1, 1));
    // The profile is part of the function key
    assert_eq!(second.function_hits, 0);
    let again = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    let third = runner.stats();
    assert_eq!(third.check_hits, 2);
    assert_eq!(third.function_hits, first.function_misses);
    assert_eq!(third.function_misses, second.function_misses);
    let cold = cold(&dir).unwrap();
    assert!(debug == cold && again == cold);
    let cold = cold_as(&dir, Profile::Release).unwrap();
    assert!(release == cold && release != debug);
}

#[test]
fn a_check_job_and_a_build_job_share_one_check() {
    let dir = workdir("cache-stages");
    let source = dir.join("lib.lf");
    std::fs::write(&source, LIB).unwrap();
    let mut runner = Runner::new().cached();
    let mut run = |stop| {
        runner.submit(Job {
            stop,
            ..Job::new(
                vec![source.clone()],
                Options::default(),
                Profile::Debug,
                dir.join("out"),
            )
        });
        runner.run().remove(0)
    };
    // The link rules apply to the build only, whichever ran first
    let no_main = |outcome: &Outcome| matches!(outcome, Outcome::Failed(Error::Diagnostics(d)) if d[0].code == "L074");
    assert!(no_main(&run(Stage::Write)));
    assert_eq!(run(Stage::Check), Outcome::Stopped(String::new()));
    assert!(no_main(&run(Stage::Tir)));
    let stats = runner.stats();
    assert_eq!((stats.check_hits, stats.check_misses), (2, 1));
}

#[test]
fn an_edit_invalidates_only_what_it_changes() {
    let dir = package("cache-edit");
    let mut runner = Runner::new().cached();
    let before = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    let first = runner.stats();

    // A comment below the code: one module parses again, and no function is encoded again
    std::fs::write(dir.join("lib.lf"), format!("{LIB}\n// a comment\n")).unwrap();
    let commented = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    assert_eq!(commented, cold(&dir).unwrap());
    let second = runner.stats();
    assert_eq!((second.parse_hits, second.parse_misses), (1, 3));
    assert_eq!((second.check_hits, second.check_misses), (0, 2));
    assert_eq!(second.function_misses, first.function_misses);

    // Above the code, it moves the lines of the module's one function in a debug build
    std::fs::write(dir.join("lib.lf"), format!("// a comment\n{LIB}")).unwrap();
    let moved = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    assert_eq!(moved, cold(&dir).unwrap());
    assert_ne!(moved, commented);
    let third = runner.stats();
    assert_eq!(third.function_misses, second.function_misses + 1);

    // Code in an imported module
    std::fs::write(dir.join("lib.lf"), LIB.replace("hello", "goodbye")).unwrap();
    let edited = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    assert_eq!(edited, cold(&dir).unwrap());
    assert_ne!(edited, before);

    // An imported module that no longer checks, twice, then `lingua.toml`, then neither
    std::fs::write(
        dir.join("lib.lf"),
        LIB.replace("return \"hello\"", "return 1"),
    )
    .unwrap();
    for _ in 0..2 {
        let broken = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap_err();
        assert_eq!(broken, cold(&dir).unwrap_err());
        assert_eq!((broken[0].code, &*broken[0].path), ("L020", "lib.lf"));
    }
    // Then one that no longer parses
    std::fs::write(dir.join("lib.lf"), "fn").unwrap();
    let unparsed = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap_err();
    assert_eq!(unparsed, cold(&dir).unwrap_err());
    assert_eq!((unparsed[0].code, &*unparsed[0].path), ("L001", "lib.lf"));
    std::fs::write(dir.join("lib.lf"), LIB).unwrap();
    std::fs::write(dir.join("lingua.toml"), "version = \"lingua2\"\n").unwrap();
    let toml = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap_err();
    assert_eq!(toml[0].code, "L050");
    std::fs::write(dir.join("lingua.toml"), "version = \"lingua1\"\n").unwrap();
    let restored = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    assert_eq!(restored, before);
}

#[test]
fn the_compile_program_is_part_of_the_check_key() {
    let dir = package("cache-compile-program");
    let mut runner = Runner::new().cached();
    build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    std::fs::write(dir.join("build.lf"), HELLO).unwrap();
    let found = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap_err();
    assert_eq!(found[0].path, "build.lf");
}

#[test]
fn refresh_bypasses_the_cache_and_refreshes_it() {
    let dir = package("cache-refresh");
    let mut runner = Runner::new().cached();
    let first = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    let before = runner.stats();
    let refreshed = build_on(&mut runner, &dir, Cache::Refresh, Profile::Debug).unwrap();
    let after = runner.stats();
    assert_eq!(refreshed, first);
    assert_eq!(
        (after.parse_hits, after.check_hits, after.function_hits),
        (0, 0, 0)
    );
    assert_eq!(after.parse_misses, 2 * before.parse_misses);
    assert_eq!(after.check_misses, 2);
    assert_eq!(after.function_misses, 2 * before.function_misses);
    build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    assert_eq!(runner.stats().check_hits, 1);
}

const PROVIDED: &str = "type Row\n  pure\n  comptime\n    return record_from_fields([RecordField(\"id\", type(Int))])\n  end\nend type Row\n\nfn main() -> Nothing\n  pure\n\n  let row = Row(id: 1)\n  let id: Int = row.id\n  assert id == 1, \"id\"\n  return nothing\nend fn main\n";

#[test]
fn a_provided_file_is_part_of_the_check_key() {
    let dir = workdir("cache-provided");
    std::fs::write(dir.join("rows.lf"), PROVIDED).unwrap();
    let provided = dir.join("provided").join("rows.lf");
    let mut runner = Runner::new().cached();
    let mut run = |cache| build_on(&mut runner, &dir, cache, Profile::Debug);
    // The first run executes the provider, so it is not cached; the next reads its file
    run(Cache::Default).unwrap();
    let written = std::fs::read_to_string(&provided).unwrap();
    run(Cache::Default).unwrap();
    run(Cache::Default).unwrap();

    // An edit is used, and `--refresh` replaces it
    std::fs::write(&provided, written.replace("Int", "Text")).unwrap();
    let edited = run(Cache::Default).unwrap_err();
    assert!(edited.iter().any(|d| d.code == "L020"), "{edited:?}");
    run(Cache::Refresh).unwrap();
    assert_eq!(std::fs::read_to_string(&provided).unwrap(), written);
    run(Cache::Default).unwrap();

    // A cached check does not hide that the file is gone
    std::fs::remove_file(&provided).unwrap();
    let offline = run(Cache::Offline).unwrap_err();
    assert_eq!(offline[0].code, "L071");
    run(Cache::Default).unwrap();
    assert_eq!(std::fs::read_to_string(&provided).unwrap(), written);

    let stats = runner.stats();
    assert_eq!((stats.check_hits, stats.check_misses), (2, 6));
}

#[test]
fn a_check_that_read_a_file_is_not_cached() {
    let dir = workdir("cache-fs");
    std::fs::write(
        dir.join("app.lf"),
        "const BANNER: Text\n  reads fs\n  = fs.read(\"banner.txt\") or fail \"no banner\"\n\nfn main() -> Nothing\n  pure\n\n  log(BANNER)\n  return nothing\nend fn main\n",
    )
    .unwrap();
    let mut runner = Runner::new().cached();
    for text in ["one", "two"] {
        std::fs::write(dir.join("banner.txt"), text).unwrap();
        let image = build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
        assert_eq!(image, cold(&dir).unwrap());
        assert!(image.windows(3).any(|w| w == text.as_bytes()), "{text}");
    }
    assert_eq!(runner.stats().check_hits, 0);
}

#[test]
fn a_runner_without_a_cache_counts_nothing() {
    let dir = package("cache-off");
    let mut runner = Runner::new();
    for _ in 0..2 {
        build_on(&mut runner, &dir, Cache::Default, Profile::Debug).unwrap();
    }
    assert_eq!(runner.stats(), build::Stats::default());
}

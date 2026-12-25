//! The differential oracle for the optimizer: every `tests/e2e/*.lf` case runs as `Debug` and
//! as `Release` LIR in the evaluator. `Debug` must match the case's expected stdout, stderr,
//! and exit code; `Release` must match `Debug` byte for byte. On linux/amd64 both native
//! images of every case and of the Euler entrypoint also run and must agree.

use std::path::{Path, PathBuf};

use crate::build::lir_eval::run_full;
use crate::build::{Profile, check, lower_with};
use crate::check::Options;

// Deep enough for `deep_recursion`'s `depth(1000)`; its `depth(100000000)` still overflows
const MAX_DEPTH: usize = 20_000;

// stdout, stderr, and exit code
type Run = (Vec<u8>, Vec<u8>, i64);

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn cases() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(root().join("tests/e2e"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "lf"))
        .collect();
    found.sort();
    assert!(!found.is_empty(), "no .lf cases under tests/e2e");
    found
}

fn expected(source: &Path) -> Run {
    let read = |ext| std::fs::read(source.with_extension(ext)).unwrap_or_default();
    let exit = String::from_utf8_lossy(&read("exit"))
        .trim()
        .parse()
        .unwrap_or(0);
    (read("stdout"), read("stderr"), exit)
}

// Each run gets its own thread: the evaluator recurses on the host stack, and the cases with
// a hundred million tail calls take seconds, so they run beside the rest
const STACK: usize = 64 << 20;

fn spawn<'scope, T: Send + 'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    f: impl FnOnce() -> T + Send + 'scope,
) -> std::thread::ScopedJoinHandle<'scope, T> {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn_scoped(scope, f)
        .unwrap()
}

// The `Debug` and `Release` runs of `source` in the evaluator
fn eval(source: &Path) -> Result<(Run, Run), String> {
    let program = check(&[source.to_path_buf()], &Options::default())
        .map_err(|err| format!("check: {err:?}"))?;
    let [debug, release] = [Profile::Debug, Profile::Release].map(|profile| {
        lower_with(&program, profile).map_err(|err| format!("{profile:?} lower: {err:?}"))
    });
    let (debug, release) = (debug?, release?);
    Ok(std::thread::scope(|scope| {
        let [debug, release] = [&debug, &release].map(|lowered| {
            spawn(scope, move || {
                run_full(lowered, &[b"./lingua-out"], MAX_DEPTH)
            })
        });
        (debug.join().unwrap(), release.join().unwrap())
    }))
}

fn show((stdout, stderr, exit): &Run) -> String {
    format!(
        "exit {exit}, stdout {:?}, stderr {:?}",
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr)
    )
}

#[test]
fn release_lir_behaves_as_debug_lir_on_every_case() {
    let cases = cases();
    let runs: Vec<Result<(Run, Run), String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .iter()
            .map(|source| spawn(scope, move || eval(source)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let failures: Vec<String> = cases
        .iter()
        .zip(runs)
        .filter_map(|(source, runs)| {
            let name = source.file_name().unwrap().to_string_lossy().into_owned();
            let want = expected(source);
            match runs {
                Err(err) => Some(format!("{name}: {err}")),
                Ok((debug, _)) if debug != want => Some(format!(
                    "{name}: debug LIR\n    expected {}\n    got      {}",
                    show(&want),
                    show(&debug)
                )),
                Ok((debug, release)) if release != debug => Some(format!(
                    "{name}: release LIR differs from debug\n    debug   {}\n    release {}",
                    show(&debug),
                    show(&release)
                )),
                Ok(_) => None,
            }
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn native(source: &Path, profile: Profile, dir: &Path) -> Result<Run, String> {
    let program = check(&[source.to_path_buf()], &Options::default())
        .map_err(|err| format!("check: {err:?}"))?;
    let image = crate::build::build_tir(&program, crate::build::Link::Static, profile)
        .map_err(|err| format!("{err:?}"))?;
    // One file name for both, since `process.program` prints it
    let out = dir.join(format!("{profile:?}")).join("lingua-out");
    crate::build::write_image(&out, &image).map_err(|err| err.to_string())?;
    let output = std::process::Command::new(&out)
        .current_dir(out.parent().unwrap())
        .output()
        .map_err(|err| format!("run {}: {err}", out.display()))?;
    Ok((
        output.stdout,
        output.stderr,
        output.status.code().map_or(-1, i64::from),
    ))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn release_binaries_behave_as_debug_binaries() {
    // The Euler entrypoint is too slow for the evaluator and asserts its own answers
    let mut sources = cases();
    sources.push(root().join("euler/euler.lf"));
    let failures: Vec<String> = sources
        .iter()
        .filter_map(|source| {
            let name = source.strip_prefix(root()).unwrap().display().to_string();
            let dir = root()
                .join("target/tmp/opt_parity")
                .join(name.replace('/', "_"));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let runs = native(source, Profile::Debug, &dir)
                .and_then(|debug| Ok((debug, native(source, Profile::Release, &dir)?)));
            match runs {
                Ok((debug, release)) if debug == release => None,
                Ok((debug, release)) => Some(format!(
                    "{name}: release binary differs from debug\n    debug   {}\n    release {}",
                    show(&debug),
                    show(&release)
                )),
                Err(err) => Some(format!("{name}: {err}")),
            }
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

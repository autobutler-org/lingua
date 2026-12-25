use std::path::{Path, PathBuf};
use std::process::ExitCode;

use lingua::ast::dump;
use lingua::build::{self, Stage};
use lingua::check::{self, Cache, Diagnostic, Options};
use lingua::lex::{TokenKind, lex_source};
use lingua::parse::parse_source;

const USAGE: &str = "usage: lingua <command> [args]

commands:
  lex <file.lf>       print the tokens in a source file, one per line
  parse <file.lf>     print the untyped AST of a source file as an S-expression
  check [--format text|json] [--profile-examples] [PATH ...]
                      typecheck modules and their imports; silent when clean. `--format json`
                      prints the diagnostics as a JSON array on stdout (`[]` when clean), with
                      machine-applicable `edits` for L031, L032, and L079.
                      `--profile-examples` then prints the ten examples and comptime roots
                      that used the most of their 100_000 steps of fuel to stderr
  check --explain L031
                      print the catalog text for a diagnostic code
  fmt [--check] [--source-root PATH] [PATH ...]
                      rewrite modules in canonical layout; --check lists files that would change
  expand [PATH ...]   print each module after comptime as source: consts and `comptime`
                      folded to literals, generated types and macro splices in place
  pack FILE           print FILE for a prompt, its imports' declarations and signatures first,
                      then the types they name from other modules
  pack --fn NAME [--callers] FILE
                      pack only what NAME uses, then NAME's source; --callers adds each call
                      of NAME in the source root's modules that import it
  lsp [--stdio] [--live]
                      serve an editor over stdin and stdout (Language Server Protocol 3.17):
                      diagnostics, hover, definition, quick fixes, and formatting, from the
                      unsaved buffers. It writes nothing; `--live` runs provider effects and
                      writes `provided/`, as `check` does
  build [PATH ...]    check, then build a linux/amd64 executable at ./lingua-out
  run [PATH] [-- ARGS...]
                      check like build, then run `main` on the interpreter on this host;
                      ARGS fill `Process.args`, and nothing is written
  tir PATH            print the typed IR of PATH as an S-expression
  lir [--profile debug|release] PATH
                      print the LIR that `build` lowers PATH to; the default profile is debug
  asm [--profile debug|release] PATH
                      print the amd64 instructions that `build` selects for PATH

PATH is a `.lf` file directly in the source root, or the source root itself (every module
in it); it defaults to `.`. The source root is the nearest directory upward with a
`lingua.toml`, else the directory of the path.

flags for check, expand, pack, build, and run:
  --source-root PATH  use PATH as the source root instead of the upward walk
  --refresh           run every provider effect again and replace the provider cache
  --offline           run no provider effect; a type missing from the cache is L071

flags for run:
  --fuel N            stop `main` with `fault L042` after N steps; omitted, `run` has no cap
                      like a built binary. `log` writes stderr as it runs, `clock.now` reads
                      the host clock, and an exception or fault is exit 1
  --trace             after the program, print a table to stderr of each function's fuel,
                      calls, tail calls, bytes allocated, and peak live heap, most fuel first

flags for build:
  --dynamic           link the system C library (libc.so.6 through /lib64/ld-linux-x86-64.so.2)
                      instead of making raw system calls; the default is a static executable
  --profile debug|release
                      debug writes ./lingua-out; release writes ./lingua-out-release.
                      Name each once. Omit the flag for one debug job at ./lingua-out.
  --serve             listen in this source root until `lingua build --stop`
  --stop              stop the runner listening in this source root

In a source root with `build.lf`, `lingua build` (no path, or the root) checks and runs its
`main` and builds each job it passes to `build.submit`; it takes no other path and no
`--profile`, and `--dynamic` applies to every job. `lingua build FILE.lf` still builds that
file alone.

A build in a source root where `--serve` is listening submits its jobs there. With no
runner, it builds in this process. A failed job does not stop the runner.

Function examples run on the interpreter during check and build, then package examples; a
failing one is a diagnostic. `const`, `comptime`, and comptime bounds fold on the same
interpreter. A generative type (`type Name` whose body starts with an effect) and each
`provide` in a package `comptime` block expand to an ordinary `type` declaration, cached in
`provided/<module>.lf` under the source root and reused on later runs. `record_from_columns`
builds a record type from a `List<Column>`; `record_from_fields` and `sum_from_variants` build
a record or a sum whose field and payload types are type text, such as \"Int in 1 through 100\".
`types_from_openapi` turns an OpenAPI 3 JSON document into a module of types, and
`schema(module, \"Customer\")` takes one of them.
A macro is a function that returns `Expr`, built with `quote` and `unquote`; `comptime f(...)`
splices its tree into the caller before the caller is checked. `fs.read` reads under the
source root in a `reads fs` provider or const. `http_get` and `catalog.columns`
are reported as not supported yet.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["-h" | "--help"] | [_, "-h" | "--help"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        ["--version"] => {
            println!("lingua1");
            ExitCode::SUCCESS
        }
        ["lex", path] => lex(path),
        ["lex"] => usage_error("lex needs a file, e.g. `lingua lex examples/lex/money.lf`"),
        ["parse", path] => parse(path),
        ["parse"] => usage_error("parse needs a file, e.g. `lingua parse tests/corpus/order.lf`"),
        ["check", "--explain", code] => match check::explain(code) {
            Some(text) => {
                println!("{code}: {text}");
                ExitCode::SUCCESS
            }
            None => usage_error(&format!(
                "`{code}` is not an allocated diagnostic code; codes look like `L031`"
            )),
        },
        ["check", "--explain"] => {
            usage_error("--explain needs a code, e.g. `lingua check --explain L031`")
        }
        ["check", rest @ ..] => check_command(rest),
        ["fmt", rest @ ..] => lingua::fmt::command(rest),
        ["expand", rest @ ..] => with_flags(
            "expand",
            rest,
            false,
            |paths, options, _profiles, _link| match check::expand(&paths, &options) {
                Ok((text, diagnostics)) => {
                    print!("{text}");
                    if diagnostics.is_empty() {
                        ExitCode::SUCCESS
                    } else {
                        report(&diagnostics)
                    }
                }
                Err(err) => build_error(err.into()),
            },
        ),
        ["pack", rest @ ..] => {
            // `--fn NAME` and `--callers` are pack's own; the rest are the shared flags
            let focus = rest
                .iter()
                .position(|a| *a == "--fn")
                .map(|i| rest.get(i + 1).copied());
            let callers = rest.contains(&"--callers");
            let rest: Vec<&str> = rest
                .iter()
                .enumerate()
                .filter(|&(i, a)| {
                    *a != "--fn" && *a != "--callers" && !(i > 0 && rest[i - 1] == "--fn")
                })
                .map(|(_, a)| *a)
                .collect();
            let focus = match focus {
                Some(Some(name)) if !name.starts_with('-') => Some(name),
                Some(_) => {
                    return usage_error(
                        "--fn needs a declaration name, e.g. `lingua pack --fn order_total order.lf`",
                    );
                }
                None if callers => {
                    return usage_error(
                        "--callers needs --fn NAME, e.g. `lingua pack --fn order_total --callers order.lf`",
                    );
                }
                None => None,
            };
            pack(&rest, focus, callers)
        }
        ["lsp", rest @ ..] => lsp(rest),
        ["build", rest @ ..] => {
            with_flags("build", rest, true, |paths, options, profiles, link| {
                build_paths(&paths, &options, &profiles, link)
            })
        }
        ["run", rest @ ..] => run(rest),
        ["tir", path] => view(path, Stage::Tir),
        ["tir"] => usage_error("tir needs a path, e.g. `lingua tir tests/e2e/hello.lf`"),
        ["lir", rest @ ..] => backend_view("lir", rest, Stage::Lir),
        ["asm", rest @ ..] => backend_view("asm", rest, Stage::Asm),
        [] => usage_error("no command given"),
        [command, ..] => usage_error(&format!("unknown command `{command}`")),
    }
}

fn lsp(args: &[&str]) -> ExitCode {
    let known = |arg: &&&str| matches!(**arg, "--stdio" | "--live");
    match args.iter().find(|arg| !known(arg)) {
        Some(other) => usage_error(&format!(
            "lsp takes only `--stdio` and `--live`, not `{other}`; the editor opens the files"
        )),
        None => lingua::lsp::run(args.contains(&"--live")),
    }
}

fn pack(args: &[&str], focus: Option<&str>, callers: bool) -> ExitCode {
    with_flags(
        "pack",
        args,
        false,
        |paths, options, _profiles, _link| match check::pack(&paths, &options, focus, callers) {
            Ok((out, clean)) => match std::io::Write::write_all(&mut std::io::stdout(), &out) {
                Ok(()) if clean => ExitCode::SUCCESS,
                _ => ExitCode::FAILURE,
            },
            Err(err) => build_error(err.into()),
        },
    )
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("error: {message}\n\n{USAGE}");
    ExitCode::from(2)
}

// Parses `--source-root PATH`, `--refresh`, `--offline`, and (build only) `--dynamic`,
// `--profile`, `--serve`, and `--stop`.
fn with_flags(
    command: &str,
    args: &[&str],
    build: bool,
    run: impl FnOnce(Vec<PathBuf>, Options, Vec<build::Profile>, build::Link) -> ExitCode,
) -> ExitCode {
    let mut options = Options::default();
    let mut paths = Vec::new();
    let mut profiles = Vec::new();
    let mut link = build::Link::Static;
    let (mut refresh, mut offline) = (false, false);
    let (mut serve, mut stop) = (false, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--source-root" => match args.next() {
                Some(root) => options.source_root = Some(PathBuf::from(root)),
                None => return usage_error("--source-root needs a directory"),
            },
            "--refresh" => refresh = true,
            "--offline" => offline = true,
            "--dynamic" if build => link = build::Link::Dynamic,
            "--static" if build => {
                return usage_error(
                    "static is the default on linux; darwin binaries always link libSystem; remove --static",
                );
            }
            "--profile" if build => match args.next() {
                Some(name) => match build::Profile::parse(name) {
                    Some(profile) if profiles.contains(&profile) => {
                        return usage_error(&format!(
                            "`--profile {name}` was given twice; name each profile once"
                        ));
                    }
                    Some(profile) => profiles.push(profile),
                    None => {
                        return usage_error(&format!(
                            "`--profile {name}` is not a profile; use `debug` or `release`"
                        ));
                    }
                },
                None => return usage_error("`--profile` needs `debug` or `release`"),
            },
            "--serve" if build => serve = true,
            "--stop" if build => stop = true,
            flag if flag.starts_with('-') => {
                return usage_error(&format!("unknown flag `{flag}` for {command}"));
            }
            path => paths.push(PathBuf::from(path)),
        }
    }
    options.cache = match (refresh, offline) {
        (true, true) => {
            return usage_error("--refresh and --offline cannot be used together; pick one");
        }
        (true, false) => Cache::Refresh,
        (false, true) => Cache::Offline,
        (false, false) => Cache::Default,
    };
    if serve && stop {
        return usage_error("`--serve` and `--stop` cannot be used together; pick one");
    }
    if link == build::Link::Dynamic && (serve || stop) {
        let which = if serve { "--serve" } else { "--stop" };
        return usage_error(&format!(
            "`{which}` does not take `--dynamic`; the submitted job names its link mode"
        ));
    }
    if serve {
        return serve_command(&paths, &options, &profiles);
    }
    if stop {
        return stop_command(&paths, &options, &profiles);
    }
    run(paths, options, profiles, link)
}

fn check_command(args: &[&str]) -> ExitCode {
    let (json, mut rest) = match json_flag(args) {
        Ok(parsed) => parsed,
        Err(code) => return code,
    };
    let given = rest.len();
    rest.retain(|arg| *arg != "--profile-examples");
    let costs = (rest.len() < given).then(lingua::eval::Costs::default);
    with_flags("check", &rest, false, |paths, options, _, _| {
        let options = Options {
            costs: costs.clone(),
            ..options
        };
        let code = if json {
            check_json(&paths, &options)
        } else {
            run_stopped(paths, options, Stage::Check)
        };
        if let Some(costs) = &costs {
            eprint!("{}", lingua::eval::examples_table(costs));
        }
        code
    })
}

// Takes `--format text|json` out of `check`'s arguments: whether it is `json`, and the rest
fn json_flag<'a>(args: &[&'a str]) -> Result<(bool, Vec<&'a str>), ExitCode> {
    let Some(i) = args.iter().position(|arg| *arg == "--format") else {
        return Ok((false, args.to_vec()));
    };
    let json = match args.get(i + 1) {
        Some(&"text") => false,
        Some(&"json") => true,
        Some(other) => {
            return Err(usage_error(&format!(
                "`--format {other}` is not a format; use `text` or `json`"
            )));
        }
        None => return Err(usage_error("`--format` needs `text` or `json`")),
    };
    let rest = args[..i].iter().chain(&args[i + 2..]).copied().collect();
    Ok((json, rest))
}

// `lingua check --format json`: every diagnostic as one JSON array on stdout, `[]` when clean
fn check_json(paths: &[PathBuf], options: &Options) -> ExitCode {
    match check::check(paths, options) {
        Ok(_) => {
            println!("[]");
            ExitCode::SUCCESS
        }
        Err(check::Error::Diagnostics(diagnostics)) => {
            println!("{}", check::json(&diagnostics));
            ExitCode::FAILURE
        }
        Err(check::Error::Usage(message)) => usage_error(&message),
    }
}

fn read(path: &str) -> Option<Vec<u8>> {
    std::fs::read(path)
        .map_err(|err| {
            eprintln!("error: cannot read `{path}`: {err}\ncheck the path and try again");
        })
        .ok()
}

fn report(diagnostics: &[Diagnostic]) -> ExitCode {
    for diagnostic in diagnostics {
        eprint!("{diagnostic}");
    }
    ExitCode::FAILURE
}

fn lex(path: &str) -> ExitCode {
    let Some(bytes) = read(path) else {
        return ExitCode::FAILURE;
    };
    match lex_source(&bytes) {
        Ok(tokens) => {
            for token in tokens.iter().filter(|token| token.kind != TokenKind::Eof) {
                println!("{token}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => report(&[Diagnostic::from_parse(
            &err.into(),
            path,
            &String::from_utf8_lossy(&bytes),
        )]),
    }
}

fn parse(path: &str) -> ExitCode {
    let Some(bytes) = read(path) else {
        return ExitCode::FAILURE;
    };
    let key = std::path::Path::new(path)
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    let source = String::from_utf8_lossy(&bytes);
    match parse_source(&bytes, &key) {
        Ok(module) => {
            print!("{}", dump(&module));
            ExitCode::SUCCESS
        }
        Err(diagnostics) => report(
            &diagnostics
                .iter()
                .map(|d| Diagnostic::from_parse(d, path, &source))
                .collect::<Vec<_>>(),
        ),
    }
}

const HOST_IS_LINUX_AMD64: bool = cfg!(all(target_os = "linux", target_arch = "x86_64"));

fn build_error(err: build::Error) -> ExitCode {
    match err {
        build::Error::Usage(message) => usage_error(&message),
        build::Error::Diagnostics(diagnostics) => report(&diagnostics),
        build::Error::Internal(message) => {
            eprintln!(
                "error: {message}\nthis is a bug in lingua; please report it with the source that caused it"
            );
            ExitCode::FAILURE
        }
        build::Error::Rendered(text) => {
            eprint!("{text}");
            ExitCode::FAILURE
        }
    }
}

fn shown_output(path: &Path) -> String {
    let text = path.display().to_string();
    if path.is_relative() && !text.starts_with('.') {
        format!("./{text}")
    } else {
        text
    }
}

fn runner_flags(
    which: &str,
    paths: &[PathBuf],
    options: &Options,
    profiles: &[build::Profile],
) -> Result<(), ExitCode> {
    if !paths.is_empty() {
        let message = if which == "--serve" {
            "`--serve` waits for jobs; run `lingua build PATH` to submit one"
        } else {
            "`--stop` does not take a path"
        };
        return Err(usage_error(message));
    }
    if !profiles.is_empty() {
        return Err(usage_error(&format!(
            "`{which}` does not take `--profile`; the submitted job names its profile"
        )));
    }
    if options.cache != Cache::Default {
        return Err(usage_error(&format!(
            "`{which}` does not take `--refresh` or `--offline`; the submitted job names the cache policy"
        )));
    }
    Ok(())
}

fn source_root(options: &Options) -> Result<PathBuf, ExitCode> {
    match check::resolve(&[], options.source_root.as_deref()) {
        Ok((root, _, _)) => Ok(root),
        Err(err) => Err(build_error(err.into())),
    }
}

fn serve_exit(err: build::serve::ServeError) -> ExitCode {
    match err {
        build::serve::ServeError::Usage(message) => usage_error(&message),
        build::serve::ServeError::Broken(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn serve_command(paths: &[PathBuf], options: &Options, profiles: &[build::Profile]) -> ExitCode {
    if let Err(code) = runner_flags("--serve", paths, options, profiles) {
        return code;
    }
    let root = match source_root(options) {
        Ok(root) => root,
        Err(code) => return code,
    };
    let listener = match build::serve::bind(&root) {
        Ok(listener) => listener,
        Err(err) => return serve_exit(err),
    };
    println!(
        "listening for jobs at {}\n`lingua build` in this source root submits here. Stop with `lingua build --stop`.",
        listener.path().display()
    );
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let mut runner = build::Runner::new().cached();
    match listener.run(&mut runner) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => serve_exit(err),
    }
}

fn stop_command(paths: &[PathBuf], options: &Options, profiles: &[build::Profile]) -> ExitCode {
    if let Err(code) = runner_flags("--stop", paths, options, profiles) {
        return code;
    }
    let root = match source_root(options) {
        Ok(root) => root,
        Err(code) => return code,
    };
    match build::serve::stop(&root) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => usage_error(&format!(
            "no runner is listening in {}; start one with `lingua build --serve`",
            root.display()
        )),
        Err(err) => serve_exit(err),
    }
}

fn take_standing(
    jobs: &[build::Job],
) -> Result<Option<Vec<build::Outcome>>, build::serve::ServeError> {
    let job = &jobs[0];
    let build::Input::Paths(paths) = &job.input else {
        return Ok(None);
    };
    let Ok((root, _, _)) = check::resolve(paths, job.options.source_root.as_deref()) else {
        return Ok(None);
    };
    build::serve::submit(&root, jobs)
}

fn build_paths(
    paths: &[PathBuf],
    options: &Options,
    profiles: &[build::Profile],
    link: build::Link,
) -> ExitCode {
    let jobs = match build::compile_jobs(paths, options, profiles) {
        Ok(Some(jobs)) => jobs,
        Ok(None) => {
            let profiles = if profiles.is_empty() {
                &[build::Profile::Debug][..]
            } else {
                profiles
            };
            profiles
                .iter()
                .map(|profile| {
                    build::Job::new(
                        paths.to_vec(),
                        options.clone(),
                        *profile,
                        profile.output_name(),
                    )
                })
                .collect()
        }
        Err(err) => return build_error(err),
    };
    // `--dynamic` applies to every job, including those a compile program submits
    let jobs: Vec<build::Job> = jobs
        .into_iter()
        .map(|job| build::Job { link, ..job })
        .collect();
    let outputs: Vec<PathBuf> = jobs.iter().map(|job| job.output.clone()).collect();
    match take_standing(&jobs) {
        Ok(Some(outcomes)) => report_outcomes(&outputs, outcomes),
        Ok(None) => {
            let mut runner = build::Runner::new();
            for job in jobs {
                runner.submit(job);
            }
            report_outcomes(&outputs, runner.run())
        }
        Err(err) => serve_exit(err),
    }
}

fn report_outcomes(outputs: &[PathBuf], outcomes: Vec<build::Outcome>) -> ExitCode {
    if outcomes.is_empty() {
        eprintln!(
            "error: lingua build submitted no job\nthis is a bug in lingua; please report it"
        );
        return ExitCode::FAILURE;
    }
    if outputs.len() != outcomes.len() {
        eprintln!(
            "error: lingua build lost a job outcome\nthis is a bug in lingua; please report it"
        );
        return ExitCode::FAILURE;
    }
    let many = outcomes.len() > 1;
    // 0 success, 1 a job failed, 2 usage. Usage outranks a diagnostic.
    let mut worst = 0u8;
    let mut reported_usage = false;
    for (output, outcome) in outputs.iter().zip(outcomes) {
        match outcome {
            build::Outcome::Wrote(path) => {
                if !HOST_IS_LINUX_AMD64 {
                    let shown = shown_output(&path);
                    eprintln!(
                        "note: {shown} is a linux/amd64 executable; run it here with `docker run --rm --platform linux/amd64 -v \"$PWD\":/w -w /w debian:bookworm-slim {shown}`"
                    );
                }
            }
            build::Outcome::Stopped(text) => print!("{text}"),
            build::Outcome::Program(_) => {
                let _ = build_error(build::Error::Internal(
                    "the CLI submitted a job that stops at the checked program".to_owned(),
                ));
                worst = worst.max(1);
            }
            build::Outcome::Failed(build::Error::Usage(message)) => {
                if !reported_usage {
                    let _ = usage_error(&message);
                    reported_usage = true;
                }
                worst = 2;
            }
            build::Outcome::Failed(err) => {
                if many {
                    eprintln!("{}:", shown_output(output));
                }
                let _ = build_error(err);
                worst = worst.max(1);
            }
            build::Outcome::Unwritten { path, error } => {
                let shown = shown_output(&path);
                eprintln!(
                    "error: cannot write `{shown}`: {error}\ncheck that the current directory is writable"
                );
                worst = worst.max(1);
            }
        }
    }
    match worst {
        0 => ExitCode::SUCCESS,
        2 => ExitCode::from(2),
        _ => ExitCode::FAILURE,
    }
}

// Checks `path` as a build would, with the default options, and prints its view at `stage`
fn view(path: &str, stage: Stage) -> ExitCode {
    run_stopped(vec![PathBuf::from(path)], Options::default(), stage)
}

// `lingua lir` and `lingua asm`: one path and an optional `--profile`, before or after it
fn backend_view(command: &str, args: &[&str], stage: Stage) -> ExitCode {
    let mut path = None;
    let mut profile = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--profile" => match args.next().map(|name| (name, build::Profile::parse(name))) {
                _ if profile.is_some() => {
                    return usage_error("`--profile` was given twice; name one profile");
                }
                Some((_, Some(parsed))) => profile = Some(parsed),
                Some((name, None)) => {
                    return usage_error(&format!(
                        "`--profile {name}` is not a profile; use `debug` or `release`"
                    ));
                }
                None => return usage_error("`--profile` needs `debug` or `release`"),
            },
            flag if flag.starts_with('-') => {
                return usage_error(&format!("unknown flag `{flag}` for {command}"));
            }
            _ if path.is_some() => {
                return usage_error(&format!("{command} takes one path"));
            }
            given => path = Some(PathBuf::from(given)),
        }
    }
    let Some(path) = path else {
        return usage_error(&format!(
            "{command} needs a path, e.g. `lingua {command} tests/e2e/hello.lf`"
        ));
    };
    let job = build::Job {
        stop: stage,
        ..build::Job::new(
            vec![path],
            Options::default(),
            profile.unwrap_or(build::Profile::Debug),
            PathBuf::new(),
        )
    };
    report_outcomes(&[PathBuf::new()], vec![job.run()])
}

// Runs one job in this process that stops at `stage` and writes no artifact
fn run_stopped(paths: Vec<PathBuf>, options: Options, stage: Stage) -> ExitCode {
    let job = build::Job {
        stop: stage,
        ..build::Job::new(paths, options, build::Profile::Debug, PathBuf::new())
    };
    report_outcomes(&[PathBuf::new()], vec![job.run()])
}

// `lingua run [--source-root PATH] [--refresh | --offline] [--fuel N] [--trace] [PATH] [-- ARGS...]`
fn run(args: &[&str]) -> ExitCode {
    let (flags, forwarded) = match args.iter().position(|&arg| arg == "--") {
        Some(at) => (&args[..at], &args[at + 1..]),
        None => (args, &[][..]),
    };
    let mut options = Options::default();
    let mut path = None;
    let mut fuel = None;
    let mut trace = false;
    let (mut refresh, mut offline) = (false, false);
    let mut flags = flags.iter();
    while let Some(&arg) = flags.next() {
        match arg {
            "--source-root" => match flags.next() {
                Some(root) => options.source_root = Some(PathBuf::from(root)),
                None => return usage_error("--source-root needs a directory"),
            },
            "--refresh" => refresh = true,
            "--offline" => offline = true,
            "--trace" => trace = true,
            "--fuel" => match flags.next().map(|n| n.parse::<u64>()) {
                Some(Ok(n)) if n > 0 => fuel = Some(n),
                _ => {
                    return usage_error(
                        "`--fuel` needs a positive number of steps, e.g. `lingua run --fuel 1000000 main.lf`",
                    );
                }
            },
            flag if flag.starts_with('-') => {
                return usage_error(&format!(
                    "unknown flag `{flag}` for run; put program arguments after `--`"
                ));
            }
            name if path.is_none() => path = Some(name),
            name => {
                return usage_error(&format!(
                    "run takes one path, and `{name}` is a second; put program arguments after `--`"
                ));
            }
        }
    }
    options.cache = match (refresh, offline) {
        (true, true) => {
            return usage_error("--refresh and --offline cannot be used together; pick one");
        }
        (true, false) => Cache::Refresh,
        (false, true) => Cache::Offline,
        (false, false) => Cache::Default,
    };
    let paths: Vec<PathBuf> = path.map(PathBuf::from).into_iter().collect();
    let program = match build::check(&paths, &options) {
        Ok(program) => program,
        Err(err) => return build_error(err),
    };
    let config = lingua::eval::RunConfig {
        argv: forwarded.iter().map(|&arg| arg.to_owned()).collect(),
        program_name: path.unwrap_or(".").to_owned(),
        fuel,
        live_clock: true,
        stream_logs: true,
        trace,
    };
    let (tail, exit) = lingua::eval::run(&program, &config);
    eprint!("{tail}");
    ExitCode::from(exit)
}

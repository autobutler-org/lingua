use std::path::{Path, PathBuf};
use std::process::ExitCode;

use lingua::ast::dump;
use lingua::build::{self, Stage, Target};
use lingua::check::{self, Cache, Diagnostic, Options};
use lingua::eval::CoverageReport;
use lingua::lex::{TokenKind, lex_source};
use lingua::parse::parse_source;

const USAGE: &str = "usage: lingua <command> [args]

commands:
  lex <file.lf>       print the tokens in a source file, one per line
  parse <file.lf>     print the untyped AST of a source file as an S-expression
  check [--format text|json] [--profile-examples] [--coverage] [--min-coverage N] [PATH ...]
                      typecheck modules and their imports; silent when clean. `--format json`
                      prints the diagnostics as a JSON array on stdout (`[]` when clean), with
                      machine-applicable `edits` for L031, L032, and L079.
                      `--profile-examples` then prints the ten examples and comptime roots
                      that used the most of their 100_000 steps of fuel to stderr.
                      `--coverage` prints to stdout how many branches the examples took, and
                      each one they did not; `--min-coverage N` does too, and is exit 1 when
                      that is less than N percent (0 through 100)
  check --mutate [--fn NAME] [PATH ...]
                      check, then make one small change at a time to each function in the
                      modules PATH names, or only to NAME (`<` to `<=`, `+` to `-`, an `if`
                      negated, an integer off by one), and print each change that no example
                      of the function and no package example notices. Exit 1 if there is one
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
  header FILE         check, then print the C header that a host adapter for the resource in FILE
                      implements; see docs/runtime-resources.md, Host ABI
  probe [--budget N] [--seed S] [--fn NAME] [PATH ...]
                      check, then call each `pure` function with values at the edges of its
                      parameter types and random ones; print each fault or exception with an
                      example that reproduces it, and exit 1 if there is one. An `Err` value
                      is not a finding
  lsp [--stdio] [--live]
                      serve an editor over stdin and stdout (Language Server Protocol 3.17):
                      diagnostics, hover, definition, quick fixes, and formatting, from the
                      unsaved buffers. It writes nothing; `--live` runs provider effects and
                      writes `provided/`, as `check` does
  build [PATH ...]    check, then build an executable for this host at ./lingua-out
  run [PATH] [-- ARGS...]
                      check like build, then run `main` on the interpreter on this host;
                      ARGS fill `Process.args`, and nothing is written
  tir PATH            print the typed IR of PATH as an S-expression
  lir [--profile debug|release] PATH
                      print the LIR that `build` lowers PATH to; the default profile is debug
  asm [--target TARGET] [--profile debug|release] PATH
                      print the instructions that `build` selects for PATH; the target defaults
                      to this host, or linux/amd64 when this host is not a supported target

PATH is a `.lf` file directly in the source root, or the source root itself (every module
in it); it defaults to `.`. The source root is the nearest directory upward with a
`lingua.toml`, else the directory of the path.

flags for check, expand, pack, header, probe, build, and run:
  --source-root PATH  use PATH as the source root instead of the upward walk
  --refresh           run every provider effect again and replace the provider cache
  --offline           run no provider effect; a type missing from the cache is L071

flags for probe:
  --budget N          call each function at most N times; the default is 256
  --seed S            draw other random values; the default is 0, and the same seed prints
                      the same report
  --fn NAME           probe only the function NAME

flags for run:
  --fuel N            stop `main` with `fault L042` after N steps; omitted, `run` has no cap
                      like a built binary. `log` writes stderr as it runs, `clock.now` reads
                      the host clock, `stdio` acts on this process's stdin and stdout, and
                      `fs.read_text` and `fs.write_text` act on any file you can read or write.
                      The exit code is the integer `main` returns, 0 for `Nothing`, and 1 after
                      an exception or fault
  --trace             after the program, print a table to stderr of each function's fuel,
                      calls, tail calls, bytes allocated, and peak live heap, most fuel first

flags for build:
  --target TARGET     build for linux/amd64, linux/arm64, darwin/arm64, or wasm32, from any
                      host; the default is this host. wasm32 writes a WebAssembly module to
                      ./lingua-out.wasm (release: ./lingua-out-release.wasm)
  --dynamic           on linux, link the system C library (libc.so.6) instead of making raw
                      system calls; the default is a static executable. darwin/arm64 always
                      links libSystem, so this changes nothing there, nor for wasm32
  --adapter MODULE.RESOURCE=PATH
                      implement the resource with the shared library at PATH, on linux only with
                      `--dynamic`; once per resource. `lingua header` prints the C interface.
                      Put the library next to the executable, which looks for it there
  --profile debug|release
                      debug writes ./lingua-out; release writes ./lingua-out-release.
                      Name each once. Omit the flag for one debug job at ./lingua-out.
  --serve             listen in this source root until `lingua build --stop`
  --stop              stop the runner listening in this source root

In a source root with `build.lf`, `lingua build` (no path, or the root) checks and runs its
`main` and builds each job it passes to `build.submit`; it takes no other path and no
`--profile`. `--dynamic` and `--adapter` apply to every job, and `--target` to each job whose target is
`Default`. `lingua build FILE.lf` still builds that file alone.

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
source root in a `reads fs` provider or const. `catalog.columns(\"orders\")` reads a table's
columns from the PostgreSQL database at `[db] url` in `lingua.toml`, in a `reads catalog`
provider or const. `http_get(\"https://...\")` fetches text in a `reads net` provider or const:
public addresses only, unless `[net] allow_non_public = true` is in `lingua.toml`, and trusting
the certificates in the file `SSL_CERT_FILE` names, when it is set.";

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
        ["expand", rest @ ..] => {
            with_flags(
                "expand",
                rest,
                false,
                |paths, options, _| match check::expand(&paths, &options) {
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
            )
        }
        ["pack", rest @ ..] => {
            // `--fn NAME` and `--callers` are pack's own; the rest are the shared flags
            let (focus, mut rest) = match fn_flag(rest, "pack --fn order_total order.lf") {
                Ok(parsed) => parsed,
                Err(code) => return code,
            };
            let given = rest.len();
            rest.retain(|arg| *arg != "--callers");
            let callers = rest.len() < given;
            if callers && focus.is_none() {
                return usage_error(
                    "--callers needs --fn NAME, e.g. `lingua pack --fn order_total --callers order.lf`",
                );
            }
            pack(&rest, focus, callers)
        }
        ["header", rest @ ..] => {
            with_flags(
                "header",
                rest,
                false,
                |paths, options, _| match check::header(&paths, &options) {
                    Ok(text) => {
                        print!("{text}");
                        ExitCode::SUCCESS
                    }
                    Err(err) => build_error(err.into()),
                },
            )
        }
        ["probe", rest @ ..] => probe(rest),
        ["lsp", rest @ ..] => lsp(rest),
        ["build", rest @ ..] => with_flags("build", rest, true, |paths, options, flags| {
            build_paths(&paths, &options, &flags)
        }),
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
    with_flags("pack", args, false, |paths, options, _| {
        match check::pack(&paths, &options, focus, callers) {
            Ok((out, clean)) => match std::io::Write::write_all(&mut std::io::stdout(), &out) {
                Ok(()) if clean => ExitCode::SUCCESS,
                _ => ExitCode::FAILURE,
            },
            Err(err) => build_error(err.into()),
        }
    })
}

fn probe(args: &[&str]) -> ExitCode {
    let mut config = lingua::probe::Config::default();
    // `--budget`, `--seed`, and `--fn` are probe's own; the rest are the shared flags
    let mut rest = Vec::new();
    let mut args = args.iter();
    while let Some(&arg) = args.next() {
        match arg {
            "--budget" => match args.next().map(|n| n.parse()) {
                Some(Ok(n)) if n > 0 => config.budget = n,
                _ => {
                    return usage_error(
                        "`--budget` needs a positive number of calls, e.g. `lingua probe --budget 1000 order.lf`",
                    );
                }
            },
            "--seed" => match args.next().map(|n| n.parse()) {
                Some(Ok(n)) => config.seed = n,
                _ => {
                    return usage_error(
                        "`--seed` needs a whole number that is not negative, e.g. `lingua probe --seed 7 order.lf`",
                    );
                }
            },
            "--fn" => match args.next() {
                Some(name) if !name.starts_with('-') => config.focus = Some((*name).to_owned()),
                _ => {
                    return usage_error(
                        "--fn needs a function name, e.g. `lingua probe --fn order_total order.lf`",
                    );
                }
            },
            "--source-root" => rest.extend([Some(arg), args.next().copied()].into_iter().flatten()),
            other => rest.push(other),
        }
    }
    with_flags(
        "probe",
        &rest,
        false,
        |paths, options, _| match lingua::probe::probe(&paths, &options, &config) {
            Ok((report, findings)) => {
                print!("{report}");
                ExitCode::from(u8::from(findings > 0))
            }
            Err(err) => build_error(err.into()),
        },
    )
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("error: {message}\n\n{USAGE}");
    ExitCode::from(2)
}

// The value of `--target`, after any earlier one
fn target_flag(earlier: Option<Target>, value: Option<&&str>) -> Result<Target, ExitCode> {
    let Some(name) = value else {
        return Err(usage_error(&format!("`--target` needs {}", Target::LIST)));
    };
    if earlier.is_some() {
        return Err(usage_error(
            "`--target` was given twice; build one target at a time, or submit a job per target from `build.lf`",
        ));
    }
    Target::parse(name).ok_or_else(|| {
        usage_error(&format!(
            "`--target {name}` is not a supported target; use {}",
            Target::LIST
        ))
    })
}

// The flags only `build` takes, besides `--serve` and `--stop`
struct BuildFlags {
    profiles: Vec<build::Profile>,
    link: build::Link,
    target: Option<Target>,
    adapters: Vec<build::Adapter>,
}

// The value of one more `--adapter`
fn adapter_flag(
    earlier: &[build::Adapter],
    value: Option<&&str>,
) -> Result<build::Adapter, ExitCode> {
    let form =
        "`--adapter` needs MODULE.RESOURCE=PATH, e.g. `--adapter fulfillment.db=./libshop_db.so`";
    let Some(adapter) = value.and_then(|value| build::Adapter::parse(value)) else {
        return Err(usage_error(form));
    };
    if earlier.iter().any(|a| a.resource == adapter.resource) {
        return Err(usage_error(&format!(
            "`--adapter {}` was given twice; name one library for each resource",
            adapter.resource
        )));
    }
    Ok(adapter)
}

// Parses `--source-root PATH`, `--refresh`, `--offline`, and (build only) `--target`,
// `--dynamic`, `--adapter`, `--profile`, `--serve`, and `--stop`.
fn with_flags(
    command: &str,
    args: &[&str],
    build: bool,
    run: impl FnOnce(Vec<PathBuf>, Options, BuildFlags) -> ExitCode,
) -> ExitCode {
    let mut options = Options::default();
    let mut paths = Vec::new();
    let mut profiles = Vec::new();
    let mut link = build::Link::Static;
    let mut target = None;
    let mut adapters = Vec::new();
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
            "--target" if build => match target_flag(target, args.next()) {
                Ok(named) => target = Some(named),
                Err(code) => return code,
            },
            "--dynamic" if build => link = build::Link::Dynamic,
            "--adapter" if build => match adapter_flag(&adapters, args.next()) {
                Ok(adapter) => adapters.push(adapter),
                Err(code) => return code,
            },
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
    if target.is_some() && (serve || stop) {
        let which = if serve { "--serve" } else { "--stop" };
        return usage_error(&format!(
            "`{which}` does not take `--target`; the submitted job names its target"
        ));
    }
    if !adapters.is_empty() && (serve || stop) {
        let which = if serve { "--serve" } else { "--stop" };
        return usage_error(&format!(
            "`{which}` does not take `--adapter`; the submitted job names its adapters"
        ));
    }
    if serve {
        return serve_command(&paths, &options, &profiles);
    }
    if stop {
        return stop_command(&paths, &options, &profiles);
    }
    let flags = BuildFlags {
        profiles,
        link,
        target,
        adapters,
    };
    run(paths, options, flags)
}

fn check_command(args: &[&str]) -> ExitCode {
    let (json, rest) = match json_flag(args) {
        Ok(parsed) => parsed,
        Err(code) => return code,
    };
    let (min, mut rest) = match min_coverage_flag(&rest) {
        Ok(parsed) => parsed,
        Err(code) => return code,
    };
    let mut take = |flag: &str| {
        let given = rest.len();
        rest.retain(|arg| *arg != flag);
        rest.len() < given
    };
    let mutate = take("--mutate");
    let costs = take("--profile-examples").then(lingua::eval::Costs::default);
    let coverage = (take("--coverage") || min.is_some()).then(lingua::eval::Coverage::default);
    let (only, rest) = match fn_flag(&rest, "check --mutate --fn order_total order.lf") {
        Ok(parsed) => parsed,
        Err(code) => return code,
    };
    if only.is_some() && !mutate {
        return usage_error(
            "--fn needs --mutate, e.g. `lingua check --mutate --fn order_total order.lf`",
        );
    }
    if mutate && json {
        return usage_error("`--mutate` prints text; drop `--format json`");
    }
    if mutate && coverage.is_some() {
        return usage_error(
            "`--mutate` does not take `--coverage` or `--min-coverage`; run each alone",
        );
    }
    with_flags("check", &rest, false, |paths, options, _| {
        let options = Options {
            costs: costs.clone(),
            coverage: coverage.clone(),
            ..options
        };
        let code = if json {
            check_json(&paths, &options)
        } else if mutate {
            check_mutants(&paths, &options, only)
        } else {
            run_stopped(paths, options, Stage::Check)
        };
        // Examples of a package that does not check may not all have run
        let report = coverage
            .as_ref()
            .filter(|_| code == ExitCode::SUCCESS)
            .map(CoverageReport::new);
        if let Some(report) = &report
            && !json
        {
            print!("{}", report.text());
        }
        if let Some(costs) = &costs {
            eprint!("{}", lingua::eval::examples_table(costs));
        }
        match (report, min) {
            (Some(report), Some(min)) if report.covered * 100 < min * report.total => {
                eprintln!(
                    "error: branch coverage {}% ({} of {}) is below `--min-coverage {min}`; add examples that take the uncovered branches",
                    report.percent(),
                    report.covered,
                    report.total
                );
                ExitCode::FAILURE
            }
            _ => code,
        }
    })
}

// Takes `--fn NAME` out of the arguments: the name, and the rest
fn fn_flag<'a>(
    args: &[&'a str],
    example: &str,
) -> Result<(Option<&'a str>, Vec<&'a str>), ExitCode> {
    let Some(i) = args.iter().position(|arg| *arg == "--fn") else {
        return Ok((None, args.to_vec()));
    };
    match args.get(i + 1) {
        Some(name) if !name.starts_with('-') => {
            let rest = args[..i].iter().chain(&args[i + 2..]).copied().collect();
            Ok((Some(name), rest))
        }
        _ => Err(usage_error(&format!(
            "--fn needs a declaration name, e.g. `lingua {example}`"
        ))),
    }
}

// `lingua check --mutate`: the check, then the mutants no example notices and the score
fn check_mutants(paths: &[PathBuf], options: &Options, only: Option<&str>) -> ExitCode {
    let checked = match check::check(paths, options) {
        Ok(checked) => checked,
        Err(err) => return build_error(err.into()),
    };
    let Some(score) = lingua::mutate::run(&checked, only) else {
        return usage_error(&format!(
            "no function `{}` to mutate; name one with a runtime body, other than `main`, in a module PATH names",
            only.unwrap_or_default()
        ));
    };
    for survivor in &score.survivors {
        println!("{survivor}");
    }
    let killed = score.total - score.survivors.len();
    println!("mutation score: {killed} / {}", score.total);
    if score.survivors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

// Takes `--min-coverage N` out of `check`'s arguments: `N`, and the rest
fn min_coverage_flag<'a>(args: &[&'a str]) -> Result<(Option<usize>, Vec<&'a str>), ExitCode> {
    let Some(i) = args.iter().position(|arg| *arg == "--min-coverage") else {
        return Ok((None, args.to_vec()));
    };
    match args.get(i + 1).map(|n| n.parse::<usize>()) {
        Some(Ok(min)) if min <= 100 => {
            let rest = args[..i].iter().chain(&args[i + 2..]).copied().collect();
            Ok((Some(min), rest))
        }
        _ => Err(usage_error(
            "`--min-coverage` needs a whole percent from 0 through 100, e.g. `lingua check --min-coverage 80`",
        )),
    }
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

// `lingua check --format json`: every diagnostic as one JSON array on stdout, `[]` when clean.
// With `--coverage`, one object holding that array and the coverage, `null` when not clean
fn check_json(paths: &[PathBuf], options: &Options) -> ExitCode {
    let (diagnostics, code) = match check::check(paths, options) {
        Ok(_) => ("[]".to_owned(), ExitCode::SUCCESS),
        Err(check::Error::Diagnostics(diagnostics)) => {
            (check::json(&diagnostics), ExitCode::FAILURE)
        }
        Err(check::Error::Usage(message)) => return usage_error(&message),
    };
    match &options.coverage {
        Some(coverage) => {
            let coverage = if code == ExitCode::SUCCESS {
                CoverageReport::new(coverage).json()
            } else {
                "null".to_owned()
            };
            println!("{{\"diagnostics\":{diagnostics},\"coverage\":{coverage}}}");
        }
        None => println!("{diagnostics}"),
    }
    code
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

fn build_paths(paths: &[PathBuf], options: &Options, flags: &BuildFlags) -> ExitCode {
    let profiles = &flags.profiles[..];
    let jobs = match build::compile_jobs(paths, options, profiles, flags.target) {
        Ok(Some(jobs)) => jobs,
        Ok(None) => {
            let target = match Target::or_host(flags.target) {
                Ok(target) => target,
                Err(err) => return build_error(err),
            };
            let profiles = if profiles.is_empty() {
                &[build::Profile::Debug][..]
            } else {
                profiles
            };
            profiles
                .iter()
                .map(|profile| build::Job {
                    target,
                    ..build::Job::new(
                        paths.to_vec(),
                        options.clone(),
                        *profile,
                        target.output_name(*profile),
                    )
                })
                .collect()
        }
        Err(err) => return build_error(err),
    };
    // `--dynamic` and `--adapter` apply to every job, including those a compile program submits
    let mut jobs: Vec<build::Job> = jobs
        .into_iter()
        .map(|job| build::Job {
            link: flags.link,
            adapters: flags.adapters.clone(),
            ..job
        })
        .collect();
    let outputs: Vec<(PathBuf, Target)> = jobs
        .iter()
        .map(|job| (job.output.clone(), job.target))
        .collect();
    let mut runner = build::Runner::new();
    if !flags.adapters.is_empty() {
        // Each job is checked here and then built, so keep the checks
        runner = runner.cached();
        let listed = jobs
            .iter()
            .map(|job| build::Job {
                stop: Stage::Resources,
                ..job.clone()
            })
            .collect();
        match run_jobs(&mut runner, listed) {
            Ok(outcomes) => {
                if let Err(code) = check_adapters(&flags.adapters, &outcomes) {
                    return code;
                }
            }
            Err(err) => return serve_exit(err),
        }
        // Those checks were the refresh
        for job in &mut jobs {
            if job.options.cache == Cache::Refresh {
                job.options.cache = Cache::Default;
            }
        }
    }
    match run_jobs(&mut runner, jobs) {
        Ok(outcomes) => report_outcomes(&outputs, outcomes),
        Err(err) => serve_exit(err),
    }
}

// Runs `jobs` on the standing runner, or on `runner` when there is none
fn run_jobs(
    runner: &mut build::Runner,
    jobs: Vec<build::Job>,
) -> Result<Vec<build::Outcome>, build::serve::ServeError> {
    if let Some(outcomes) = take_standing(&jobs)? {
        return Ok(outcomes);
    }
    for job in jobs {
        runner.submit(job);
    }
    Ok(runner.run())
}

// Rejects an adapter of a resource that no job calls, given the jobs' `Stage::Resources` views. When
// one of the jobs failed, the build says why
fn check_adapters(
    adapters: &[build::Adapter],
    outcomes: &[build::Outcome],
) -> Result<(), ExitCode> {
    let mut called = Vec::new();
    for outcome in outcomes {
        let build::Outcome::Stopped(resources) = outcome else {
            return Ok(());
        };
        called.extend(resources.lines());
    }
    called.sort_unstable();
    called.dedup();
    let Some(unused) = adapters
        .iter()
        .find(|adapter| !called.contains(&adapter.resource.as_str()))
    else {
        return Ok(());
    };
    let name = &unused.resource;
    Err(usage_error(&if called.is_empty() {
        format!("nothing calls `{name}`, or any other resource; remove `--adapter`")
    } else {
        let called: Vec<String> = called.iter().map(|name| format!("`{name}`")).collect();
        format!(
            "nothing calls `{name}`; the resources called are {}",
            called.join(", ")
        )
    }))
}

fn report_outcomes(outputs: &[(PathBuf, Target)], outcomes: Vec<build::Outcome>) -> ExitCode {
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
    for ((output, target), outcome) in outputs.iter().zip(outcomes) {
        match outcome {
            build::Outcome::Wrote(path) => {
                if Target::host() != Some(*target) {
                    let (shown, target) = (shown_output(&path), target.as_str());
                    if target == "wasm32" {
                        eprintln!(
                            "note: {shown} is a wasm32 module; run it with a host that supplies `env.log`, `env.fault`, and `env.clock_now` and calls its `main`, such as `node wasm/run.mjs {shown}` with wasm/run.mjs from the lingua repository"
                        );
                    } else if target.starts_with("linux/") {
                        eprintln!(
                            "note: {shown} is a {target} executable; run it here with `docker run --rm --platform {target} -v \"$PWD\":/w -w /w debian:bookworm-slim {shown}`"
                        );
                    } else {
                        eprintln!(
                            "note: {shown} is a {target} executable; copy it to an Apple silicon Mac to run it"
                        );
                    }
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

// Checks `path` as a build would, with the default options, and prints its view at `stage`,
// which is the same for every target
fn view(path: &str, stage: Stage) -> ExitCode {
    run_stopped(vec![PathBuf::from(path)], Options::default(), stage)
}

// `lingua lir` and `lingua asm`: one path and an optional `--profile`, before or after
// it, and for `asm` an optional `--target`
fn backend_view(command: &str, args: &[&str], stage: Stage) -> ExitCode {
    let mut path = None;
    let mut profile = None;
    let mut target = None;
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
            "--target" if stage == Stage::Asm => match target_flag(target, args.next()) {
                Ok(named) => target = Some(named),
                Err(code) => return code,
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
    let target = target.or_else(Target::host).unwrap_or(Target::LinuxAmd64);
    let job = build::Job {
        stop: stage,
        target,
        ..build::Job::new(
            vec![path],
            Options::default(),
            profile.unwrap_or(build::Profile::Debug),
            PathBuf::new(),
        )
    };
    report_outcomes(&[(PathBuf::new(), target)], vec![job.run()])
}

// Runs one job in this process that stops at `stage` and writes no artifact. Not for
// `Stage::Asm`, which depends on the target
fn run_stopped(paths: Vec<PathBuf>, options: Options, stage: Stage) -> ExitCode {
    let job = build::Job {
        stop: stage,
        ..build::Job::new(paths, options, build::Profile::Debug, PathBuf::new())
    };
    report_outcomes(&[(PathBuf::new(), job.target)], vec![job.run()])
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
    let help = "lingua run cannot load a host adapter; use lingua build --adapter";
    if let Err(err) = build::adapter::none(&program, help) {
        return build_error(err);
    }
    let config = lingua::eval::RunConfig {
        argv: forwarded.iter().map(|&arg| arg.to_owned()).collect(),
        program_name: path.unwrap_or(".").to_owned(),
        fuel,
        live_clock: true,
        live_host: true,
        trace,
    };
    let (tail, exit) = lingua::eval::run(&program, &config);
    eprint!("{tail}");
    ExitCode::from(exit)
}

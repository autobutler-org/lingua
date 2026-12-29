//! One compilation of a package: the modules to check, the profile, and the file the
//! executable is written to.
//!
//! The runner accepts these and executes them. `lingua build` submits one debug job, one job
//! per `--profile`, or the jobs the source root's `build.lf` submits ([`compile_jobs`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::adapter::{self, Adapter};
use super::arch::Arch;
use super::cache::Cache;
use super::{Error, view_with, write_image};
use crate::check::{self as checker, Diagnostic, Options, Package, Verdict};
use crate::eval::Value;
use crate::tir::{Symbol, SymbolId, TirProgram};

/// Where a job stops. `Write` links the executable and writes it; the others return a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// `lingua check`: the fixed point, without the link-set rules. Its view is empty.
    Check,
    /// `lingua tir`: the checked link set as typed IR.
    Tir,
    /// `lingua lir`: the LIR the link set lowers to.
    Lir,
    /// `lingua asm`: the job target's instructions for each user function.
    Asm,
    /// The checked link set itself, for a caller that shows more than one view of one
    /// check (the playground). It cannot cross the standing runner's socket.
    Program,
    /// The user resources the link set calls, one per line, for `lingua build --adapter`.
    Resources,
    /// `lingua build`: link and write `output`. The default.
    Write,
}

/// `debug` or `release`. Check does not read this.
///
/// Release puts compound literals of immediates in read-only data, runs the LIR optimizer
/// ([`super::opt`]), and links only what the entry reaches, so its image differs from debug's
/// but behaves the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    /// The default job. `lingua build` writes `lingua-out`.
    Debug,
    /// Writes `lingua-out-release`.
    Release,
}

impl Profile {
    /// `debug` or `release`. Anything else is `None`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "debug" => Some(Self::Debug),
            "release" => Some(Self::Release),
            _ => None,
        }
    }

    /// The file one-shot `lingua build` writes an executable of this profile to.
    #[must_use]
    pub const fn output_name(self) -> &'static str {
        match self {
            Self::Debug => "lingua-out",
            Self::Release => "lingua-out-release",
        }
    }
}

/// How the executable reaches the kernel. Check does not read this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// Raw system calls, no dynamic linker. The default.
    Static,
    /// `--dynamic`: calls `libc.so.6` through import slots the system dynamic linker fills.
    Dynamic,
}

/// An operating system and architecture the backend writes executables for. Check does not
/// read this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    LinuxAmd64,
    LinuxArm64,
    /// Always dynamic: a [`Link::Static`] build is the same image.
    DarwinArm64,
    /// A WebAssembly module for any host that supplies its three imports (`link::wasm`).
    /// [`Link`] changes nothing.
    Wasm32,
}

impl Target {
    /// The supported targets as a message lists them.
    pub const LIST: &str = "`linux/amd64`, `linux/arm64`, `darwin/arm64`, or `wasm32`";

    /// `linux/amd64`, `linux/arm64`, `darwin/arm64`, or `wasm32`. Anything else is `None`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::LinuxAmd64,
            Self::LinuxArm64,
            Self::DarwinArm64,
            Self::Wasm32,
        ]
        .into_iter()
        .find(|target| target.as_str() == name)
    }

    /// The name [`Target::parse`] reads.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LinuxAmd64 => "linux/amd64",
            Self::LinuxArm64 => "linux/arm64",
            Self::DarwinArm64 => "darwin/arm64",
            Self::Wasm32 => "wasm32",
        }
    }

    /// The file one-shot `lingua build` writes for this target and `profile`.
    #[must_use]
    pub const fn output_name(self, profile: Profile) -> &'static str {
        match (self, profile) {
            (Self::Wasm32, Profile::Debug) => "lingua-out.wasm",
            (Self::Wasm32, Profile::Release) => "lingua-out-release.wasm",
            _ => profile.output_name(),
        }
    }

    /// The target this process runs on, or `None` when it is not a supported one.
    #[must_use]
    pub fn host() -> Option<Self> {
        Self::of(std::env::consts::OS, std::env::consts::ARCH)
    }

    // `os` and `arch` as `std::env::consts` names them
    fn of(os: &str, arch: &str) -> Option<Self> {
        match (os, arch) {
            ("linux", "x86_64") => Some(Self::LinuxAmd64),
            ("linux", "aarch64") => Some(Self::LinuxArm64),
            ("macos", "aarch64") => Some(Self::DarwinArm64),
            _ => None,
        }
    }

    /// `--target` when it was given, else the host.
    ///
    /// # Errors
    /// A usage error when neither names a supported target.
    pub fn or_host(flag: Option<Self>) -> Result<Self, Error> {
        flag.or_else(Self::host).ok_or_else(|| {
            Error::Usage(format!(
                "this host is not a supported target; pass `--target` with {}",
                Self::LIST
            ))
        })
    }

    #[must_use]
    pub const fn arch(self) -> Arch {
        match self {
            Self::LinuxAmd64 => Arch::Amd64,
            Self::LinuxArm64 | Self::DarwinArm64 => Arch::Arm64,
            Self::Wasm32 => Arch::Wasm32,
        }
    }
}

/// What a job checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// Files and directories, as `lingua build` takes them, and their import closure.
    Paths(Vec<PathBuf>),
    /// One module already in memory, checked as `{module}.lf`. Imports are not loaded and
    /// provider effects do not run, whatever the job's options say. The playground's input.
    Memory { module: String, source: String },
}

/// A compile job. The output path belongs to the job, so two jobs do not share `lingua-out`.
#[derive(Debug, Clone)]
pub struct Job {
    pub input: Input,
    pub options: Options,
    /// `debug` or `release`: the LIR the view or image is built from.
    pub profile: Profile,
    /// Static or `--dynamic`. [`Job::new`] makes a [`Link::Static`] job.
    pub link: Link,
    /// What the executable runs on, and the instructions [`Stage::Asm`] prints. [`Job::new`]
    /// makes a [`Target::LinuxAmd64`] job on every host; the CLI defaults to the host.
    pub target: Target,
    /// The host adapters. One of a resource that the link set does not call changes nothing.
    pub adapters: Vec<Adapter>,
    /// Where the executable is written. One-shot `lingua build` uses [`Target::output_name`].
    /// Only [`Stage::Write`] writes it.
    pub output: PathBuf,
    /// The last stage this job runs. [`Job::new`] makes a [`Stage::Write`] job.
    pub stop: Stage,
}

impl Job {
    #[must_use]
    pub fn new(
        paths: Vec<PathBuf>,
        options: Options,
        profile: Profile,
        output: impl AsRef<Path>,
    ) -> Self {
        Self {
            input: Input::Paths(paths),
            options,
            profile,
            link: Link::Static,
            target: Target::LinuxAmd64,
            adapters: Vec::new(),
            output: output.as_ref().to_path_buf(),
            stop: Stage::Write,
        }
    }

    /// A [`Stage::Write`] job of one in-memory module. It has no output path; set `stop` to
    /// get a view or the checked program.
    #[must_use]
    pub fn memory(module: &str, source: &str) -> Self {
        Self {
            input: Input::Memory {
                module: module.to_owned(),
                source: source.to_owned(),
            },
            ..Self::new(Vec::new(), Options::default(), Profile::Debug, "")
        }
    }

    /// Checks `input` and runs up to `stop`. A [`Stage::Write`] job links an
    /// executable for the job's `target` and `link` mode and writes it to `output`; any other
    /// stage returns its view and writes nothing. A failed check or link writes nothing.
    /// `profile` picks the LIR.
    #[must_use]
    pub fn run(&self) -> Outcome {
        self.run_with(None)
    }

    /// [`Job::run`], reusing and filling `cache`.
    pub(super) fn run_with(&self, cache: Option<&Cache>) -> Outcome {
        let refresh = self.options.cache == checker::Cache::Refresh;
        let verdict = match (&self.input, cache) {
            (Input::Memory { module, source }, _) => Ok(Verdict::of_source(module, source)),
            (Input::Paths(paths), None) => {
                Package::load(paths, &self.options, &checker::parse_module).map(|p| p.verdict())
            }
            (Input::Paths(paths), Some(cache)) => {
                Package::load(paths, &self.options, &|bytes, key| {
                    cache.parse(refresh, bytes, key)
                })
                .map(|package| cache.check(refresh, &package))
            }
        };
        let program = match verdict {
            Err(err) => return Outcome::Failed(err.into()),
            Ok(Verdict::Unchecked(diagnostics)) => {
                return Outcome::Failed(Error::Diagnostics(diagnostics));
            }
            Ok(_) if self.stop == Stage::Check => return Outcome::Stopped(String::new()),
            Ok(Verdict::Unlinked(diagnostics)) => {
                return Outcome::Failed(Error::Diagnostics(diagnostics));
            }
            Ok(Verdict::Linked(program)) => program,
        };
        if self.stop == Stage::Program {
            return match adapter::none(
                &program,
                "only `lingua build --adapter` links a host adapter",
            ) {
                Ok(()) => Outcome::Program(program),
                Err(err) => Outcome::Failed(err),
            };
        }
        if self.stop != Stage::Write {
            return match view_with(self.stop, &program, self.profile, self.target.arch()) {
                Ok(text) => Outcome::Stopped(text),
                Err(err) => Outcome::Failed(err),
            };
        }
        let (target, link, profile) = (self.target, self.link, self.profile);
        let encode = |function: &super::lir::LirFn| match cache {
            None => super::encode(target.arch(), function, profile),
            Some(cache) => cache.encode(refresh, target.arch(), function, profile),
        };
        let built =
            adapter::libraries(&program, target, link, &self.adapters).and_then(|libraries| {
                super::build_with(&program, target, link, profile, &libraries, encode)
            });
        let image = match built {
            Ok(image) => image,
            Err(err) => return Outcome::Failed(err),
        };
        match write_image(&self.output, &image) {
            Ok(()) => Outcome::Wrote(self.output.clone()),
            Err(err) => Outcome::Unwritten {
                path: self.output.clone(),
                error: err.to_string(),
            },
        }
    }
}

/// The jobs the source root's `build.lf` submits, when `paths` name a root that has one (as
/// [`checker::compile_program`] decides); `None` otherwise, and the caller builds `paths`.
/// Each job's paths are joined to the source root, its output is as written (relative to the
/// current directory), and every job takes `options`. A job whose target is `Default` takes
/// `target`, the `--target` flag, or the host without one.
///
/// # Errors
/// A usage error for another path or any `profiles` beside the program, the program's
/// diagnostics, its exception or fault, `L078` for no job or two jobs with one output, or a
/// usage error for a `Default` target on an unsupported host.
pub fn compile_jobs(
    paths: &[PathBuf],
    options: &Options,
    profiles: &[Profile],
    target: Option<Target>,
) -> Result<Option<Vec<Job>>, Error> {
    let program = checker::compile_program(paths, options);
    let found = !matches!(program, Ok(None) | Err(checker::Error::Usage(_)));
    if found && (paths.len() > 1 || !profiles.is_empty()) {
        return Err(Error::Usage(
            "the compile program chooses the jobs; run `lingua build` with no path or `--profile`, or name a file to build it alone"
                .to_owned(),
        ));
    }
    let Some(program) = program? else {
        return Ok(None);
    };
    let (root, _, _) = checker::resolve(paths, options.source_root.as_deref())?;
    let submitted = crate::eval::run_compile_program(
        &program.symbols,
        &program.modules,
        program.main,
        program.submit,
    )
    .map(|values| {
        values
            .iter()
            .map(|value| decode(&program.symbols, program.job, value))
            .collect::<Option<Vec<_>>>()
    });
    let Some(submitted) = submitted.map_err(|d| Error::Diagnostics(vec![*d]))? else {
        return Err(Error::Internal(
            "the compile program submitted a value that is not a `Job`".to_owned(),
        ));
    };
    let main = |summary: String, help: &str| {
        let module = program.modules.last();
        let span = module.and_then(|m| m.functions.iter().find(|f| f.id == program.main));
        let d = match (module, span) {
            (Some(m), Some(f)) => Diagnostic::new("L078", summary, &m.path).at(&m.source, f.span),
            _ => Diagnostic::new("L078", summary, "build.lf"),
        };
        Err(Error::Diagnostics(vec![d.help(help)]))
    };
    if submitted.is_empty() {
        return main(
            "the compile program submitted no job".to_owned(),
            "call `build.submit(Job(paths, profile, target, output))` in `main` for each executable to build",
        );
    }
    let outputs: Vec<&String> = submitted.iter().map(|job| &job.output).collect();
    if let Some(output) = outputs
        .iter()
        .enumerate()
        .find_map(|(i, output)| outputs[..i].contains(output).then_some(output))
    {
        return main(
            format!("two jobs write `{output}`"),
            "give each submitted `Job` its own output",
        );
    }
    submitted
        .into_iter()
        .map(|job| {
            // No paths is the root, as `lingua build` with none is `.`
            let paths = if job.paths.is_empty() {
                vec![root.clone()]
            } else {
                job.paths.iter().map(|p| root.join(p)).collect()
            };
            Ok(Job {
                target: Target::or_host(job.target.or(target))?,
                ..Job::new(paths, options.clone(), job.profile, job.output)
            })
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

// A `Job` record as `build.lf` submitted it
struct Submitted {
    paths: Vec<String>,
    profile: Profile,
    // `None` is `Default`
    target: Option<Target>,
    output: String,
}

fn decode(symbols: &[Symbol], job: SymbolId, value: &Value) -> Option<Submitted> {
    let Value::Record(id, fields) = value else {
        return None;
    };
    let [
        Value::List(paths),
        Value::Variant(profile, None),
        Value::Variant(target, None),
        Value::Text(output),
    ] = &fields[..]
    else {
        return None;
    };
    let paths = paths
        .iter()
        .map(|p| match p {
            Value::Text(text) => Some(text.to_string()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let name = |variant: &SymbolId| Some(symbols.get(*variant as usize)?.name.as_str());
    let target = match name(target)? {
        "Default" => None,
        "LinuxAmd64" => Some(Target::LinuxAmd64),
        "LinuxArm64" => Some(Target::LinuxArm64),
        "DarwinArm64" => Some(Target::DarwinArm64),
        "Wasm32" => Some(Target::Wasm32),
        _ => return None,
    };
    (*id == job).then_some(Submitted {
        paths,
        profile: Profile::parse(&name(profile)?.to_lowercase())?,
        target,
        output: output.to_string(),
    })
}

/// What [`Job::run`] produced.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The executable is at this path.
    Wrote(PathBuf),
    /// The job stopped before [`Stage::Write`]. This is that stage's view; nothing was written.
    Stopped(String),
    /// The job stopped at [`Stage::Program`]. The program calls no user resource. Nothing was
    /// written.
    Program(Arc<TirProgram>),
    /// Check or link failed. The output path was not written.
    Failed(Error),
    /// The image was built and the write failed. No partial file was left at `path`.
    Unwritten { path: PathBuf, error: String },
}

#[cfg(test)]
mod tests {
    use super::{Profile, Target};

    #[test]
    fn parse_and_output_names() {
        assert_eq!(Profile::parse("debug"), Some(Profile::Debug));
        assert_eq!(Profile::parse("release"), Some(Profile::Release));
        assert_eq!(Profile::parse("Debug"), None);
        assert_eq!(Profile::parse("fast"), None);
        assert_eq!(Profile::Debug.output_name(), "lingua-out");
        assert_eq!(Profile::Release.output_name(), "lingua-out-release");
    }

    #[test]
    fn targets_parse_and_map_from_the_host() {
        for name in ["linux/amd64", "linux/arm64", "darwin/arm64", "wasm32"] {
            assert_eq!(Target::parse(name).map(Target::as_str), Some(name));
            assert!(Target::LIST.contains(name));
        }
        for name in ["", "linux", "Linux/amd64", "darwin/amd64", "linux/amd64 "] {
            assert_eq!(Target::parse(name), None, "{name}");
        }
        assert_eq!(Target::of("macos", "aarch64"), Some(Target::DarwinArm64));
        assert_eq!(Target::of("linux", "aarch64"), Some(Target::LinuxArm64));
        assert_eq!(Target::of("linux", "x86_64"), Some(Target::LinuxAmd64));
        assert_eq!(Target::of("macos", "x86_64"), None);
        assert_eq!(Target::of("windows", "x86_64"), None);
        assert_eq!(
            Target::or_host(Some(Target::LinuxArm64)),
            Ok(Target::LinuxArm64)
        );
    }
}

//! The native backend (docs/build.md). The driver below runs the stages in order: TIR from
//! the checker, lowering to LIR, the runtime, selection, encoding, and the ELF or Mach-O
//! linker. The targets are linux/amd64 (what `lingua build` writes) and linux/arm64, each
//! static or `--dynamic`, and darwin/arm64, which always links `libSystem`.

pub mod arch;
mod cache;
mod job;
pub mod link;
pub mod lir;
#[cfg(test)]
mod lir_eval;
pub mod lower;
pub mod opt;
pub mod prog;
mod runner;
pub mod runtime;
#[cfg(unix)]
pub mod serve;
pub mod target {
    pub mod c_arm64;
    pub mod darwin_arm64;
    pub mod linux_amd64;
    pub mod linux_arm64;
}

use std::path::{Path, PathBuf};

use crate::check::{self, Diagnostic};

use crate::tir::TirProgram;
use arch::{Arch, Encoded, amd64, arm64};
pub use cache::Stats;
pub use job::{Input, Job, Link, Outcome, Profile, Stage, compile_jobs};
use link::{elf, macho};
use lir::LirProgram;
pub use runner::Runner;
use target::{darwin_arm64, linux_amd64, linux_arm64};

/// Why a build wrote nothing.
#[derive(Debug, PartialEq)]
pub enum Error {
    /// Exit 2: a usage error, not a Lingua diagnostic.
    Usage(String),
    /// The source does not check, or breaks a link-set rule (`L072`, `L074`, `L075`).
    Diagnostics(Vec<Diagnostic>),
    /// A bug in the backend.
    Internal(String),
    /// Diagnostics a standing runner already rendered. Printed as the runner sent them.
    Rendered(String),
}

impl From<check::Error> for Error {
    fn from(err: check::Error) -> Self {
        match err {
            check::Error::Usage(message) => Error::Usage(message),
            check::Error::Diagnostics(diagnostics) => Error::Diagnostics(diagnostics),
        }
    }
}

/// Checks `paths` and their import closure into the link set's TIR.
///
/// # Errors
/// The check's usage error or diagnostics, or the link-set diagnostics.
pub fn check(paths: &[PathBuf], options: &check::Options) -> Result<TirProgram, Error> {
    Ok(check::link(paths, options)?)
}

/// Lowers a checked program to [`Profile::Debug`] LIR. This is what `lingua lir` prints.
///
/// # Errors
/// An internal lowering error.
pub fn lower(program: &TirProgram) -> Result<LirProgram, Error> {
    lower_with(program, Profile::Debug)
}

/// Lowers a checked program to LIR for `profile`: [`Profile::Release`] runs [`opt::optimize`].
///
/// # Errors
/// An internal lowering error.
pub fn lower_with(program: &TirProgram, profile: Profile) -> Result<LirProgram, Error> {
    let mut lowered = lower::lower(program).map_err(Error::Internal)?;
    if profile == Profile::Release {
        opt::optimize(&mut lowered);
    }
    Ok(lowered)
}

/// Selects amd64 `Prog`s for each user function, as [`Profile::Debug`]. This is what
/// `lingua asm` prints.
///
/// # Errors
/// As [`lower`].
pub fn select(program: &TirProgram) -> Result<Vec<Vec<prog::Prog>>, Error> {
    select_with(program, Profile::Debug)
}

/// As [`select`], from [`lower_with`] `profile`.
///
/// # Errors
/// As [`lower`].
pub fn select_with(program: &TirProgram, profile: Profile) -> Result<Vec<Vec<prog::Prog>>, Error> {
    Ok(lower_with(program, profile)?
        .functions
        .iter()
        .map(amd64::select)
        .collect())
}

/// The text view of `program` at `stage`: what `lingua tir`, `lingua lir`, and `lingua asm`
/// print, and the playground's TIR, LIR, and assembly panels.
///
/// # Errors
/// As [`lower`], or `Error::Internal` for [`Stage::Check`], [`Stage::Program`], and
/// [`Stage::Write`], which have no text view of a checked program.
pub fn view(stage: Stage, program: &TirProgram) -> Result<String, Error> {
    view_with(stage, program, Profile::Debug)
}

/// As [`view`], with the LIR and assembly of `profile`.
///
/// # Errors
/// As [`view`].
pub fn view_with(stage: Stage, program: &TirProgram, profile: Profile) -> Result<String, Error> {
    match stage {
        Stage::Tir => Ok(crate::tir::dump(program)),
        Stage::Lir => {
            let lowered = lower_with(program, profile)?;
            Ok(lir::dump(&lowered.functions, &lowered.sites))
        }
        Stage::Asm => Ok(select_with(program, profile)?
            .iter()
            .map(|progs| amd64::dump(progs))
            .collect::<Vec<_>>()
            .join("\n")),
        Stage::Check | Stage::Program | Stage::Write => Err(Error::Internal(format!(
            "{stage:?} has no view of a checked program"
        ))),
    }
}

/// An operating system and architecture the backend writes executables for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    LinuxAmd64,
    LinuxArm64,
    /// Always dynamic: a [`Link::Static`] build is the same image.
    DarwinArm64,
}

/// Builds a checked TIR program into a linux/amd64 executable image: static with the raw
/// shims, or dynamic with the C shims and `libc.so.6` imports, from the LIR of `profile`. This is the typechecker's
/// entry into the backend.
///
/// # Errors
/// `Error::Internal` when lowering, encoding, or linking fails.
pub fn build_tir(program: &TirProgram, link: Link, profile: Profile) -> Result<Vec<u8>, Error> {
    build_with(program, Target::LinuxAmd64, link, profile, encode)
}

/// One LIR function as linux/amd64 machine code.
fn encode(function: &lir::LirFn) -> Result<Encoded, String> {
    amd64::encode(&amd64::select(function))
}

/// Builds a checked TIR program into an executable image for `target`, from any host.
///
/// # Errors
/// `Error::Internal` when lowering, encoding, or linking fails.
pub fn build_target(
    program: &TirProgram,
    target: Target,
    link: Link,
    profile: Profile,
) -> Result<Vec<u8>, Error> {
    match target {
        Target::LinuxAmd64 => build_with(program, target, link, profile, encode),
        Target::LinuxArm64 | Target::DarwinArm64 => {
            build_with(program, target, link, profile, |function| {
                arm64::encode(&arm64::select(function))
            })
        }
    }
}

/// [`build_target`] with `encode` for the user and runtime functions, for the standing
/// runner's cache.
fn build_with(
    program: &TirProgram,
    target: Target,
    link: Link,
    profile: Profile,
    encode: impl Fn(&lir::LirFn) -> Result<Encoded, String>,
) -> Result<Vec<u8>, Error> {
    type EncodeArch = fn(&[prog::Prog]) -> Result<Encoded, String>;
    let (arch, encode_arch, rt0, fault, shims, target_rodata): (Arch, EncodeArch, _, _, _, _) =
        match target {
            Target::LinuxAmd64 => (
                Arch::Amd64,
                amd64::encode,
                linux_amd64::rt0(),
                linux_amd64::fault(),
                match link {
                    Link::Static => linux_amd64::shims(),
                    Link::Dynamic => linux_amd64::c_shims(),
                },
                linux_amd64::rodata(),
            ),
            Target::LinuxArm64 => (
                Arch::Arm64,
                arm64::encode,
                linux_arm64::rt0(),
                linux_arm64::fault(),
                match link {
                    Link::Static => linux_arm64::shims(),
                    Link::Dynamic => linux_arm64::c_shims(),
                },
                linux_arm64::rodata(),
            ),
            Target::DarwinArm64 => (
                Arch::Arm64,
                arm64::encode,
                darwin_arm64::rt0(),
                linux_arm64::fault(),
                darwin_arm64::shims(),
                darwin_arm64::rodata(),
            ),
        };
    let program = lower_with(program, profile)?;
    // Layout order: rt0, user functions, runtime, the fault stub, shims
    let encoded = std::iter::once(encode_arch(&rt0))
        .chain(
            program
                .functions
                .iter()
                .chain([&program.entry])
                .chain(&runtime::functions())
                .map(&encode),
        )
        .chain(
            std::iter::once(fault)
                .chain(shims)
                .map(|progs| encode_arch(&progs)),
        )
        .collect::<Result<Vec<_>, _>>()
        .map_err(Error::Internal)?;
    let rodata: Vec<_> = program
        .rodata
        .into_iter()
        .chain(runtime::rodata())
        .chain(target_rodata)
        .collect();
    let bss = runtime::bss();
    match (target, link) {
        (Target::DarwinArm64, _) => macho::link(&encoded, &rodata, &bss, &darwin_arm64::IMPORTS),
        (_, Link::Static) => elf::link(arch, &encoded, &rodata, &bss, &[]),
        (_, Link::Dynamic) => elf::link(arch, &encoded, &rodata, &bss, &linux_amd64::IMPORTS),
    }
    .map_err(Error::Internal)
}

/// Writes `image` to `dir/lingua-out.tmp`, makes it executable, and renames it to
/// `dir/lingua-out`, so a failed write leaves no partial binary. Returns the output path.
///
/// # Errors
/// The I/O error from writing, setting the mode, or renaming.
pub fn write_output(dir: &Path, image: &[u8]) -> std::io::Result<PathBuf> {
    let out = dir.join("lingua-out");
    write_image(&out, image)?;
    Ok(out)
}

/// Writes `image` to `path.tmp`, makes it executable, and renames it to `path`.
/// A failed write leaves no partial binary. Creates `path`'s parent when it is missing.
///
/// # Errors
/// The I/O error from creating the directory, writing, setting the mode, or renaming.
fn write_image(path: &Path, image: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp_name = path.as_os_str().to_owned();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    elf::write_executable(&tmp, image)
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

//! The native backend (docs/build.md). The driver below runs the stages in order: TIR from
//! the checker, lowering to LIR, the runtime, selection, encoding, and the ELF or Mach-O
//! linker. The targets are linux/amd64 and linux/arm64, each static or `--dynamic`, and
//! darwin/arm64, which always links `libSystem`. wasm32 goes from LIR to a module in
//! `link::wasm`.

pub mod adapter;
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

use crate::check::{self, Diagnostic, NOT_YET};

use crate::tir::TirProgram;
pub use adapter::Adapter;
use arch::{Arch, Encoded, amd64, arm64};
pub use cache::Stats;
pub use job::{Input, Job, Link, Outcome, Profile, Stage, Target, compile_jobs};
use link::{Library, Objects, elf, macho, wasm};
use lir::{Abi, LirProgram};
pub use runner::Runner;
use target::{c_arm64, darwin_arm64, linux_amd64, linux_arm64};

/// Why a build wrote nothing.
#[derive(Debug, PartialEq)]
pub enum Error {
    /// Exit 2: a usage error, not a Lingua diagnostic.
    Usage(String),
    /// The source does not check, breaks a link-set rule (`L074`, `L075`), or calls a resource
    /// whose host adapter is missing (`L072`) or does not implement it (`L081`).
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
/// An internal lowering error, or a diagnostic for an operation the backend does not have yet.
pub fn lower(program: &TirProgram) -> Result<LirProgram, Error> {
    lower_with(program, Profile::Debug, Abi::Stack)
}

/// Lowers a checked program to LIR for `profile`: [`Profile::Release`] puts compound literals
/// of immediates in rodata, picks lowerings that allocate less, and runs [`opt::optimize`].
/// `abi` is the target's, from [`Arch::abi`].
///
/// # Errors
/// An internal lowering error, or a diagnostic for an operation the backend does not have yet.
pub fn lower_with(program: &TirProgram, profile: Profile, abi: Abi) -> Result<LirProgram, Error> {
    let mut lowered = lower::lower(program, profile, abi)?;
    if profile == Profile::Release {
        opt::optimize(&mut lowered);
    }
    Ok(lowered)
}

/// Lowers for wasm32, which has no `stdio`, no runtime `fs`, and no host adapters.
// ponytail: the module's imports for stdin, stdout, and files are not specified (docs/build.md, Open
// Questions)
fn lower_wasm(program: &TirProgram, profile: Profile) -> Result<LirProgram, Error> {
    let lowered = lower_with(program, profile, Abi::Stack)?;
    let host = lowered.host.and_then(|(file, span)| {
        let module = program.modules.get(usize::try_from(file).ok()?)?;
        let summary = if lowered.imports.is_empty() {
            "`stdio` and runtime `fs` are not supported on wasm32 yet"
        } else {
            "a host adapter is not supported on wasm32 yet"
        };
        let diagnostic = Diagnostic::new(NOT_YET, summary, &module.path)
            .at(&module.source, span)
            .help(if lowered.imports.is_empty() {
                "run it with `lingua run`, or build it for a native target"
            } else {
                "build it for a native target"
            });
        Some(Error::Diagnostics(vec![diagnostic]))
    });
    host.map_or(Ok(lowered), Err)
}

/// Selects amd64 `Prog`s for each user function, as [`Profile::Debug`].
///
/// # Errors
/// As [`lower`].
pub fn select(program: &TirProgram) -> Result<Vec<Vec<prog::Prog>>, Error> {
    select_with(program, Profile::Debug, Arch::Amd64)
}

/// As [`select`], from [`lower_with`] `profile` for `arch`. This is what `lingua asm` prints.
///
/// # Errors
/// As [`lower`], or `Error::Internal` for [`Arch::Wasm32`], which has no `Prog`s.
pub fn select_with(
    program: &TirProgram,
    profile: Profile,
    arch: Arch,
) -> Result<Vec<Vec<prog::Prog>>, Error> {
    let select = selector(arch, profile).map_err(Error::Internal)?;
    let lowered = lower_with(program, profile, arch.abi(profile))?;
    Ok(lowered.functions.iter().map(select).collect())
}

// arm64 has no register allocation yet, so both profiles share its selection
fn selector(arch: Arch, profile: Profile) -> Result<fn(&lir::LirFn) -> Vec<prog::Prog>, String> {
    Ok(match (arch, profile) {
        (Arch::Amd64, Profile::Debug) => amd64::select,
        (Arch::Amd64, Profile::Release) => amd64::select_release,
        (Arch::Arm64, _) => arm64::select,
        (Arch::Wasm32, _) => return Err(NO_PROGS.to_owned()),
    })
}

/// The text view of `program` at `stage`: what `lingua tir`, `lingua lir`, and `lingua asm`
/// print, and the playground's TIR, LIR, and assembly panels.
///
/// # Errors
/// As [`lower`], or `Error::Internal` for [`Stage::Check`], [`Stage::Program`], and
/// [`Stage::Write`], which have no text view of a checked program.
pub fn view(stage: Stage, program: &TirProgram) -> Result<String, Error> {
    view_with(stage, program, Profile::Debug, Arch::Amd64)
}

/// As [`view`], with the LIR and assembly of `profile`, and the assembly for `arch`.
///
/// # Errors
/// As [`view`].
pub fn view_with(
    stage: Stage,
    program: &TirProgram,
    profile: Profile,
    arch: Arch,
) -> Result<String, Error> {
    match stage {
        Stage::Tir => Ok(crate::tir::dump(program)),
        Stage::Lir => {
            let lowered = lower_with(program, profile, arch.abi(profile))?;
            Ok(lir::dump(&lowered.functions, &lowered.sites) + &lir::dump_consts(&lowered.rodata))
        }
        Stage::Asm => {
            let dump = match arch {
                Arch::Amd64 => amd64::dump,
                Arch::Arm64 => arm64::dump,
                Arch::Wasm32 => {
                    return wasm::dump(&lower_wasm(program, profile)?, profile)
                        .map_err(Error::Internal);
                }
            };
            Ok(select_with(program, profile, arch)?
                .iter()
                .map(|progs| dump(progs))
                .collect::<Vec<_>>()
                .join("\n"))
        }
        Stage::Resources => Ok(adapter::called(program)),
        Stage::Check | Stage::Program | Stage::Write => Err(Error::Internal(format!(
            "{stage:?} has no view of a checked program"
        ))),
    }
}

/// Builds a checked TIR program into a linux/amd64 executable image: static with the raw
/// shims, or dynamic with the C shims and `libc.so.6` imports, from the LIR of `profile`. This is the typechecker's
/// entry into the backend.
///
/// # Errors
/// `Error::Internal` when lowering, encoding, or linking fails.
pub fn build_tir(program: &TirProgram, link: Link, profile: Profile) -> Result<Vec<u8>, Error> {
    build_target(program, Target::LinuxAmd64, link, profile)
}

const NO_PROGS: &str = "internal error: wasm32 is not selected or encoded";

/// One LIR function as machine code.
fn encode(arch: Arch, function: &lir::LirFn, profile: Profile) -> Result<Encoded, String> {
    let progs = selector(arch, profile)?(function);
    match arch {
        Arch::Amd64 => amd64::encode(&progs),
        Arch::Arm64 => arm64::encode(&progs),
        Arch::Wasm32 => Err(NO_PROGS.to_owned()),
    }
}

/// Builds a checked TIR program into an executable image, or a wasm module, for `target`, from
/// any host. The program has no host adapters.
///
/// # Errors
/// `L072` for a program that calls a user resource, or `Error::Internal` when lowering,
/// encoding, or linking fails.
pub fn build_target(
    program: &TirProgram,
    target: Target,
    link: Link,
    profile: Profile,
) -> Result<Vec<u8>, Error> {
    let libraries = adapter::libraries(program, target, link, &[])?;
    build_with(program, target, link, profile, &libraries, |function| {
        encode(target.arch(), function, profile)
    })
}

/// [`build_target`] with the host adapters' `libraries`, from [`adapter::libraries`], and with
/// `encode` for the user and runtime functions, for the standing runner's cache.
fn build_with(
    program: &TirProgram,
    target: Target,
    link: Link,
    profile: Profile,
    libraries: &[Library],
    encode: impl Fn(&lir::LirFn) -> Result<Encoded, String>,
) -> Result<Vec<u8>, Error> {
    if target == Target::Wasm32 {
        return wasm::link(&lower_wasm(program, profile)?, profile).map_err(Error::Internal);
    }
    let Objects {
        functions,
        rodata,
        bss,
        imports,
    } = objects(program, target, link, profile, encode)?;
    let imports: Vec<&str> = imports.iter().map(String::as_str).collect();
    match target {
        Target::LinuxAmd64 | Target::LinuxArm64 => {
            let files: Vec<&str> = program.modules.iter().map(|m| m.path.as_str()).collect();
            let debug = (profile == Profile::Debug).then_some(&files[..]);
            let arch = target.arch();
            let names: Vec<String> = libraries.iter().map(|l| l.name.clone()).collect();
            elf::link(arch, &functions, &rodata, &bss, &imports, &names, debug)
        }
        Target::DarwinArm64 => macho::link(&functions, &rodata, &bss, &imports, libraries),
        Target::Wasm32 => Err(NO_PROGS.to_owned()),
    }
    .map_err(Error::Internal)
}

// The `open` flags of `target`; every linux architecture has the same ones
fn open_flags(target: Target) -> &'static runtime::host::OpenFlags {
    match target {
        Target::DarwinArm64 => &darwin_arm64::OPEN_FLAGS,
        _ => &linux_amd64::OPEN_FLAGS,
    }
}

// The shims of a program with a host adapter, and what they import
fn adapter_calls(target: Target, abi: Abi) -> (Vec<Vec<prog::Prog>>, &'static [&'static str]) {
    match target {
        Target::LinuxAmd64 => (
            linux_amd64::adapter_shims(abi),
            &linux_amd64::ADAPTER_IMPORTS,
        ),
        Target::LinuxArm64 => (c_arm64::adapter_shims(""), &linux_amd64::ADAPTER_IMPORTS),
        Target::DarwinArm64 => (c_arm64::adapter_shims("_"), &darwin_arm64::ADAPTER_IMPORTS),
        Target::Wasm32 => (Vec::new(), &[]),
    }
}

// What `build_with` links. [`Profile::Release`] drops what rt0 does not reach.
fn objects(
    program: &TirProgram,
    target: Target,
    link: Link,
    profile: Profile,
    encode: impl Fn(&lir::LirFn) -> Result<Encoded, String>,
) -> Result<Objects, Error> {
    type EncodeArch = fn(&[prog::Prog]) -> Result<Encoded, String>;
    let abi = target.arch().abi(profile);
    let program = lower_with(program, profile, abi)?;
    let host = program.host.is_some();
    let adapters = !program.imports.is_empty();
    let (encode_arch, rt0, fault, shims, target_rodata): (EncodeArch, _, _, _, _) = match target {
        Target::LinuxAmd64 => (
            amd64::encode,
            linux_amd64::rt0(abi),
            linux_amd64::fault(abi),
            match link {
                Link::Static => linux_amd64::shims(abi, host),
                Link::Dynamic => linux_amd64::c_shims(abi, host),
            },
            linux_amd64::rodata(host && link == Link::Static),
        ),
        Target::LinuxArm64 => (
            arm64::encode,
            linux_arm64::rt0(),
            linux_arm64::fault(),
            match link {
                Link::Static => linux_arm64::shims(host),
                Link::Dynamic => linux_arm64::c_shims(host),
            },
            linux_arm64::rodata(host && link == Link::Static),
        ),
        Target::DarwinArm64 => (
            arm64::encode,
            darwin_arm64::rt0(),
            linux_arm64::fault(),
            darwin_arm64::shims(host),
            darwin_arm64::rodata(),
        ),
        Target::Wasm32 => return Err(Error::Internal(NO_PROGS.to_owned())),
    };
    let mut runtime = runtime::functions(profile);
    if host {
        runtime.extend(runtime::host::functions(profile, open_flags(target)));
    }
    let (adapter_shims, adapter_imports) = if adapters {
        adapter_calls(target, abi)
    } else {
        (Vec::new(), [].as_slice())
    };
    // Layout order: rt0, user functions, runtime, the fault stub, shims
    let functions = std::iter::once(encode_arch(&rt0))
        .chain(
            program
                .functions
                .iter()
                .chain([&program.entry])
                .chain(&runtime)
                .map(&encode),
        )
        .chain(
            std::iter::once(fault)
                .chain(shims)
                .chain(adapter_shims)
                .map(|progs| encode_arch(&progs)),
        )
        .collect::<Result<Vec<_>, _>>()
        .map_err(Error::Internal)?;
    let rodata = program
        .rodata
        .into_iter()
        .chain(runtime::rodata())
        .chain(target_rodata)
        .chain(host.then(runtime::host::rodata).into_iter().flatten())
        .collect();
    let (common, more): (&[&str], &[&str]) = match (target, link) {
        (Target::DarwinArm64, _) => (&darwin_arm64::IMPORTS, &darwin_arm64::HOST_IMPORTS),
        (_, Link::Static) => (&[], &[]),
        (_, Link::Dynamic) => (&linux_amd64::IMPORTS, &linux_amd64::HOST_IMPORTS),
    };
    let mut imports: Vec<String> = common.iter().map(|&name| name.to_owned()).collect();
    if host {
        imports.extend(more.iter().map(|&name| name.to_owned()));
    }
    imports.extend(adapter_imports.iter().map(|&name| name.to_owned()));
    imports.extend(program.imports);
    let mut bss = runtime::bss(profile);
    if host {
        bss.extend(runtime::host::BSS.map(str::to_owned));
    }
    let mut objects = Objects {
        functions,
        rodata,
        bss,
        imports,
    };
    if profile == Profile::Release {
        objects.trim();
        runtime::count_data(&mut objects.rodata, &mut objects.bss);
        runtime::compact_reports(&mut objects.rodata);
    }
    Ok(objects)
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

#[cfg(test)]
mod tests {
    use super::lir::Inst;
    use super::*;

    fn program(path: &str) -> TirProgram {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
        check(&[path], &check::Options::default()).unwrap()
    }

    #[test]
    fn a_release_hello_links_only_what_it_reaches() {
        let program = program("tests/e2e/hello.lf");
        for (target, link, rt0, imports) in [
            (
                Target::LinuxAmd64,
                Link::Static,
                "_rt0_linux_amd64",
                &[][..],
            ),
            (
                Target::LinuxAmd64,
                Link::Dynamic,
                "_rt0_linux_amd64",
                &["write", "_exit", "mmap"],
            ),
            (Target::LinuxArm64, Link::Static, "_rt0_linux_arm64", &[]),
            (
                Target::DarwinArm64,
                Link::Dynamic,
                "_main",
                &["_write", "__exit", "_mmap"],
            ),
        ] {
            let objects = |profile| {
                objects(&program, target, link, profile, |function| {
                    encode(target.arch(), function, profile)
                })
            };
            let release = objects(Profile::Release).unwrap();
            let names: Vec<&str> = release.functions.iter().map(|f| f.name.as_str()).collect();
            assert_eq!(
                names,
                [
                    rt0,
                    "hello.main",
                    "rt.entry",
                    "rt.die",
                    "rt.write_all",
                    "rt.log",
                    "rt.fault",
                    "rt.sys_write",
                    "rt.sys_exit",
                    "rt.sys_mmap",
                ]
            );
            let rodata: Vec<&str> = release.rodata.iter().map(|b| b.name.as_str()).collect();
            assert_eq!(
                rodata,
                [
                    "str.0.count",
                    "str.0",
                    "site.0",
                    "rt.newline.count",
                    "rt.newline",
                    runtime::OOM,
                    "site.pool"
                ]
            );
            assert_eq!(release.bss, ["rt.stack_limit", "rt.argp"]);
            assert_eq!(release.imports, imports);

            let debug = objects(Profile::Debug).unwrap();
            let runtime = runtime::functions(Profile::Debug);
            assert!(
                runtime
                    .iter()
                    .all(|f| debug.functions.iter().any(|d| d.name == f.name))
            );
            assert_eq!(debug.bss, runtime::bss(Profile::Debug));
        }
    }

    #[test]
    fn only_a_program_that_uses_stdio_links_the_host_routines() {
        for (source, uses) in [("hello", false), ("stdio_sum", true)] {
            let program = program(&format!("tests/e2e/{source}.lf"));
            for (target, link, import) in [
                (Target::LinuxAmd64, Link::Static, None),
                (Target::LinuxAmd64, Link::Dynamic, Some("signal")),
                (Target::LinuxArm64, Link::Static, None),
                (Target::LinuxArm64, Link::Dynamic, Some("signal")),
                (Target::DarwinArm64, Link::Dynamic, Some("_signal")),
            ] {
                for profile in [Profile::Debug, Profile::Release] {
                    let objects = objects(&program, target, link, profile, |function| {
                        encode(target.arch(), function, profile)
                    })
                    .unwrap();
                    for name in ["rt.host_init", "rt.sys_read", "rt.sys_ignore_sigpipe"] {
                        let linked = objects.functions.iter().any(|f| f.name == name);
                        assert_eq!(linked, uses, "{source} {target:?} {link:?} {name}");
                    }
                    let imported =
                        import.is_some_and(|name| objects.imports.iter().any(|i| i == name));
                    assert_eq!(imported, uses && import.is_some(), "{source} {target:?}");
                    let word = objects.bss.iter().any(|name| name == "rt.stdin_buffer");
                    assert_eq!(word, uses);
                }
            }
        }
    }

    // 25_784 bytes with every argument on the stack and a whole report for every site
    #[test]
    fn a_release_euler_is_small() {
        let image = build_tir(&program("euler/euler.lf"), Link::Static, Profile::Release);
        let size = image.unwrap().len();
        assert!(size < 23_500, "{size} bytes");
    }

    #[test]
    fn thousand_digits_is_one_address_in_release() {
        let program = program("euler/euler.lf");
        let lowered = lower_with(&program, Profile::Release, Abi::Register).unwrap();
        let block = lowered.rodata.iter().find(|b| b.name == "const.0").unwrap();
        assert_eq!(block.bytes.len(), 8 + 8 * 1000);
        assert_eq!(
            block.bytes[..16],
            [1000u64, 7].map(u64::to_le_bytes).concat()
        );
        let main = lowered
            .functions
            .iter()
            .find(|f| f.name == "euler.main")
            .unwrap();
        let insts = || main.blocks.iter().flat_map(|block| &block.insts);
        let uses = insts().filter(|i| matches!(i, Inst::Addr(_, sym) if sym == "const.0"));
        assert_eq!(uses.count(), 1);
        assert!(!insts().any(|i| matches!(i, Inst::Const(_, 8008))));
    }
}

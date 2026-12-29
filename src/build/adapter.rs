//! Host adapters (docs/runtime-resources.md, Linking an adapter): which shared library implements
//! each user resource a program calls, and whether it can.

use std::path::{Path, PathBuf};

use super::link::{Library, elf, macho};
use super::{Error, Link, Target};
use crate::check::{Diagnostic, without_adapter};
use crate::tir::{HostOperation, TirProgram};

/// One `--adapter MODULE.RESOURCE=PATH`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    /// `fulfillment.db`.
    pub resource: String,
    /// The shared library.
    pub path: PathBuf,
}

impl Adapter {
    /// `MODULE.RESOURCE=PATH`, or `None` for anything else.
    #[must_use]
    pub fn parse(flag: &str) -> Option<Self> {
        let (resource, path) = flag.split_once('=')?;
        let (module, name) = resource.split_once('.')?;
        let named = !module.is_empty() && !name.is_empty() && !name.contains('.');
        (named && !path.is_empty()).then(|| Self {
            resource: resource.to_owned(),
            path: PathBuf::from(path),
        })
    }
}

/// The resources `program` calls, one per line, in the order of their declarations.
#[must_use]
pub fn called(program: &TirProgram) -> String {
    let mut out: Vec<&str> = Vec::new();
    for operation in &program.resources {
        if !out.contains(&operation.resource.as_str()) {
            out.push(&operation.resource);
        }
    }
    out.join("\n")
}

/// `L072` for a program that calls a user resource, for a caller that has no adapters: `help`
/// says what to do instead.
///
/// # Errors
/// The diagnostics.
pub fn none(program: &TirProgram, help: &str) -> Result<(), Error> {
    missing(without_adapter(program, |_| Some(help.to_owned())))
}

fn missing(diagnostics: Vec<Diagnostic>) -> Result<(), Error> {
    if diagnostics.is_empty() {
        Ok(())
    } else {
        Err(Error::Diagnostics(diagnostics))
    }
}

/// The libraries that implement the resources `program` calls, from `adapters`.
/// An adapter of another resource is not read.
///
/// # Errors
/// `L072` for a resource with no adapter, `L081` for a library that does not implement its
/// resource, or a usage error for one that cannot be linked or read.
pub fn libraries(
    program: &TirProgram,
    target: Target,
    link: Link,
    adapters: &[Adapter],
) -> Result<Vec<Library>, Error> {
    let adapter = |operation: &HostOperation| {
        adapters
            .iter()
            .find(|adapter| adapter.resource == operation.resource)
    };
    missing(without_adapter(program, |operation| {
        let resource = &operation.resource;
        let module = &program.modules[operation.declared.0].path;
        adapter(operation).is_none().then(|| {
            format!("add --adapter {resource}=PATH; lingua header {module} prints the interface")
        })
    }))?;

    let mut paths: Vec<(&Path, Vec<&HostOperation>)> = Vec::new();
    for operation in &program.resources {
        let Some(path) = adapter(operation).map(|adapter| adapter.path.as_path()) else {
            continue;
        };
        match paths.iter_mut().find(|(known, _)| *known == path) {
            Some((_, operations)) => operations.push(operation),
            None => paths.push((path, vec![operation])),
        }
    }
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    match (target, link) {
        (Target::DarwinArm64, _) | (Target::LinuxAmd64 | Target::LinuxArm64, Link::Dynamic) => {}
        (Target::LinuxAmd64 | Target::LinuxArm64, Link::Static) => {
            return usage("an adapter is a shared library; add --dynamic");
        }
        (Target::Wasm32, _) => {
            return usage(
                "a host adapter does not link for wasm32 yet; add --target darwin/arm64, or --target linux/amd64 --dynamic, or --target linux/arm64 --dynamic",
            );
        }
    }

    let mut libraries: Vec<Library> = Vec::new();
    let mut diagnostics = Vec::new();
    for (path, operations) in paths {
        let shown = path.display();
        let bytes = std::fs::read(path).or_else(|err| {
            usage(&format!(
                "cannot read the adapter `{shown}`: {err}\nname the shared library that implements `{}`",
                operations[0].resource
            ))
        })?;
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return usage(&format!(
                "the file name of the adapter `{shown}` is not UTF-8; rename it"
            ));
        };
        if libraries.iter().any(|known| known.name == name) {
            return usage(&format!(
                "two adapters are named `{name}`, and an executable finds its adapters by file name; rename one"
            ));
        }
        let library = Library {
            name: name.to_owned(),
            symbols: operations
                .iter()
                .flat_map(|operation| [operation.symbol.clone(), operation.release()])
                .collect(),
        };
        diagnostics.extend(unimplemented(
            program,
            target,
            path,
            &bytes,
            &operations,
            &library.symbols,
        ));
        libraries.push(library);
    }
    missing(diagnostics)?;
    Ok(libraries)
}

// `L081` for each of `operations` that the library `bytes` does not export. `symbols` are theirs.
fn unimplemented(
    program: &TirProgram,
    target: Target,
    path: &Path,
    bytes: &[u8],
    operations: &[&HostOperation],
    symbols: &[String],
) -> Vec<Diagnostic> {
    let shown = path.display();
    let rebuild = "rebuild the adapter with the header from lingua header";
    let at = |operation: &HostOperation, summary: String, help: String| {
        let module = &program.modules[operation.declared.0];
        Diagnostic::new("L081", summary, &module.path)
            .at(&module.source, operation.declared.1)
            .help(help)
    };
    let (exports, flags) = match target {
        Target::DarwinArm64 => (macho::exports(bytes, symbols), "-dynamiclib"),
        _ => (elf::exports(target.arch(), bytes), "-shared -fPIC"),
    };
    let Some(exports) = exports else {
        let target = target.as_str();
        return vec![at(
            operations[0],
            format!("`{shown}` is not a {target} shared library"),
            format!("{rebuild}, and `cc {flags}` for {target}"),
        )];
    };
    operations
        .iter()
        .filter_map(|operation| {
            let missing: Vec<String> = [operation.symbol.clone(), operation.release()]
                .into_iter()
                .filter(|symbol| !exports.contains(symbol.as_str()))
                .map(|symbol| format!("`{symbol}`"))
                .collect();
            let name = operation.source_name(&program.symbols);
            (!missing.is_empty()).then(|| {
                at(
                    operation,
                    format!("`{shown}` does not implement `{name}`"),
                    format!("it does not export {}; {rebuild}", missing.join(" or ")),
                )
            })
        })
        .collect()
}

fn usage<T>(message: &str) -> Result<T, Error> {
    Err(Error::Usage(message.to_owned()))
}

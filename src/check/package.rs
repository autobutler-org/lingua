//! The source root, `lingua.toml`, and module loading (docs/lingua1.md, Module and file
//! model): which files are modules, their import graph (`L015`, `L016`), and `L050`.

use std::collections::HashMap;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{Diagnostic, Error};
use crate::ast::{Effect, Module, Span};
use crate::http::{self, HttpFail};
use crate::lex::Location;
use crate::parse::{self, parse_source};
use crate::pg;
use crate::provider::{self, FsFail};

/// Flags shared by `check`, `expand`, `pack`, and `build`.
#[derive(Debug, Default, Clone)]
pub struct Options {
    /// `--source-root`: overrides the upward `lingua.toml` walk.
    pub source_root: Option<PathBuf>,
    pub cache: Cache,
    /// Texts read in place of the files at these canonical paths: an editor's unsaved
    /// buffers. A path here need not be on disk.
    pub overlay: HashMap<PathBuf, String>,
    /// `--profile-examples`: records the fuel each example and comptime root used.
    pub costs: Option<crate::eval::Costs>,
    /// `--coverage`: records which branches the examples took.
    pub coverage: Option<crate::eval::Coverage>,
}

impl Options {
    fn read(&self, path: &Path) -> Vec<u8> {
        match self.overlay.get(path) {
            Some(text) => text.clone().into_bytes(),
            None => std::fs::read(path).unwrap_or_default(),
        }
    }

    fn is_file(&self, path: &Path) -> bool {
        self.overlay.contains_key(path) || path.is_file()
    }
}

/// The provider cache policy (docs/lingua1.md, Compilation pipeline, Provider cache flags).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Cache {
    /// Reuse a declaration already in `provided/<module>.lf`; otherwise run the effect.
    #[default]
    Default,
    /// `--refresh`: run every effect again and replace the cache.
    Refresh,
    /// `--offline`: run no provider effect; a missing declaration is `L071`.
    Offline,
    /// `lingua lsp`: a missing declaration is evaluated when its effect is `pure` and is
    /// `L071` otherwise, and the cache is never written.
    Editor,
}

impl Cache {
    /// What refuses to expand a declaration with `effect` that the cache lacks, as `L071`
    /// names it; `None` when it runs.
    pub(super) fn refuses(self, effect: &Effect) -> Option<&'static str> {
        match self {
            Cache::Offline => Some("--offline"),
            Cache::Editor if *effect != Effect::Pure => Some("lingua lsp"),
            _ => None,
        }
    }

    pub(super) fn writes(self) -> bool {
        matches!(self, Cache::Default | Cache::Refresh)
    }
}

/// One module file.
#[derive(Debug)]
pub struct Source {
    pub key: String,
    /// Relative to the source root (`money.lf`).
    pub path: String,
    pub text: String,
    /// `None` when the file did not lex or parse; its diagnostics are already reported.
    pub module: Option<Arc<Module>>,
}

/// Every module in the request and its import closure, imports before importers.
#[derive(Debug)]
pub struct Loaded {
    /// The source root, canonical.
    pub root: PathBuf,
    pub cache: Cache,
    /// The text of `lingua.toml`, empty when there is none.
    pub toml: String,
    /// Whether this compiler can perform `reads net`; `http_get` is `L072` when it cannot.
    pub sockets: bool,
    pub sources: Vec<Source>,
    pub requested: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
    // Whether the check ran a provider or read a file; see `Loaded::live`
    live: AtomicBool,
    /// See [`Options::costs`].
    pub costs: Option<crate::eval::Costs>,
    /// See [`Options::coverage`].
    pub coverage: Option<crate::eval::Coverage>,
}

impl Loaded {
    /// Whether checking this ran a provider or `fs.read`, so its result and what it wrote to
    /// `provided/` depend on more than [`Loaded::inputs`].
    pub fn live(&self) -> bool {
        self.live.load(Ordering::Relaxed)
    }

    pub fn set_live(&self) {
        self.live.store(true, Ordering::Relaxed);
    }

    /// [`Cache::refuses`], but for `reads net` without sockets: checking the call reports why it
    /// cannot run, under any policy.
    pub(super) fn refuses(&self, effect: &Effect) -> Option<&'static str> {
        let performable = self.sockets || *effect != Effect::ReadsNet;
        self.cache.refuses(effect).filter(|_| performable)
    }

    /// `fs.read(path)` under the source root.
    ///
    /// # Errors
    /// See [`FsFail`].
    pub fn fs_read(&self, path: &str) -> Result<String, FsFail> {
        self.set_live();
        provider::fs_read(&self.root, path)
    }

    /// `catalog.columns(table)` of the database at `[db] url`: the columns or the
    /// `DbUnavailable` reason, or `None` when no URL is set.
    pub fn catalog_columns(&self, table: &str) -> Option<Result<pg::Columns, String>> {
        self.set_live();
        let url = read_toml(&self.toml).1.db_url?;
        Some(pg::columns(&url, table))
    }

    /// `http_get(url)` as the next call of the comptime root that `calls` belongs to.
    ///
    /// # Errors
    /// See [`HttpFail`].
    pub fn http_get(&self, url: &str, calls: &http::Calls) -> Result<String, HttpFail> {
        self.set_live();
        calls.get(url, || read_toml(&self.toml).1.allow_non_public)
    }

    /// Everything a check that is not [`Loaded::live`] depends on, including each module's
    /// `provided/` file as it is now. `--refresh` is not in it: when no provider runs, it
    /// changes nothing.
    pub fn inputs(&self) -> impl Hash {
        let sources: Vec<_> = self
            .sources
            .iter()
            .map(|s| {
                let provided = std::fs::read(provider::cache_path(&self.root, &s.key)).ok();
                (&s.key, &s.text, provided)
            })
            .collect();
        (
            &self.root,
            matches!(self.cache, Cache::Offline | Cache::Editor).then_some(self.cache as u8),
            &self.toml,
            sources,
            &self.requested,
            // Paths outside the root and files that do not parse
            format!("{:?}", self.diagnostics),
        )
    }

    pub fn index(&self, key: &str) -> Option<usize> {
        self.sources.iter().position(|s| s.key == key)
    }
}

fn whole_line(line: usize, text: &str) -> Span {
    Span {
        start: Location { line, column: 1 },
        end: Location {
            line,
            column: text.chars().count() + 1,
        },
    }
}

/// Whether `key` is one `ident` spelling: a letter, or `_` and at least one more character,
/// then letters, digits, and `_`.
#[must_use]
pub fn is_module_key(key: &str) -> bool {
    let mut chars = key.chars();
    let first_ok = match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => true,
        Some('_') => key.len() > 1,
        _ => false,
    };
    first_ok && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

// The directory a path's source root walk starts from
fn start_dir(path: &Path) -> PathBuf {
    if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
    }
}

pub(super) fn root_for(path: &Path) -> PathBuf {
    let start = start_dir(path);
    start
        .ancestors()
        .find(|dir| dir.join("lingua.toml").is_file())
        .map_or(start.clone(), Path::to_path_buf)
}

fn canonical(path: &Path) -> Result<PathBuf, Error> {
    std::fs::canonicalize(path).map_err(|_| {
        Error::Usage(format!(
            "path `{}` does not exist; check the path and try again",
            path.display()
        ))
    })
}

/// Checks `lingua.toml`: `version = "lingua1"`, `[db] url`, and `[net] allow_non_public`.
/// Anything else is `L050`.
pub fn check_toml(text: &str) -> Vec<Diagnostic> {
    read_toml(text).0
}

// What of the `lingua.toml` line `raw` a diagnostic may show. A value in `[db]`, or a URL
// anywhere, may hold a password, so it is cut.
fn redacted(section: &str, raw: &str) -> String {
    let secret = section == "db" && !raw.trim_start().starts_with('[');
    if !secret && !raw.contains("://") {
        return raw.to_owned();
    }
    match raw.split_once('=') {
        Some((key, _)) if !key.contains("://") => format!("{key}= ..."),
        _ => "...".to_owned(),
    }
}

/// What `lingua.toml` sets.
#[derive(Debug, Default)]
struct Config {
    db_url: Option<String>,
    allow_non_public: bool,
}

// The diagnostics of [`check_toml`], and the legal settings
fn read_toml(text: &str) -> (Vec<Diagnostic>, Config) {
    let mut diagnostics = Vec::new();
    let mut config = Config::default();
    let mut section = String::new();
    let mut seen: Vec<String> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let shown = redacted(&section, raw);
        let bad = |summary: String| {
            Diagnostic {
                span: Some(whole_line(i + 1, &shown)),
                line: shown.clone(),
                ..Diagnostic::new("L050", summary, "lingua.toml")
            }
            .help("legal alternatives: version, [db] url, [net] allow_non_public")
        };
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            name.trim().clone_into(&mut section);
            if section != "db" && section != "net" {
                diagnostics.push(bad(format!("`[{section}]` is not a lingua.toml section")));
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|(k, _)| !k.contains("://")) else {
            diagnostics.push(bad("expected `key = value`".to_owned()));
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let value = match value.find(" #") {
            Some(at) if !value.starts_with('"') || value[..at].ends_with('"') => value[..at].trim(),
            _ => value,
        };
        let string = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .filter(|v| !v.contains('"'));
        let full = if section.is_empty() {
            key.to_owned()
        } else {
            format!("{section}.{key}")
        };
        if seen.contains(&full) {
            diagnostics.push(bad(format!("`{full}` is set twice")));
            continue;
        }
        seen.push(full.clone());
        match full.as_str() {
            "version" => match string {
                Some("lingua1") => {}
                Some(other) => {
                    diagnostics.push(bad(format!("version `{other}` is not `lingua1`")));
                }
                None => diagnostics.push(bad("`version` must be the string \"lingua1\"".into())),
            },
            "db.url" => match string {
                Some(url) => config.db_url = Some(url.to_owned()),
                None => diagnostics.push(bad("`[db] url` must be a string".into())),
            },
            "net.allow_non_public" if value != "true" && value != "false" => {
                diagnostics.push(bad("`[net] allow_non_public` must be true or false".into()));
            }
            "net.allow_non_public" => config.allow_non_public = value == "true",
            _ => diagnostics.push(bad(format!("`{full}` is not a lingua.toml key"))),
        }
    }
    (diagnostics, config)
}

/// The module key of `build.lf`, the compile program at the source root. It is not a module.
pub(super) const COMPILE_PROGRAM: &str = "build";
const COMPILE_PROGRAM_HELP: &str = "build.lf is the compile program; `lingua build` runs it";

// The `*.lf` files directly in `root` except `build.lf`, in lexicographic order
pub(super) fn root_files(root: &Path) -> Vec<String> {
    let mut keys: Vec<String> = std::fs::read_dir(root).map_or_default(|entries| {
        entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "lf"))
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .filter(|k| k != COMPILE_PROGRAM)
            .collect()
    });
    keys.sort();
    keys
}

/// What the binder declares only in `build.lf`, ahead of its own declarations.
const COMPILE_PRELUDE: &str = "type Profile
  Debug
  Release
end type Profile

type Target
  Default
  LinuxAmd64
  LinuxArm64
  DarwinArm64
  Wasm32
end type Target

type Job
  paths: List<Text>
  profile: Profile
  target: Target
  output: Text
end type Job

resource build
  fn submit(job: Job) -> Nothing
    writes
end resource build
";

fn compile_prelude() -> Vec<crate::ast::Decl> {
    parse_source(COMPILE_PRELUDE.as_bytes(), COMPILE_PROGRAM)
        .expect("the compile prelude parses")
        .decls
}

/// The text that declares `name` in module `key` when that is the compile prelude, which is in
/// no file.
pub(super) fn compile_prelude_of(key: &str, name: &str) -> Option<&'static str> {
    let declares = key == COMPILE_PROGRAM
        && ["Profile", "Debug", "Release", "Job", COMPILE_PROGRAM].contains(&name);
    declares.then_some(COMPILE_PRELUDE)
}

/// How [`load`] parses a file, from its bytes and module key: [`parse_module`], or a cache of it.
pub type Parse<'a> = &'a dyn Fn(&[u8], &str) -> Result<Arc<Module>, Vec<parse::Diagnostic>>;

/// The module in `bytes`. `build.lf` gets the compile prelude ahead of its declarations.
///
/// # Errors
/// The lexer or parser diagnostics.
pub fn parse_module(bytes: &[u8], key: &str) -> Result<Arc<Module>, Vec<parse::Diagnostic>> {
    let mut module = parse_source(bytes, key)?;
    if key == COMPILE_PROGRAM {
        module.decls.splice(0..0, compile_prelude());
    }
    Ok(Arc::new(module))
}

struct Loader<'a> {
    parse: Parse<'a>,
    options: &'a Options,
    root: PathBuf,
    sources: Vec<Source>,
    index: HashMap<String, usize>,
    // 0 unvisited, 1 on the stack, 2 done
    state: HashMap<String, u8>,
    stack: Vec<String>,
    order: Vec<String>,
    diagnostics: Vec<Diagnostic>,
}

impl Loader<'_> {
    fn read(&mut self, key: &str) -> usize {
        if let Some(&i) = self.index.get(key) {
            return i;
        }
        let path = format!("{key}.lf");
        let bytes = self.options.read(&self.root.join(&path));
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let module = match (self.parse)(&bytes, key) {
            Ok(module) => Some(module),
            Err(errors) => {
                self.diagnostics.extend(
                    errors
                        .iter()
                        .map(|d| Diagnostic::from_parse(d, &path, &text)),
                );
                None
            }
        };
        self.sources.push(Source {
            key: key.to_owned(),
            path,
            text,
            module,
        });
        self.index.insert(key.to_owned(), self.sources.len() - 1);
        self.sources.len() - 1
    }

    // Depth-first over imports: L016 for a bad or missing module, L015 for a cycle
    fn visit(&mut self, key: &str) {
        if let Some(1 | 2) = self.state.get(key) {
            return;
        }
        self.state.insert(key.to_owned(), 1);
        self.stack.push(key.to_owned());
        let i = self.read(key);
        let imports: Vec<(String, Span)> = self.sources[i].module.as_ref().map_or_default(|m| {
            m.imports
                .iter()
                .map(|im| (im.path.clone(), im.span))
                .collect()
        });
        for (target, span) in imports {
            let (path, text) = (self.sources[i].path.clone(), self.sources[i].text.clone());
            let help = if target == COMPILE_PROGRAM {
                COMPILE_PROGRAM_HELP.to_owned()
            } else {
                format!("the source root is {}", self.root.display())
            };
            let problem = if !is_module_key(&target) {
                Some(format!(
                    "`\"{target}\"` is not a module key; import a file directly in the source root by its stem"
                ))
            } else if target == COMPILE_PROGRAM {
                Some(format!(
                    "`\"{target}\"` is the compile program, not a module"
                ))
            } else if target == key {
                Some(format!("module `{key}` imports itself"))
            } else if !self
                .options
                .is_file(&self.root.join(format!("{target}.lf")))
            {
                Some(format!(
                    "module `{target}` not found: no `{target}.lf` in the source root"
                ))
            } else {
                None
            };
            if let Some(summary) = problem {
                self.diagnostics.push(
                    Diagnostic::new("L016", summary, &path)
                        .at(&text, span)
                        .help(help),
                );
                continue;
            }
            if self.state.get(&target) == Some(&1) {
                let from = self.stack.iter().position(|k| *k == target).unwrap_or(0);
                let mut cycle: Vec<&str> = self.stack[from..].iter().map(String::as_str).collect();
                cycle.push(&target);
                self.diagnostics.push(
                    Diagnostic::new(
                        "L015",
                        format!("import cycle: {}", cycle.join(" -> ")),
                        &path,
                    )
                    .at(&text, span),
                );
                continue;
            }
            self.visit(&target);
        }
        self.stack.pop();
        self.state.insert(key.to_owned(), 2);
        self.order.push(key.to_owned());
    }
}

/// One requested module file: the path to show the user, and its module key.
pub type Requested = (PathBuf, String);

/// The source root and the module files `paths` name (the root itself means each `*.lf`
/// directly in it), with `L016` for a path outside the root. `paths` defaults to `.`.
///
/// # Errors
/// A usage error: a path that does not exist, or paths that imply different roots.
pub fn resolve(
    paths: &[PathBuf],
    source_root: Option<&Path>,
) -> Result<(PathBuf, Vec<Requested>, Vec<Diagnostic>), Error> {
    let options = Options {
        source_root: source_root.map(Path::to_path_buf),
        ..Options::default()
    };
    resolve_with(paths, &options)
}

// [`resolve`], where a file may be only in the overlay
fn resolve_with(
    paths: &[PathBuf],
    options: &Options,
) -> Result<(PathBuf, Vec<Requested>, Vec<Diagnostic>), Error> {
    let paths: Vec<PathBuf> = if paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        paths.to_vec()
    };
    let canon: Vec<PathBuf> = paths
        .iter()
        .map(|p| {
            if options.overlay.contains_key(p) {
                Ok(p.clone())
            } else {
                canonical(p)
            }
        })
        .collect::<Result<_, _>>()?;
    let root = if let Some(root) = &options.source_root {
        canonical(root)?
    } else {
        let roots: Vec<PathBuf> = canon.iter().map(|p| root_for(p)).collect();
        if let Some(other) = roots.iter().find(|r| **r != roots[0]) {
            return Err(Error::Usage(format!(
                "the paths imply different source roots, {} and {}; pass --source-root to choose one",
                roots[0].display(),
                other.display()
            )));
        }
        roots[0].clone()
    };
    let mut diagnostics = Vec::new();
    let mut requested: Vec<Requested> = Vec::new();
    for (given, path) in paths.iter().zip(&canon) {
        let files: Vec<Requested> = if *path == root {
            root_files(&root)
                .into_iter()
                .map(|key| {
                    let file = format!("{key}.lf");
                    let shown = if *given == Path::new(".") {
                        PathBuf::from(file)
                    } else {
                        given.join(file)
                    };
                    (shown, key)
                })
                .collect()
        } else if path.parent() == Some(root.as_path())
            && path.file_name() == Some(format!("{COMPILE_PROGRAM}.lf").as_ref())
        {
            diagnostics.push(
                Diagnostic::new(
                    "L016",
                    format!("`{COMPILE_PROGRAM}.lf` is the compile program, not a module"),
                    &given.display().to_string(),
                )
                .help(COMPILE_PROGRAM_HELP),
            );
            continue;
        } else if options.is_file(path)
            && path.extension().is_some_and(|e| e == "lf")
            && path.parent() == Some(root.as_path())
        {
            path.file_stem()
                .map_or_default(|s| vec![(given.clone(), s.to_string_lossy().into_owned())])
        } else {
            diagnostics.push(
                Diagnostic::new(
                    "L016",
                    "path is outside the source root",
                    &given.display().to_string(),
                )
                .help(format!("the source root is {}", root.display())),
            );
            continue;
        };
        for file in files {
            if !requested.iter().any(|(_, key)| *key == file.1) {
                requested.push(file);
            }
        }
    }
    Ok((root, requested, diagnostics))
}

/// Resolves the source root and loads every requested module and its import closure.
///
/// # Errors
/// A usage error: a path that does not exist, or paths that imply different roots.
pub fn load(paths: &[PathBuf], options: &Options, parse: Parse) -> Result<Loaded, Error> {
    let (root, requested, mut diagnostics) = resolve_with(paths, options)?;
    let toml = std::fs::read_to_string(root.join("lingua.toml")).unwrap_or_default();
    diagnostics.splice(0..0, check_toml(&toml));
    let requested: Vec<String> = requested.into_iter().map(|(_, key)| key).collect();
    let mut loader = Loader {
        parse,
        options,
        root: root.clone(),
        sources: Vec::new(),
        index: HashMap::new(),
        state: HashMap::new(),
        stack: Vec::new(),
        order: Vec::new(),
        diagnostics,
    };
    for key in &requested {
        loader.visit(key);
    }
    let Loader {
        mut sources,
        order,
        diagnostics,
        ..
    } = loader;
    // Imports before importers: the depth-first postorder
    sources.sort_by_key(|s| order.iter().position(|k| *k == s.key));
    Ok(Loaded {
        root,
        cache: options.cache,
        toml,
        sockets: cfg!(not(target_family = "wasm")),
        sources,
        requested,
        diagnostics,
        live: AtomicBool::new(false),
        costs: options.costs.clone(),
        coverage: options.coverage.clone(),
    })
}

/// `build.lf` and its import closure, when `paths` (default `.`) names a source root that has
/// one. It is loaded apart from the modules, so it is never in their link set.
///
/// # Errors
/// As [`load`].
pub(super) fn load_compile_program(
    paths: &[PathBuf],
    options: &Options,
    parse: Parse,
) -> Result<Option<Loaded>, Error> {
    let (root, _, _) = resolve_with(paths, options)?;
    let names_root =
        paths.is_empty() || paths.iter().any(|p| canonical(p).is_ok_and(|p| p == root));
    if !names_root || !options.is_file(&root.join(format!("{COMPILE_PROGRAM}.lf"))) {
        return Ok(None);
    }
    let mut loader = Loader {
        parse,
        options,
        root: root.clone(),
        sources: Vec::new(),
        index: HashMap::new(),
        state: HashMap::new(),
        stack: Vec::new(),
        order: Vec::new(),
        diagnostics: Vec::new(),
    };
    loader.visit(COMPILE_PROGRAM);
    let Loader {
        mut sources,
        order,
        diagnostics,
        ..
    } = loader;
    sources.sort_by_key(|s| order.iter().position(|k| *k == s.key));
    Ok(Some(Loaded {
        cache: options.cache,
        // Its diagnostics are the modules' to report; `catalog.columns` still reads `[db] url`
        toml: std::fs::read_to_string(root.join("lingua.toml")).unwrap_or_default(),
        root,
        sockets: cfg!(not(target_family = "wasm")),
        sources,
        requested: vec![COMPILE_PROGRAM.to_owned()],
        diagnostics,
        live: AtomicBool::new(false),
        costs: options.costs.clone(),
        coverage: options.coverage.clone(),
    }))
}

/// Not a directory. A provider-cache read misses, and `--offline` does not write one.
const MEMORY_ROOT: &str = "/lingua-playground";

/// One module from `source`, with no filesystem walk. Imports are `L016`: the playground
/// compiles this file alone. The cache policy is [`Cache::Offline`], so a provider effect
/// is not run.
pub(super) fn load_memory(key: &str, source: &str) -> Loaded {
    let path = format!("{key}.lf");
    let mut diagnostics = Vec::new();
    let module = match parse_source(source.as_bytes(), key) {
        Ok(module) => {
            for import in &module.imports {
                diagnostics.push(
                    Diagnostic::new(
                        "L016",
                        format!(
                            "module `{}` is not loaded; the playground compiles this file alone",
                            import.path
                        ),
                        &path,
                    )
                    .at(source, import.span)
                    .help("paste the other module into this file, or drop the import"),
                );
            }
            Some(Arc::new(module))
        }
        Err(errors) => {
            diagnostics.extend(
                errors
                    .iter()
                    .map(|d| Diagnostic::from_parse(d, &path, source)),
            );
            None
        }
    };
    Loaded {
        root: PathBuf::from(MEMORY_ROOT),
        cache: Cache::Offline,
        toml: String::new(),
        sockets: false,
        sources: vec![Source {
            key: key.to_owned(),
            path,
            text: source.to_owned(),
            module,
        }],
        requested: vec![key.to_owned()],
        diagnostics,
        live: AtomicBool::new(false),
        costs: None,
        coverage: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_keys_are_one_ident_spelling() {
        for good in ["money", "_money", "__", "a1_b"] {
            assert!(is_module_key(good), "{good}");
        }
        for bad in ["_", "", "1a", "a/b", "a.b", "a-b"] {
            assert!(!is_module_key(bad), "{bad}");
        }
    }

    #[test]
    fn toml_accepts_the_legal_keys() {
        let ok = "# c\nversion = \"lingua1\"\n\n[db]\nurl = \"postgres://x\"\n\n[net]\nallow_non_public = false\n";
        assert_eq!(check_toml(ok), []);
    }

    #[test]
    fn toml_rejects_other_versions_and_keys_with_l050() {
        let codes = |t: &str| {
            check_toml(t)
                .iter()
                .map(|d| (d.code, d.span.unwrap().start.line))
                .collect::<Vec<_>>()
        };
        assert_eq!(codes("version = \"lingua2\"\n"), [("L050", 1)]);
        assert_eq!(
            codes("name = \"x\"\n[db]\nuser = \"u\"\n"),
            [("L050", 1), ("L050", 3)]
        );
        assert_eq!(codes("[tools]\n"), [("L050", 1)]);
        assert_eq!(codes("[net]\nallow_non_public = 1\n"), [("L050", 2)]);
    }
}

//! `lingua pack` (docs/lingua1.md, Context packer): a comment-shaped header with what each
//! imported name means, then the file's original bytes. It runs the fixed point, so imported
//! generative types are expanded under the same cache policy as `check`, but it does not run
//! examples and does not need the file itself to typecheck.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use super::body::effect_text;
use super::splice::Splice;
use super::types::show;
use super::{Checked, Error, Options, decl, finish, package};
use crate::ast::{Decl, Module, Span, Stmt, TypeExpr, print, quote};
use crate::lex::{TokenKind, lex_source};
use crate::parse::parse_source;
use crate::provider::{self, Generated};
use crate::tir::{Symbol, SymbolId, SymbolKind, TirExpr, TirKind, Type};

/// `lingua pack FILE`: the header and the file's bytes, and whether the header is free of
/// diagnostics (an import that does not resolve). With `focus` (`--fn NAME`) the header has
/// only what `NAME` uses and the source is `NAME`'s declaration; `callers` adds each call site
/// of `NAME` in the source root's modules that import it.
///
/// # Errors
/// A usage error: no file or several, a directory, a path that does not exist, or a `focus`
/// that `FILE` does not declare.
#[allow(clippy::too_many_lines)]
pub fn pack(
    paths: &[PathBuf],
    options: &Options,
    focus: Option<&str>,
    callers: bool,
) -> Result<(Vec<u8>, bool), Error> {
    let file = one_file("pack", paths)?;
    let loaded = package::load(std::slice::from_ref(file), options, &package::parse_module)?;
    let bytes = std::fs::read(file).map_err(|err| {
        Error::Usage(format!(
            "cannot read `{}`: {err}; check the path and try again",
            file.display()
        ))
    })?;

    let name = |p: &Path| p.file_name().map(|s| s.to_string_lossy().into_owned());
    let key = file
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let source = loaded
        .requested
        .first()
        .and_then(|k| loaded.index(k))
        .map(|i| &loaded.sources[i]);
    let module = source.and_then(|s| s.module.as_deref());

    // `--fn NAME`: the lines of its declaration, and every identifier on them
    let focused = focus
        .map(|wanted| focus_on(module, &name(file).unwrap_or_default(), wanted, &bytes))
        .transpose()?;

    let (checked, more) = decl::check_package(&loaded);
    let mut out = format!(
        "# lingua pack {}\n# module {key}\n# language: lingua1\n\n",
        name(file).unwrap_or_default(),
    );

    let own = source.map_or_else(|| file.display().to_string(), |s| s.path.clone());
    let imports = module.map_or(&[][..], |m| &m.imports[..]);
    let targets: Vec<usize> = imports
        .iter()
        .filter_map(|i| loaded.index(&i.path))
        .collect();
    let is_target = |path: &str| targets.iter().any(|&t| loaded.sources[t].path == path);
    let is_cache = |path: &str| {
        let mut keys = targets.iter().map(|&t| &loaded.sources[t].key);
        keys.any(|key| provider::cache_name(key) == path)
    };

    // What stops an import resolving: the loader's report on this file (`L016`, `L015`, a
    // parse error) or on a module it imports, an unknown export (`L010`), and an imported
    // module's `--offline` miss (`L071`) or corrupt cache file
    let diagnostics = finish(
        loaded
            .diagnostics
            .iter()
            .filter(|d| d.path == own || is_target(&d.path))
            .chain(more.iter().filter(|d| {
                (d.code == "L010" && d.path == own)
                    || (d.code == "L071" && is_target(&d.path))
                    || is_cache(&d.path)
            }))
            .cloned()
            .collect(),
    );
    for d in &diagnostics {
        for line in d.to_string().lines() {
            out.extend(["# ", line, "\n"]);
        }
        out.push('\n');
    }

    let own_index = source.and_then(|s| loaded.index(&s.key));
    let used = focused.as_ref().map(|(.., used)| used);
    out.push_str(&interfaces(&checked, &loaded, imports, used, own_index));

    if let (true, Some((wanted, ..))) = (callers, &focused) {
        let sites = call_sites(&loaded.root, &key, wanted);
        let sites = if sites.is_empty() {
            "# (none)\n".to_owned()
        } else {
            sites
                .iter()
                .fold(String::new(), |all, site| format!("{all}# {site}\n"))
        };
        let _ = write!(out, "# callers\n{sites}\n");
    }

    Ok(match focused {
        None => {
            out.push_str("# --- source (unchanged) ---\n");
            ([out.into_bytes(), bytes].concat(), diagnostics.is_empty())
        }
        Some((wanted, lines, _)) => {
            let _ = writeln!(out, "# --- source of {wanted} (unchanged) ---");
            let text: Vec<u8> = bytes
                .split_inclusive(|&b| b == b'\n')
                .skip(lines.start().saturating_sub(1))
                .take(lines.end() + 1 - lines.start())
                .flatten()
                .copied()
                .collect();
            ([out.into_bytes(), text].concat(), diagnostics.is_empty())
        }
    })
}

/// The one file `command` takes.
///
/// # Errors
/// A usage error: no path, several, or a directory.
pub(super) fn one_file<'a>(command: &str, paths: &'a [PathBuf]) -> Result<&'a PathBuf, Error> {
    match paths {
        [dir] if dir.is_dir() => Err(Error::Usage(format!(
            "{command} takes one `.lf` file, not a directory; pass a file such as `lingua {command} a.lf`"
        ))),
        [file] => Ok(file),
        [] => Err(Error::Usage(format!(
            "{command} needs one `.lf` file, e.g. `lingua {command} order.lf`"
        ))),
        _ => Err(Error::Usage(format!(
            "{command} takes one file; run `lingua {command}` once per file"
        ))),
    }
}

// `--fn NAME`'s declaration lines in `file`, and every identifier on them
fn focus_on<'a>(
    module: Option<&Module>,
    file: &str,
    wanted: &'a str,
    bytes: &[u8],
) -> Result<Focus<'a>, Error> {
    let decls: Vec<(&str, Span)> = module
        .map_or(&[][..], |m| &m.decls[..])
        .iter()
        .filter_map(declared)
        .collect();
    let Some(&(_, span)) = decls.iter().find(|(n, _)| *n == wanted) else {
        let names: Vec<&str> = decls.iter().map(|(n, _)| *n).collect();
        return Err(Error::Usage(if names.is_empty() {
            format!(
                "`{wanted}` is not a declaration in {file}, which declares none; drop --fn to pack the whole file"
            )
        } else {
            format!(
                "`{wanted}` is not a declaration in {file}; pick one of {}, or drop --fn to pack the whole file",
                names.join(", ")
            )
        }));
    };
    let lines = span.start.line..=span.end.line;
    let used: HashSet<String> = lex_source(bytes)
        .unwrap_or_default()
        .into_iter()
        .filter(|t| lines.contains(&t.location.line))
        .filter_map(|t| match t.kind {
            TokenKind::Identifier(n) => Some(n),
            _ => None,
        })
        .collect();
    Ok((wanted, lines, used))
}

// `--fn NAME`: the name, its declaration's lines, and the identifiers on them
type Focus<'a> = (&'a str, RangeInclusive<usize>, HashSet<String>);

// Each imported name's interface (only those in `used`, when given), in import order and
// definition order within one import, then the types they name from other modules
fn interfaces(
    checked: &Checked,
    loaded: &package::Loaded,
    imports: &[crate::ast::Import],
    used: Option<&HashSet<String>>,
    own_index: Option<usize>,
) -> String {
    let mut out = String::new();
    // Each printed declaration by module and span, and the types it names still to print
    let mut seen: HashSet<(usize, usize, usize)> = HashSet::new();
    let mut queue: VecDeque<(usize, &str)> = VecDeque::new();
    for import in imports {
        let Some(t) = loaded.index(&import.path) else {
            continue;
        };
        let Some(imported) = &loaded.sources[t].module else {
            continue;
        };
        let mut entries: Vec<((usize, usize), String)> = import
            .names
            .iter()
            .filter(|n| used.is_none_or(|used| used.contains(*n)))
            .filter_map(|n| {
                let (at, text) = entry(checked, &loaded.sources[t].text, t, imported, n)?;
                seen.insert((t, at.start.line, at.start.column));
                queue.extend(uses(imported, n).into_iter().map(|u| (t, u)));
                let path = &loaded.sources[t].path;
                let head = format!(
                    "# import {n} from \"{}\"\n# defined in {path}\n",
                    import.path
                );
                Some(((at.start.line, at.start.column), format!("{head}{text}\n")))
            })
            .collect();
        // Definition order in the defining module
        entries.sort_by_key(|(at, _)| *at);
        for (_, text) in entries {
            out.push_str(&text);
        }
    }

    out.push_str(&closure(checked, loaded, own_index, seen, queue));
    out
}

// The transitive closure: a type a printed declaration names, defined in another module
// (the declaring module or one it imports from) and not printed yet, to a fixed point
fn closure<'a>(
    checked: &Checked,
    loaded: &'a package::Loaded,
    own_index: Option<usize>,
    mut seen: HashSet<(usize, usize, usize)>,
    mut queue: VecDeque<(usize, &'a str)>,
) -> String {
    let mut out = String::new();
    let mut found: Vec<(usize, Span, String)> = Vec::new();
    while let Some((t, ty)) = queue.pop_front() {
        let Some(m) = defining(checked, loaded, t, ty).filter(|m| Some(*m) != own_index) else {
            continue;
        };
        let Some(module) = &loaded.sources[m].module else {
            continue;
        };
        let Some((at, text)) = entry(checked, &loaded.sources[m].text, m, module, ty) else {
            continue;
        };
        if seen.insert((m, at.start.line, at.start.column)) {
            found.push((m, at, text));
            queue.extend(uses(module, ty).into_iter().map(|u| (m, u)));
        }
    }
    // Grouped by module in the order first reached, definition order within one
    let rank = |m: usize| found.iter().position(|(f, ..)| *f == m);
    let mut ordered: Vec<&(usize, Span, String)> = found.iter().collect();
    ordered.sort_by_key(|(m, at, _)| (rank(*m), at.start.line, at.start.column));
    for (m, _, text) in ordered {
        let s = &loaded.sources[*m];
        let _ = write!(
            out,
            "# from \"{}\"\n# defined in {}\n{text}\n",
            s.key, s.path
        );
    }
    out
}

// A top-level declaration's name and span, for `--fn`
fn declared(decl: &Decl) -> Option<(&str, Span)> {
    match decl {
        Decl::Alias { span, name, .. }
        | Decl::Product { span, name, .. }
        | Decl::Sum { span, name, .. }
        | Decl::Generative { span, name, .. }
        | Decl::Resource { span, name, .. }
        | Decl::Function { span, name, .. }
        | Decl::Const { span, name, .. } => Some((name, *span)),
        _ => None,
    }
}

// The type names in the interface `entry` prints for `name`: parameters and return, an
// alias target, fields, payloads, a const's declared type
// ponytail: an expanded generative type's fields are type text, not walked; parse them with
// `provider::type_text` if a generated type ever names another module's type
fn uses<'a>(module: &'a Module, name: &str) -> Vec<&'a str> {
    fn named<'a>(ty: &'a TypeExpr, out: &mut Vec<&'a str>) {
        match ty {
            TypeExpr::Named(_, n) => out.push(n),
            TypeExpr::Apply(_, n, args) => {
                out.push(n);
                for a in args {
                    named(a, out);
                }
            }
            TypeExpr::AtLeast(_, t, _) | TypeExpr::Range(_, t, ..) => named(t, out),
            TypeExpr::Unquote(..) => {}
        }
    }
    let types: Vec<&TypeExpr> = module
        .decls
        .iter()
        .flat_map(|decl| match decl {
            Decl::Function {
                name: n,
                params,
                ret,
                ..
            } if n == name => params.iter().map(|p| &p.ty).chain([ret]).collect(),
            Decl::Alias { name: n, ty, .. } if n == name => vec![ty],
            Decl::Product {
                name: n, fields, ..
            } if n == name => fields.iter().map(|f| &f.ty).collect(),
            Decl::Sum {
                name: n, variants, ..
            } if n == name || variants.iter().any(|v| v.name == name) => {
                variants.iter().filter_map(|v| v.payload.as_ref()).collect()
            }
            Decl::Const {
                name: n,
                ty: Some(ty),
                ..
            } if n == name => vec![ty],
            _ => Vec::new(),
        })
        .collect();
    let mut out = Vec::new();
    for t in types {
        named(t, &mut out);
    }
    out
}

// The module that defines the type `ty` named in module `t`: `t` itself, or the module `t`
// imports it from. A prelude type has none.
fn defining(checked: &Checked, loaded: &package::Loaded, t: usize, ty: &str) -> Option<usize> {
    let module = loaded.sources[t].module.as_ref()?;
    let declares = module.decls.iter().any(|d| {
        matches!(d, Decl::Alias { name, .. } | Decl::Product { name, .. }
            | Decl::Sum { name, .. } | Decl::Generative { name, .. } if name == ty)
    }) || checked
        .generated
        .iter()
        .any(|(m, _, g, _)| *m == t && g == ty);
    if declares {
        return Some(t);
    }
    module
        .imports
        .iter()
        .find(|i| i.names.iter().any(|n| n == ty))
        .and_then(|i| loaded.index(&i.path))
}

// `file:line: text` for each line that calls `name` in a module directly in `root` that
// imports it from module `key`, in path then line order
fn call_sites(root: &Path, key: &str, name: &str) -> Vec<String> {
    package::root_files(root)
        .into_iter()
        .filter(|k| k != key)
        .flat_map(|k| {
            let path = format!("{k}.lf");
            let bytes = std::fs::read(root.join(&path)).unwrap_or_default();
            let imports = parse_source(&bytes, &k).is_ok_and(|m| {
                m.imports
                    .iter()
                    .any(|i| i.path == key && i.names.iter().any(|n| n == name))
            });
            let tokens = if imports {
                lex_source(&bytes).unwrap_or_default()
            } else {
                Vec::new()
            };
            let mut lines: Vec<usize> = tokens
                .windows(2)
                .filter(|w| {
                    w[0].kind == TokenKind::Identifier(name.to_owned())
                        && w[1].kind == TokenKind::LeftParen
                })
                .map(|w| w[0].location.line)
                .collect();
            lines.dedup();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            lines
                .into_iter()
                .map(|line| {
                    let call = text.lines().nth(line - 1).unwrap_or_default().trim();
                    format!("{path}:{line}: {call}")
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

// The interface text of `name` from module `t`, and where it is defined
pub(super) fn entry(
    checked: &Checked,
    source: &str,
    t: usize,
    module: &Module,
    name: &str,
) -> Option<(Span, String)> {
    let ty = |ty: &TypeExpr| {
        let text = spanned(source, ty.span());
        provider::type_text(&text).unwrap_or(text)
    };
    // A generated type that is `name` or has the constructor `name`
    let expanded = |n: &str, span: Span| {
        let (.., generated) = checked
            .generated
            .iter()
            .find(|(m, _, g, _)| *m == t && g == n)?;
        let defines = n == name
            || matches!(generated, Generated::Sum(vs) if vs.iter().any(|(v, _)| v == name));
        defines.then(|| {
            (
                span,
                format!("# expanded\n{}", provider::print(n, generated)),
            )
        })
    };
    module.decls.iter().find_map(|decl| match decl {
        Decl::Function {
            span,
            name: n,
            params,
            ret,
            effects,
            ..
        } if n == name => {
            // A bound broken over lines stays in the comment
            let ty = |t: &TypeExpr| ty(t).replace('\n', "\n# ");
            let params: Vec<String> = params
                .iter()
                .map(|p| format!("{}: {}", p.name, ty(&p.ty)))
                .collect();
            let effects: Vec<String> = effects.iter().map(effect_text).collect();
            let sig = format!(
                "# {n}({}) -> {}\n#   {}\n",
                params.join(", "),
                ty(ret),
                effects.join("\n#   ")
            );
            Some((*span, sig))
        }
        Decl::Alias {
            span,
            name: n,
            ty: aliased,
        } if n == name => Some((*span, format!("type {n} = {}\n", ty(aliased)))),
        Decl::Product {
            span,
            name: n,
            fields,
        } if n == name => {
            let fields = fields.iter().map(|f| (f.name.clone(), ty(&f.ty))).collect();
            Some((*span, provider::print(n, &Generated::Record(fields))))
        }
        Decl::Sum {
            span,
            name: n,
            variants,
        } if n == name || variants.iter().any(|v| v.name == name) => {
            let variants = variants
                .iter()
                .map(|v| (v.name.clone(), v.payload.as_ref().map(ty)))
                .collect();
            Some((*span, provider::print(n, &Generated::Sum(variants))))
        }
        Decl::Generative { span, name: n, .. } => expanded(n, *span),
        Decl::ComptimeBlock { body, .. } => body.iter().find_map(|stmt| match stmt {
            Stmt::Provide { span, name: n, .. } => expanded(n, *span),
            _ => None,
        }),
        Decl::Const {
            span,
            name: n,
            ty: declared,
            effect,
            ..
        } if n == name => {
            let declared = declared
                .as_ref()
                .map_or_else(String::new, |t| format!(": {}", ty(t)));
            let effect = match effect {
                crate::ast::Effect::Pure => " ".to_owned(),
                e => format!("\n  {}\n  ", effect_text(e)),
            };
            // A const that did not fold prints without a value rather than an invented one
            let value = checked
                .symbols
                .iter()
                .position(|s| s.name == *n && s.module == module.key && s.kind == SymbolKind::Const)
                .and_then(|id| checked.consts.get(&u32::try_from(id).ok()?))
                .and_then(|e| literal(checked, e));
            let text = match value {
                Some(v) => format!("const {n}{declared}{effect}= {v}\n"),
                None => format!("const {n}{declared}\n"),
            };
            Some((*span, text))
        }
        _ => None,
    })
}

/// Module `m`'s residue as source, what `lingua expand` prints: its imports, then each
/// declaration in source order, a blank line between. A generative type or a package
/// `comptime` block stands as the types it expanded to, each splice is in place of its call,
/// and each folded comptime root (a const initializer, a `comptime` operand, a bound) is its
/// value as a literal; an untyped binding gets its type. A root whose value has no literal
/// (`Type`, `Expr`), or whose literal or type names what `m` does not import (qualified paths
/// are not lingua1), prints as written. A splice that names what `m` does not import adds the
/// import, or prints as its call when `m`'s source `text` uses that name for something else.
pub(super) fn residue(checked: &Checked, m: usize, module: &Module, text: &str) -> String {
    let words: HashSet<String> = lex_source(text.as_bytes())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|t| match t.kind {
            TokenKind::Identifier(n) => Some(n),
            _ => None,
        })
        .collect();
    let mut printed: Vec<&Splice> = Vec::new();
    // Each added import: the name and its module
    let mut added: Vec<(&str, &str)> = Vec::new();
    // Every name those bind, and the module it comes from
    let mut bound: HashMap<&str, &str> = HashMap::new();
    for splice in checked.spliced.iter().filter(|s| s.module == m) {
        let Some(imports) = &splice.imports else {
            continue;
        };
        let clear = imports.iter().all(|i| {
            i.binds.iter().all(|n| {
                !words.contains(n) && bound.get(n.as_str()).is_none_or(|from| *from == i.from)
            })
        });
        if !clear {
            continue;
        }
        printed.push(splice);
        for i in imports {
            bound.extend(i.binds.iter().map(|n| (n.as_str(), i.from.as_str())));
            if !added.contains(&(&i.name, &i.from)) {
                added.push((&i.name, &i.from));
            }
        }
    }
    let spliced = |span: Span| {
        printed
            .iter()
            .find(|s| s.call.span() == span)
            .map(|s| &s.body)
    };
    let folded = |span: Span| folded(checked, m, module, span);
    let generated = |name: &str| generated(checked, m, name);
    let imports = module.imports.iter().fold(String::new(), |out, i| {
        format!("{out}import {} from \"{}\"\n", i.names.join(", "), i.path)
    });
    let imports = added.iter().fold(imports, |out, (name, from)| {
        format!("{out}import {name} from \"{from}\"\n")
    });
    let decls: Vec<String> = module
        .decls
        .iter()
        .flat_map(|d| match d {
            Decl::Generative { name, .. } => generated(name).into_iter().collect(),
            Decl::ComptimeBlock { body, .. } => body
                .iter()
                .filter_map(|stmt| match stmt {
                    Stmt::Provide { name, .. } => generated(name),
                    _ => None,
                })
                .collect(),
            d => print::decl(d, &spliced, &folded)
                .into_iter()
                .collect::<Vec<_>>(),
        })
        .collect();
    let text = if imports.is_empty() {
        decls.join("\n")
    } else {
        format!("{imports}\n{}", decls.join("\n"))
    };
    quote::clean(&text)
}

/// The type `name` that module `m` declares, as [`residue`] prints it.
pub(super) fn type_decl(
    checked: &Checked,
    m: usize,
    module: &Module,
    name: &str,
) -> Option<String> {
    let written = || {
        let decl = module.decls.iter().find(|d| {
            matches!(d, Decl::Alias { name: n, .. } | Decl::Product { name: n, .. }
                | Decl::Sum { name: n, .. } if n == name)
        })?;
        print::decl(decl, &|_| None, &|span| folded(checked, m, module, span))
    };
    generated(checked, m, name).or_else(written)
}

// The value of module `m`'s comptime root at `span` as a literal, and its type
pub(super) fn folded(
    checked: &Checked,
    m: usize,
    module: &Module,
    span: Span,
) -> Option<(String, String)> {
    let (.., e) = checked
        .folded
        .iter()
        .find(|(fm, root, _)| *fm == m && *root == span)?;
    visible(checked, module, e).then_some(())?;
    Some((literal(checked, e)?, show(&checked.symbols, &e.ty)))
}

// What the generated type `name` of module `m` expanded to
fn generated(checked: &Checked, m: usize, name: &str) -> Option<String> {
    checked
        .generated
        .iter()
        .find(|(gm, _, g, _)| *gm == m && g == name)
        .map(|(.., g)| provider::print(name, g))
}

// A folded value as a Lingua literal; record fields are named
pub(super) fn literal(checked: &Checked, e: &TirExpr) -> Option<String> {
    let symbol = |id: u32| &checked.symbols[id as usize];
    let all = |items: &[TirExpr]| -> Option<Vec<String>> {
        items.iter().map(|i| literal(checked, i)).collect()
    };
    Some(match &e.kind {
        TirKind::Int(n) => n.to_string(),
        TirKind::Text(t) => crate::eval::quote(t),
        TirKind::Bool(b) => b.to_string(),
        TirKind::Nothing => "nothing".to_owned(),
        TirKind::List(items) => format!("[{}]", all(items)?.join(", ")),
        TirKind::Record(id, fields) => {
            let names = checked.fields.get(id).map_or(&[][..], Vec::as_slice);
            let fields: Vec<String> = names
                .iter()
                .zip(all(fields)?)
                .map(|((n, _), v)| format!("{n}: {v}"))
                .collect();
            format!("{}({})", symbol(*id).name, fields.join(", "))
        }
        TirKind::Variant(id, None) => symbol(*id).name.clone(),
        TirKind::Variant(id, Some(p)) => format!("{}({})", symbol(*id).name, literal(checked, p)?),
        _ => return None,
    })
}

// Whether each nominal type and constructor in `e`'s value and type resolves in `module`:
// its own, the prelude's, or imported (a constructor also through its type)
fn visible(checked: &Checked, module: &Module, e: &TirExpr) -> bool {
    fn typed(ty: &Type, sees: &dyn Fn(u32) -> bool) -> bool {
        match ty {
            Type::Nominal(id) => sees(*id),
            Type::List(t) => typed(t, sees),
            Type::Result(t, e) => typed(t, sees) && typed(e, sees),
            _ => true,
        }
    }
    fn valued(e: &TirExpr, sees: &dyn Fn(u32) -> bool) -> bool {
        match &e.kind {
            TirKind::List(items) => items.iter().all(|i| valued(i, sees)),
            TirKind::Record(id, fields) => sees(*id) && fields.iter().all(|f| valued(f, sees)),
            TirKind::Variant(id, p) => sees(*id) && p.as_deref().is_none_or(|p| valued(p, sees)),
            _ => true,
        }
    }
    let sees = |id: u32| sees(&checked.symbols, module, id);
    typed(&e.ty, &sees) && valued(e, &sees)
}

/// Whether the type or constructor `id` resolves in `module`: its own, the prelude's, or
/// imported (a constructor also through its type).
pub(crate) fn sees(symbols: &[Symbol], module: &Module, id: SymbolId) -> bool {
    let s = &symbols[id as usize];
    let imported = |name: &str| {
        module
            .imports
            .iter()
            .any(|i| i.path == s.module && i.names.iter().any(|n| n == name))
    };
    s.module == module.key
        || s.module == "prelude"
        || imported(&s.name)
        || matches!(s.kind, SymbolKind::Variant { parent, .. }
            if imported(&symbols[parent as usize].name))
}

// The source text `span` covers, across lines
fn spanned(source: &str, span: Span) -> String {
    let (first, last) = (span.start.line, span.end.line);
    source
        .lines()
        .enumerate()
        .skip(first.saturating_sub(1))
        .take((last + 1).saturating_sub(first))
        .map(|(i, line)| {
            let chars: Vec<char> = line.chars().collect();
            let from = if i + 1 == first {
                span.start.column.saturating_sub(1)
            } else {
                0
            };
            let to = if i + 1 == last {
                span.end.column.saturating_sub(1)
            } else {
                chars.len()
            };
            chars[from.min(chars.len())..to.clamp(from.min(chars.len()), chars.len())]
                .iter()
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

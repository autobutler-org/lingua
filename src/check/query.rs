//! What an editor asks of a checked package (`lingua lsp`): what the name or expression at a
//! position is, and where it is declared. The checker leaves a [`Note`] at each expression,
//! local, and field it types; a file-level name resolves by the module's declarations and
//! imports, whose text is `pack`'s.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::decl::find_word;
use super::package::{self, COMPILE_PROGRAM, Loaded, Options};
use super::types::{self, FULL, show};
use super::{Checked, Diagnostic, Error, check_all, check_program, pack};
use crate::ast::{Decl, Module, ResourceEffect, Span};
use crate::lex::{Keyword, Lexer, Location, StringPart, Token, TokenKind, lex_source};
use crate::report::slice;
use crate::tir::{SymbolId, SymbolKind, Type, TypeKind};

/// What a span in module `m` is: its type, and the declaration it names.
#[derive(Debug)]
pub(super) struct Note {
    pub m: usize,
    pub span: Span,
    pub ty: Type,
    pub of: Option<Refers>,
}

#[derive(Debug, Clone)]
pub(super) enum Refers {
    /// A local, a parameter, or a resource operation.
    Symbol(SymbolId),
    /// A field of a product.
    Field(SymbolId, String),
}

/// A checked package that keeps what it learned when there are diagnostics.
#[derive(Debug)]
pub struct Analysis {
    /// Sorted, and capped at 100 per file.
    pub diagnostics: Vec<Diagnostic>,
    loaded: Loaded,
    checked: Checked,
}

/// Checks `files`, canonical paths of modules, with their import closures: one [`Analysis`]
/// for each source root, and one for each `build.lf` among them.
///
/// # Errors
/// A usage error, as [`super::check`].
pub fn analyze(files: &[PathBuf], options: &Options) -> Result<Vec<Analysis>, Error> {
    let mut roots: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    let mut programs = Vec::new();
    for file in files {
        let root = package::root_for(file);
        if *file == root.join(format!("{COMPILE_PROGRAM}.lf")) {
            let program = package::load_compile_program(&[root], options, &package::parse_module)?;
            // ponytail: checks `build.lf` twice, once for its entry rules; split those from
            // `compile_entry` if a compile program ever gets slow to check
            programs.extend(program.map(|loaded| Analysis {
                diagnostics: check_program(&loaded).err().unwrap_or_default(),
                checked: check_all(&loaded).0,
                loaded,
            }));
        } else {
            roots.entry(root).or_default().push(file.clone());
        }
    }
    let mut out = Vec::new();
    for files in roots.values() {
        let loaded = package::load(files, options, &package::parse_module)?;
        let (checked, diagnostics) = check_all(&loaded);
        out.push(Analysis {
            diagnostics,
            loaded,
            checked,
        });
    }
    out.extend(programs);
    Ok(out)
}

impl Analysis {
    /// The source root, canonical. A diagnostic's path is relative to it.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.loaded.root
    }

    /// The text that was checked for the module at `path`, relative to the root.
    #[must_use]
    pub fn text(&self, path: &str) -> Option<&str> {
        Some(&self.loaded.sources[self.index(path)?].text)
    }

    fn index(&self, path: &str) -> Option<usize> {
        self.loaded.sources.iter().position(|s| s.path == path)
    }

    /// What is at `at` in the module at `path`, as Lingua source, and the span it describes.
    #[must_use]
    pub fn hover(&self, path: &str, at: Location) -> Option<(Span, String)> {
        let m = self.index(path)?;
        let word = word_under(&self.loaded.sources[m].text, at);
        if let Some(word) = &word {
            if let Some(note) = self.named(m, word.span) {
                return Some((word.span, self.describe(note, &word.name)));
            }
            if word.file_level
                && let Some(found) = self.declaration(m, &word.name)
            {
                return Some((word.span, found.text));
            }
        }
        let at = word.map_or(at, |w| w.span.start);
        let note = self
            .notes(m)
            .filter(|n| contains(n.span, at))
            // The innermost; of one span's, the first is the synthesized type
            .min_by_key(|n| (Reverse(key(n.span.start)), key(n.span.end)))?;
        let value = self
            .checked
            .folded
            .iter()
            .find(|(fm, span, _)| *fm == m && *span == note.span)
            .and_then(|(.., e)| pack::literal(&self.checked, e))
            .map_or_else(String::new, |v| format!(" = {v}"));
        let shown = self.show(&note.ty);
        Some((
            note.span,
            format!("{shown}{value}{}", self.behind(&note.ty)),
        ))
    }

    /// Where the name at `at` in the module at `path` is declared: the path of that module,
    /// relative to the root, and the name's span in it. A prelude name is declared in no file.
    #[must_use]
    pub fn definition(&self, path: &str, at: Location) -> Option<(&str, Span)> {
        let m = self.index(path)?;
        let word = word_under(&self.loaded.sources[m].text, at)?;
        let (m, name, owner, span) = match self.named(m, word.span).and_then(|n| n.of.as_ref()) {
            Some(Refers::Symbol(id)) => {
                let symbol = &self.checked.symbols[*id as usize];
                let owner = match symbol.kind {
                    SymbolKind::ResourceOp { resource } => {
                        &self.checked.symbols[resource as usize].name
                    }
                    _ => &symbol.name,
                };
                let m = self.loaded.index(&symbol.module)?;
                (m, &symbol.name, owner, symbol.span)
            }
            Some(Refers::Field(product, field)) => {
                let symbol = &self.checked.symbols[*product as usize];
                let m = self.loaded.index(&symbol.module)?;
                let written = self.module(m)?.decls.iter().find_map(|d| match d {
                    Decl::Product { name, fields, .. } if *name == symbol.name => {
                        fields.iter().find(|f| f.name == *field)
                    }
                    _ => None,
                });
                let span = written.map_or(symbol.span, |f| f.span);
                (m, field, &symbol.name, span)
            }
            None if word.file_level => {
                let found = self.declaration(m, &word.name)?;
                (found.m, &word.name, &word.name, found.span)
            }
            None => return None,
        };
        let source = &self.loaded.sources[m];
        if package::compile_prelude_of(&source.key, owner).is_some() {
            return None;
        }
        Some((&source.path, find_word(&source.text, span, name)))
    }

    fn module(&self, m: usize) -> Option<&Module> {
        self.loaded.sources[m].module.as_deref()
    }

    fn notes(&self, m: usize) -> impl Iterator<Item = &Note> {
        self.checked.notes.iter().filter(move |n| n.m == m)
    }

    // The note that says what the name at exactly `span` refers to
    fn named(&self, m: usize, span: Span) -> Option<&Note> {
        self.notes(m).find(|n| n.span == span && n.of.is_some())
    }

    fn show(&self, ty: &Type) -> String {
        show(&self.checked.symbols, ty)
    }

    // `type Percent = Int in 0 through 99` on its own line, when `ty` is such a name
    fn behind(&self, ty: &Type) -> String {
        match ty {
            Type::Nominal(id) => self
                .newtype(*id)
                .map_or_else(String::new, |t| format!("\n{t}")),
            _ => String::new(),
        }
    }

    // A newtype with its bounds folded
    fn newtype(&self, id: SymbolId) -> Option<String> {
        let symbol = &self.checked.symbols[id as usize];
        match &symbol.kind {
            SymbolKind::Type(TypeKind::Newtype { base, range })
                if !self.checked.poisoned.contains(&id) =>
            {
                let base = match base {
                    Type::Int => types::of_range(range.unwrap_or(FULL)),
                    base => base.clone(),
                };
                Some(format!("type {} = {}", symbol.name, self.show(&base)))
            }
            _ => None,
        }
    }

    fn describe(&self, note: &Note, name: &str) -> String {
        let shown = self.show(&note.ty);
        let behind = self.behind(&note.ty);
        let Some(Refers::Symbol(id)) = note.of else {
            return format!("{name}: {shown}{behind}");
        };
        let symbol = &self.checked.symbols[id as usize];
        if let SymbolKind::ResourceOp { resource } = symbol.kind {
            let resource = &self.checked.symbols[resource as usize];
            return self
                .loaded
                .index(&resource.module)
                .and_then(|m| self.declared(m, &resource.name))
                .map_or(shown, |found| found.text);
        }
        let value = self.checked.consts.get(&id);
        let keyword = match symbol.kind {
            SymbolKind::Param => "",
            _ if value.is_some() => "const ",
            _ if symbol.mutable => "var ",
            _ => "let ",
        };
        if self.checked.poisoned.contains(&id) {
            return format!("{keyword}{name}");
        }
        let value = value
            .and_then(|e| pack::literal(&self.checked, e))
            .map_or_else(String::new, |v| format!(" = {v}"));
        format!("{keyword}{name}: {shown}{value}{behind}")
    }

    // The declaration that the file-level `name` means in module `m`: its own, or an import's,
    // where importing a sum brings its constructors
    fn declaration(&self, m: usize, name: &str) -> Option<Found> {
        self.declared(m, name).or_else(|| {
            self.module(m)?.imports.iter().find_map(|import| {
                let t = self.loaded.index(&import.path).filter(|&t| t != m)?;
                let found = self.declared(t, name)?;
                let brought = import.names.iter().any(|n| {
                    n == name
                        || self
                            .declared(t, n)
                            .is_some_and(|sum| sum.span == found.span)
                });
                brought.then_some(found)
            })
        })
    }

    fn declared(&self, m: usize, name: &str) -> Option<Found> {
        let module = self.module(m)?;
        let source = &self.loaded.sources[m];
        let text = package::compile_prelude_of(&source.key, name).unwrap_or(&source.text);
        let resource = module.decls.iter().find_map(|d| match d {
            Decl::Resource { span, name: n, op } if n == name => {
                let params: Vec<String> = op
                    .params
                    .iter()
                    .map(|p| format!("{}: {}", p.name, slice(text, p.ty.span())))
                    .collect();
                let effect = match op.effect {
                    ResourceEffect::Read => "reads",
                    ResourceEffect::Write => "writes",
                };
                let shown = format!(
                    "resource {n}\n  fn {}({}) -> {}\n    {effect}\nend resource {n}",
                    op.name,
                    params.join(", "),
                    slice(text, op.ret.span()),
                );
                Some((*span, shown))
            }
            _ => None,
        });
        let (span, text) =
            resource.or_else(|| pack::entry(&self.checked, text, m, module, name))?;
        // `pack` writes a function as a comment
        let text = match text.strip_prefix(&format!("# {name}(")) {
            Some(rest) => format!("fn {name}({}", rest.replace("\n# ", "\n")),
            None => text,
        };
        let alias = module
            .decls
            .iter()
            .any(|d| matches!(d, Decl::Alias { name: n, .. } if n == name));
        let folded = self
            .checked
            .symbols
            .iter()
            .position(|s| alias && s.name == name && s.module == source.key)
            .and_then(|id| self.newtype(SymbolId::try_from(id).ok()?));
        Some(Found {
            m,
            span,
            text: folded.unwrap_or_else(|| text.trim_end().to_owned()),
        })
    }
}

// A declaration: its module, its whole span, and what a hover shows
struct Found {
    m: usize,
    span: Span,
    text: String,
}

struct Word {
    name: String,
    span: Span,
    // Not after `.` and not before `:`, where a name is a field, an operation, or a parameter
    file_level: bool,
}

fn key(at: Location) -> (usize, usize) {
    (at.line, at.column)
}

fn contains(span: Span, at: Location) -> bool {
    key(span.start) <= key(at) && key(at) < key(span.end)
}

// The identifier at `at` or ending there, in code or in a text hole
fn word_under(source: &str, at: Location) -> Option<Word> {
    word_in(&lex_source(source.as_bytes()).ok()?, at)
}

fn word_in(tokens: &[Token], at: Location) -> Option<Word> {
    let i = tokens.iter().position(|t| {
        matches!(t.kind, TokenKind::Identifier(_) | TokenKind::String(_))
            && key(t.location) <= key(at)
            && key(at) <= key(t.end)
    })?;
    match &tokens[i].kind {
        TokenKind::Identifier(name) => {
            let before = i.checked_sub(1).map(|i| &tokens[i].kind);
            let after = tokens.get(i + 1).map(|t| &t.kind);
            let labeled = after == Some(&TokenKind::Colon)
                && before != Some(&TokenKind::Keyword(Keyword::Const));
            Some(Word {
                name: name.clone(),
                span: Span {
                    start: tokens[i].location,
                    end: tokens[i].end,
                },
                file_level: before != Some(&TokenKind::Dot) && !labeled,
            })
        }
        TokenKind::String(parts) => parts.iter().find_map(|part| {
            let StringPart::Hole { source, location } = part else {
                return None;
            };
            let mut lexer = Lexer::starting_at(source, *location);
            let hole: Vec<Token> = std::iter::from_fn(|| lexer.next_token().ok())
                .take_while(|t| t.kind != TokenKind::Eof)
                .collect();
            word_in(&hole, at)
        }),
        _ => None,
    }
}

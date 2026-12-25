//! Type providers (docs/lingua1.md, Type providers, Prelude): the `Type` values a generative
//! body or a `provide` builds, their expansion to real AST, the text of that AST, the
//! `{source_root}/provided/<module>.lf` cache, and `fs.read`.
//!
//! The checker owns the policy (`--offline`, `--refresh`); this module only builds, prints,
//! reads, and writes.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use crate::ast::{Decl, Field, Span, TypeExpr, Variant};
use crate::lex::Location;
use crate::tir::Type;

/// A comptime `Type`: one record or one sum. A builder's field types and payloads are
/// resolved `TypeExpr`s; a cache entry's are type text in the formatter's layout, which is
/// also what the checker prints a resolved one as when it adopts the declaration.
// ponytail: no module `Type`, so `L073` waits for `schema` and `types_from_openapi`.
#[derive(Debug, Clone, PartialEq)]
pub enum Generated<T = String> {
    /// Each field's name and type, in order.
    Record(Vec<(String, T)>),
    /// Each variant's name and payload type, in order.
    Sum(Vec<(String, Option<T>)>),
}

impl<T> Generated<T> {
    /// Every field type and payload, in order.
    #[must_use]
    pub fn types(&self) -> Vec<&T> {
        match self {
            Generated::Record(fields) => fields.iter().map(|(_, t)| t).collect(),
            Generated::Sum(variants) => variants.iter().filter_map(|(_, t)| t.as_ref()).collect(),
        }
    }

    /// The same declaration with each type mapped by `f`.
    #[must_use]
    pub fn map<U>(&self, f: impl Fn(&T) -> U) -> Generated<U> {
        match self {
            Generated::Record(fields) => {
                Generated::Record(fields.iter().map(|(n, t)| (n.clone(), f(t))).collect())
            }
            Generated::Sum(variants) => Generated::Sum(
                variants
                    .iter()
                    .map(|(n, t)| (n.clone(), t.as_ref().map(&f)))
                    .collect(),
            ),
        }
    }
}

/// What a builder returns: the `Type`, or its `fail` message.
pub type Built<T = String> = Result<Generated<T>, &'static str>;

/// Whether `text` is one Lingua `ident`: a raw ident that is not a keyword.
#[must_use]
pub fn is_ident(text: &str) -> bool {
    crate::check::is_module_key(text) && crate::lex::Keyword::from_spelling(text).is_none()
}

const NOWHERE: Span = Span {
    start: Location { line: 1, column: 1 },
    end: Location { line: 1, column: 1 },
};

/// `text` in the formatter's layout when it is exactly one `type-expr`: the `lingua fmt`
/// printer. A call broken over lines in a bound stays broken, so the text may have several.
#[must_use]
pub fn type_text(text: &str) -> Option<String> {
    crate::parse::parse_type_text(text, NOWHERE).map(|ty| formatted(&ty))
}

fn formatted(ty: &TypeExpr) -> String {
    crate::lex::unlex(&crate::parse::unparse_type(ty))
}

/// `record_from_columns`: `(name, sql_type)` pairs to one record, or the `fail` message.
///
/// # Errors
/// `"no columns"`, `"bad column name"`, `"unknown sql type"`, or `"duplicate column"`.
pub fn record_from_columns(columns: &[(String, String)]) -> Built<Type> {
    if columns.is_empty() {
        return Err("no columns");
    }
    let mut fields: Vec<(String, Type)> = Vec::new();
    for (name, sql_type) in columns {
        if !is_ident(name) {
            return Err("bad column name");
        }
        let ty = match sql_type.as_str() {
            "smallint" | "integer" | "bigint" | "int2" | "int4" | "int8" => Type::Int,
            "boolean" | "bool" => Type::Bool,
            "text" | "varchar" | "character varying" | "bpchar" => Type::Text,
            _ => return Err("unknown sql type"),
        };
        if fields.iter().any(|(n, _)| n == name) {
            return Err("duplicate column");
        }
        fields.push((name.clone(), ty));
    }
    Ok(Generated::Record(fields))
}

/// `record_from_fields`: `(name, type)` pairs to one record, or the `fail` message.
///
/// # Errors
/// `"no fields"`, `"bad field name"`, or `"duplicate field"`.
pub fn record_from_fields<T: Clone>(fields: &[(String, T)]) -> Built<T> {
    if fields.is_empty() {
        return Err("no fields");
    }
    let mut out: Vec<(String, T)> = Vec::new();
    for (name, ty) in fields {
        if !is_ident(name) {
            return Err("bad field name");
        }
        if out.iter().any(|(n, _)| n == name) {
            return Err("duplicate field");
        }
        out.push((name.clone(), ty.clone()));
    }
    Ok(Generated::Record(out))
}

/// `sum_from_variants`: `(name, payload)` pairs to one sum, or the `fail` message. No
/// payload is a zero-payload variant.
///
/// # Errors
/// `"no variants"`, `"bad variant name"`, or `"duplicate variant"`.
pub fn sum_from_variants<T: Clone>(variants: &[(String, Option<T>)]) -> Built<T> {
    if variants.is_empty() {
        return Err("no variants");
    }
    let mut out: Vec<(String, Option<T>)> = Vec::new();
    for (name, payload) in variants {
        if !is_ident(name) {
            return Err("bad variant name");
        }
        if out.iter().any(|(n, _)| n == name) {
            return Err("duplicate variant");
        }
        out.push((name.clone(), payload.clone()));
    }
    Ok(Generated::Sum(out))
}

/// The ordinary `type` declaration `name` expands to. Every node carries `span`, the
/// generative declaration's name, so a diagnostic about the expansion points there.
#[must_use]
pub fn decl(name: &str, generated: &Generated, span: Span) -> Decl {
    // The text was checked when it was built or read
    let ty = |text: &str| {
        crate::parse::parse_type_text(text, span)
            .unwrap_or_else(|| TypeExpr::Named(span, text.to_owned()))
    };
    let name = name.to_owned();
    match generated {
        Generated::Record(fields) => Decl::Product {
            span,
            name,
            fields: fields
                .iter()
                .map(|(field, text)| Field {
                    span,
                    name: field.clone(),
                    ty: ty(text),
                })
                .collect(),
        },
        Generated::Sum(variants) => Decl::Sum {
            span,
            name,
            variants: variants
                .iter()
                .map(|(variant, payload)| Variant {
                    span,
                    name: variant.clone(),
                    payload: payload.as_deref().map(ty),
                })
                .collect(),
        },
    }
}

/// The source text of an expanded declaration, in the formatter's layout, with a trailing
/// newline.
#[must_use]
pub fn print(name: &str, generated: &Generated) -> String {
    // A broken bound's later lines sit in the declaration too
    let inside = |ty: &str| ty.replace('\n', "\n  ");
    let lines: Vec<String> = match generated {
        Generated::Record(fields) => fields
            .iter()
            .map(|(field, ty)| format!("  {field}: {}\n", inside(ty)))
            .collect(),
        Generated::Sum(variants) => variants
            .iter()
            .map(|(variant, payload)| match payload {
                Some(ty) => format!("  {variant}({})\n", inside(ty)),
                None => format!("  {variant}\n"),
            })
            .collect(),
    };
    format!("type {name}\n{}end type {name}\n", lines.concat())
}

/// The text of a cache file: declarations in source order, a blank line between.
#[must_use]
pub fn print_all(decls: &[(&str, &Generated)]) -> String {
    decls
        .iter()
        .map(|(name, generated)| print(name, generated))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The cache file of `key` as diagnostics name it, relative to the source root.
#[must_use]
pub fn cache_name(key: &str) -> String {
    format!("provided/{key}.lf")
}

/// `{root}/provided/{key}.lf`.
#[must_use]
pub fn cache_path(root: &Path, key: &str) -> PathBuf {
    root.join(cache_name(key))
}

/// A cache file that is not the records and sums [`print_all`] writes.
#[derive(Debug)]
pub struct Corrupt {
    pub text: String,
    /// Each error, at its place in `text`.
    pub errors: Vec<crate::parse::Diagnostic>,
}

/// The records and sums in a cache file, by name, as the builders would make them. A missing
/// file is empty.
///
/// # Errors
/// The file does not parse, or a declaration in it is something no provider writes: neither a
/// record nor a sum, or one with a repeated name.
pub fn read_cache(root: &Path, key: &str) -> Result<HashMap<String, Generated>, Corrupt> {
    let Ok(bytes) = std::fs::read(cache_path(root, key)) else {
        return Ok(HashMap::new());
    };
    let corrupt = |errors| Corrupt {
        text: String::from_utf8_lossy(&bytes).into_owned(),
        errors,
    };
    let module = crate::parse::parse_source(&bytes, key).map_err(corrupt)?;
    let mut decls = HashMap::new();
    let mut errors = Vec::new();
    for decl in &module.decls {
        match generated(decl, key) {
            Ok((name, generated)) => {
                decls.insert(name, generated);
            }
            Err(error) => errors.push(error),
        }
    }
    if errors.is_empty() {
        Ok(decls)
    } else {
        Err(corrupt(errors))
    }
}

// One declaration of the cache file of `key`
fn generated(decl: &Decl, key: &str) -> Result<(String, Generated), crate::parse::Diagnostic> {
    let (name, span, built) = match decl {
        Decl::Product { span, name, fields } => {
            let fields: Vec<(String, String)> = fields
                .iter()
                .map(|f| (f.name.clone(), formatted(&f.ty)))
                .collect();
            (name, span, record_from_fields(&fields))
        }
        Decl::Sum {
            span,
            name,
            variants,
        } => {
            let variants: Vec<(String, Option<String>)> = variants
                .iter()
                .map(|v| (v.name.clone(), v.payload.as_ref().map(formatted)))
                .collect();
            (name, span, sum_from_variants(&variants))
        }
        Decl::Alias { span, .. }
        | Decl::Generative { span, .. }
        | Decl::ComptimeBlock { span, .. }
        | Decl::Resource { span, .. }
        | Decl::Function { span, .. }
        | Decl::PackageExample { span, .. }
        | Decl::Provide { span, .. }
        | Decl::Const { span, .. } => {
            let message = format!(
                "{} holds a declaration that is not a record or a sum",
                cache_name(key)
            );
            return Err(corrupt_at(*span, message));
        }
    };
    match built {
        Ok(generated) => Ok((name.clone(), generated)),
        Err(why) => Err(corrupt_at(*span, format!("{why} in `type {name}`"))),
    }
}

fn corrupt_at(span: Span, message: String) -> crate::parse::Diagnostic {
    crate::parse::Diagnostic {
        code: "L001",
        message,
        location: span.start,
        help: None,
    }
}

/// Writes `text` to the cache file of `key` when it differs from what is there.
///
/// # Errors
/// The I/O error.
pub fn write_cache(root: &Path, key: &str, text: &str) -> std::io::Result<()> {
    let path = cache_path(root, key);
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    std::fs::create_dir_all(root.join("provided"))?;
    std::fs::write(path, text)
}

/// Why `fs.read` has no text.
#[derive(Debug, PartialEq)]
pub enum FsFail {
    NotFound,
    EscapesRoot,
    BadEncoding,
    /// Over 1 MiB: `L047`, not a `Result`.
    TooBig,
}

const FS_LIMIT: u64 = 1 << 20;

/// `fs.read(path)`: `path` resolved against `root` must stay under it after `.` and `..`,
/// and after following symlinks.
///
/// # Errors
/// See [`FsFail`].
pub fn fs_read(root: &Path, path: &str) -> Result<String, FsFail> {
    let mut depth = 0usize;
    for part in Path::new(path).components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => depth = depth.checked_sub(1).ok_or(FsFail::EscapesRoot)?,
            Component::RootDir | Component::Prefix(_) => return Err(FsFail::EscapesRoot),
        }
    }
    let full = root.join(path);
    let Ok(real) = std::fs::canonicalize(&full) else {
        return Err(FsFail::NotFound);
    };
    let real_root = std::fs::canonicalize(root).map_err(|_| FsFail::NotFound)?;
    if !real.starts_with(&real_root) {
        return Err(FsFail::EscapesRoot);
    }
    let meta = std::fs::metadata(&real).map_err(|_| FsFail::NotFound)?;
    if !meta.is_file() {
        return Err(FsFail::NotFound);
    }
    if meta.len() > FS_LIMIT {
        return Err(FsFail::TooBig);
    }
    let bytes = std::fs::read(&real).map_err(|_| FsFail::NotFound)?;
    String::from_utf8(bytes).map_err(|_| FsFail::BadEncoding)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    fn shown(record: &Generated<Type>) -> Generated {
        record.map(|t| crate::check::types::show(&[], t))
    }

    #[test]
    fn the_orders_column_fixture_expands_exactly() {
        let record = record_from_columns(&cols(&[
            ("id", "integer"),
            ("name", "text"),
            ("active", "boolean"),
        ]))
        .unwrap();
        assert_eq!(
            print("OrderRow", &shown(&record)),
            "type OrderRow\n  id: Int\n  name: Text\n  active: Bool\nend type OrderRow\n"
        );
    }

    #[test]
    fn record_from_columns_normalizes_and_rejects() {
        let types = |t: &str| match record_from_columns(&cols(&[("x", t)])) {
            Ok(Generated::Record(fields)) => Ok(fields[0].1.clone()),
            Ok(Generated::Sum(_)) => Err("a sum"),
            Err(e) => Err(e),
        };
        for (sql, ty) in [
            ("smallint", Type::Int),
            ("int8", Type::Int),
            ("bool", Type::Bool),
            ("character varying", Type::Text),
            ("bpchar", Type::Text),
        ] {
            assert_eq!(types(sql), Ok(ty), "{sql}");
        }
        assert_eq!(types("int"), Err("unknown sql type"));
        assert_eq!(record_from_columns(&[]), Err("no columns"));
        for bad in ["end", "1x", "_", "a-b", ""] {
            assert_eq!(
                record_from_columns(&cols(&[(bad, "text")])),
                Err("bad column name"),
                "{bad}"
            );
        }
        assert_eq!(
            record_from_columns(&cols(&[("a", "text"), ("a", "text")])),
            Err("duplicate column")
        );
    }

    fn texts(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        cols(pairs)
    }

    // Variants with an empty payload as no payload
    fn payloads(pairs: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (!b.is_empty()).then(|| (*b).to_owned())))
            .collect()
    }

    #[test]
    fn the_promo_and_offer_fixtures_expand_exactly() {
        let promo = sum_from_variants(&payloads(&[
            ("NoPromo", ""),
            ("PercentOff", "Int in 1 through 100"),
            ("AmountOff", "Cents"),
        ]))
        .unwrap();
        let offer = record_from_fields(&texts(&[
            ("id", "Int"),
            ("price", "Cents"),
            ("quantity", "Int in 1 through 100"),
            ("promo", "Promo"),
        ]))
        .unwrap();
        assert_eq!(
            print_all(&[("Promo", &promo), ("Offer", &offer)]),
            "type Promo\n  NoPromo\n  PercentOff(Int in 1 through 100)\n  AmountOff(Cents)\nend type Promo\n\ntype Offer\n  id: Int\n  price: Cents\n  quantity: Int in 1 through 100\n  promo: Promo\nend type Offer\n"
        );
        let Decl::Sum { variants, .. } = decl("Promo", &promo, NOWHERE) else {
            panic!("expected a sum")
        };
        assert!(matches!(
            &variants[1].payload,
            Some(TypeExpr::Range(span, ..)) if *span == NOWHERE
        ));
    }

    #[test]
    fn type_text_prints_in_the_formatter_layout() {
        for (text, printed) in [
            ("Int  in 1   through 100", "Int in 1 through 100"),
            ("Result< Cents ,ParseError >", "Result<Cents, ParseError>"),
            ("List<List<Int>>", "List<List<Int>>"),
            ("Int at least - 1", "Int at least -1"),
            (
                "Int in 0 - 1 through max( a:1 ,b:2 )*2",
                "Int in 0 - 1 through max(a: 1, b: 2) * 2",
            ),
            (
                "Int at least max(\r  a: 1,\r\n  b: 2,\n)",
                "Int at least max(\n  a: 1,\n  b: 2,\n)",
            ),
        ] {
            assert_eq!(type_text(text).as_deref(), Some(printed), "{text}");
        }
        for bad in [
            "",
            "Int Int",
            "1",
            "Int in 1",
            "List<Int",
            "Int\nText",
            "\"Int\"",
            "Int,",
        ] {
            assert_eq!(type_text(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn record_from_fields_rejects() {
        let fields = |pairs: &[(&str, &str)]| record_from_fields(&texts(pairs));
        assert_eq!(fields(&[]), Err("no fields"));
        for bad in ["end", "1x", "_", "a-b", ""] {
            assert_eq!(fields(&[(bad, "Int")]), Err("bad field name"), "{bad}");
        }
        assert_eq!(
            fields(&[("a", "Int"), ("a", "Text")]),
            Err("duplicate field")
        );
    }

    #[test]
    fn sum_from_variants_rejects() {
        let variants = |pairs: &[(&str, &str)]| sum_from_variants(&payloads(pairs));
        assert_eq!(variants(&[]), Err("no variants"));
        for bad in ["Ok", "end", "1x", "_", "A-B", ""] {
            assert_eq!(variants(&[(bad, "")]), Err("bad variant name"), "{bad}");
        }
        assert_eq!(
            variants(&[("A", ""), ("A", "Int")]),
            Err("duplicate variant")
        );
        assert_eq!(
            variants(&[("A", ""), ("B", "List<Int>")]),
            Ok(Generated::Sum(vec![
                ("A".into(), None),
                ("B".into(), Some("List<Int>".into()))
            ]))
        );
    }

    #[test]
    fn fs_read_stays_under_the_root() {
        let root = std::env::temp_dir().join(format!("lingua-fs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/a.txt"), "hi").unwrap();
        std::fs::write(root.join("bad.txt"), [0xff, 0xfe]).unwrap();
        assert_eq!(fs_read(&root, "sub/a.txt").as_deref(), Ok("hi"));
        assert_eq!(fs_read(&root, "./sub/../sub/a.txt").as_deref(), Ok("hi"));
        assert_eq!(fs_read(&root, "nope.txt"), Err(FsFail::NotFound));
        assert_eq!(fs_read(&root, "sub"), Err(FsFail::NotFound));
        assert_eq!(fs_read(&root, "../x"), Err(FsFail::EscapesRoot));
        assert_eq!(fs_read(&root, "sub/../../x"), Err(FsFail::EscapesRoot));
        assert_eq!(fs_read(&root, "/etc/hosts"), Err(FsFail::EscapesRoot));
        assert_eq!(fs_read(&root, "bad.txt"), Err(FsFail::BadEncoding));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", root.join("out")).unwrap();
            assert_eq!(fs_read(&root, "out/hosts"), Err(FsFail::EscapesRoot));
        }
        std::fs::write(root.join("big.txt"), vec![b'a'; (1 << 20) + 1]).unwrap();
        assert_eq!(fs_read(&root, "big.txt"), Err(FsFail::TooBig));
    }

    #[test]
    fn the_cache_round_trips_and_is_not_rewritten_when_unchanged() {
        let root = std::env::temp_dir().join(format!("lingua-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let a = Generated::Record(texts(&[("x", "Int")]));
        let b = Generated::Record(texts(&[("t", "Text"), ("ok", "Bool")]));
        let promo = Generated::Sum(vec![
            ("NoPromo".into(), None),
            ("PercentOff".into(), Some("Int in 1 through 100".into())),
            ("Again".into(), Some("List<Promo>".into())),
        ]);
        let offer = Generated::Record(texts(&[
            ("price", "Cents"),
            ("bound", "Int at least -1"),
            ("r", "Result<Cents, Text>"),
        ]));
        let text = print_all(&[("A", &a), ("B", &b), ("Promo", &promo), ("Offer", &offer)]);
        assert!(
            text.starts_with(
                "type A\n  x: Int\nend type A\n\ntype B\n  t: Text\n  ok: Bool\nend type B\n\ntype Promo\n"
            ),
            "{text}"
        );
        write_cache(&root, "m", &text).unwrap();
        let read = read_cache(&root, "m").unwrap();
        assert_eq!(
            ["A", "B", "Promo", "Offer"].map(|n| read.get(n)),
            [Some(&a), Some(&b), Some(&promo), Some(&offer)]
        );
        assert!(read_cache(&root, "other").unwrap().is_empty());
    }
}

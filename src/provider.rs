//! Type providers (docs/lingua1.md, Type providers, Prelude): the `Type` values a generative
//! body or a `provide` builds, their expansion to real AST, the text of that AST, the
//! `{source_root}/provided/<module>.lf` cache, and `fs.read`.
//!
//! The checker owns the policy (`--offline`, `--refresh`); this module only builds, prints,
//! reads, and writes.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use crate::ast::{Decl, Field, Span, TypeExpr, Variant};
use crate::json::{self, Json};
use crate::lex::Location;
use crate::tir::Type;

/// A comptime `Type`: one record, one sum, or a module of those. A builder's field types and payloads are
/// resolved `TypeExpr`s; a cache entry's are type text in the formatter's layout, which is
/// also what the checker prints a resolved one as when it adopts the declaration.
#[derive(Debug, Clone, PartialEq)]
pub enum Generated<T = String> {
    /// Each field's name and type, in order.
    Record(Vec<(String, T)>),
    /// Each variant's name and payload type, in order.
    Sum(Vec<(String, Option<T>)>),
    /// Each schema's name and type, in order. A declaration is never one (`L073`).
    Module(Vec<(String, Generated<T>)>),
}

impl<T> Generated<T> {
    /// Every field type and payload, in order.
    #[must_use]
    pub fn types(&self) -> Vec<&T> {
        match self {
            Generated::Record(fields) => fields.iter().map(|(_, t)| t).collect(),
            Generated::Sum(variants) => variants.iter().filter_map(|(_, t)| t.as_ref()).collect(),
            Generated::Module(types) => types.iter().flat_map(|(_, g)| g.types()).collect(),
        }
    }

    /// The same declaration with each type mapped by `f`.
    #[must_use]
    pub fn map<U>(&self, f: &dyn Fn(&T) -> U) -> Generated<U> {
        match self {
            Generated::Record(fields) => {
                Generated::Record(fields.iter().map(|(n, t)| (n.clone(), f(t))).collect())
            }
            Generated::Sum(variants) => Generated::Sum(
                variants
                    .iter()
                    .map(|(n, t)| (n.clone(), t.as_ref().map(f)))
                    .collect(),
            ),
            Generated::Module(types) => {
                Generated::Module(types.iter().map(|(n, g)| (n.clone(), g.map(f))).collect())
            }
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

// Keys that describe a schema and constrain nothing; `x-` extensions are the same
const ANNOTATIONS: [&str; 8] = [
    "title",
    "description",
    "example",
    "examples",
    "default",
    "deprecated",
    "externalDocs",
    "$comment",
];

fn unsupported(at: &str, why: &str) -> String {
    format!("unsupported schema at {at}: {why}")
}

// An error for the first key of `schema` that is neither in `allowed` nor an annotation: a
// constraint the generated type would drop
fn only_keys(schema: &Json, allowed: &[&str], at: &str) -> Result<(), String> {
    let Json::Object(members) = schema else {
        return Err(unsupported(at, "it is not an object"));
    };
    let unknown = members
        .iter()
        .map(|(k, _)| k.as_str())
        .find(|k| !allowed.contains(k) && !ANNOTATIONS.contains(k) && !k.starts_with("x-"));
    unknown.map_or(Ok(()), |k| {
        let why = format!("the key `{}`", k.escape_debug());
        Err(unsupported(at, &why))
    })
}

/// `types_from_openapi`: the schemas under `components.schemas` of an `OpenAPI` 3 document as
/// a module, in key order, or the `fail` message, which says where. A `$ref` is the pending
/// name of the schema it points to, resolved where the type is generated.
///
/// # Errors
/// `"invalid JSON at ..."`, or the first schema outside the subset (docs/lingua1.md,
/// `OpenAPI` subset).
pub fn types_from_openapi(spec: &str) -> Result<Generated<Type>, String> {
    let spec = json::parse(spec).map_err(|e| format!("invalid JSON at {e}"))?;
    let Some(Json::Object(schemas)) = spec.get("components").and_then(|c| c.get("schemas")) else {
        return Err(unsupported("components.schemas", "it is not an object"));
    };
    if schemas.is_empty() {
        return Err("no schemas in components.schemas".to_owned());
    }
    // Every name is an `ident` before any message or type uses it
    let mut names = HashSet::new();
    for (name, _) in schemas {
        if !is_ident(name) {
            return Err(format!("bad schema name `{}`", name.escape_debug()));
        }
        if !names.insert(name.as_str()) {
            return Err(format!("duplicate schema {name}"));
        }
    }
    let types = schemas
        .iter()
        .map(|(name, schema)| Ok((name.clone(), openapi_schema(name, schema, &names)?)))
        .collect::<Result<_, String>>()?;
    Ok(Generated::Module(types))
}

// One named schema: an object as a record, or a string `enum` as a sum
fn openapi_schema(
    name: &str,
    schema: &Json,
    names: &HashSet<&str>,
) -> Result<Generated<Type>, String> {
    let located = |message: &str| format!("{message} in {name}");
    match schema.get("type").and_then(Json::as_str) {
        Some("object") => {
            let keys = ["type", "properties", "required", "additionalProperties"];
            only_keys(schema, &keys, name)?;
            // A record is closed, so `false` is what it already means
            if !matches!(
                schema.get("additionalProperties"),
                None | Some(Json::Bool(false))
            ) {
                return Err(unsupported(name, "`additionalProperties` is not `false`"));
            }
            let properties = match schema.get("properties") {
                None => &[][..],
                Some(Json::Object(properties)) => properties,
                Some(_) => return Err(unsupported(name, "`properties` is not an object")),
            };
            let required = strings(schema.get("required"))
                .ok_or_else(|| unsupported(name, "`required` is not a list of strings"))?;
            let known: HashSet<&str> = properties.iter().map(|(k, _)| k.as_str()).collect();
            if let Some(field) = required.iter().find(|f| !known.contains(*f)) {
                let why = format!("`required` names no property `{}`", field.escape_debug());
                return Err(unsupported(name, &why));
            }
            let mut fields = Vec::new();
            for (field, schema) in properties {
                if !is_ident(field) {
                    let message = format!("bad field name `{}`", field.escape_debug());
                    return Err(located(&message));
                }
                let at = format!("{name}.{field}");
                if !required.contains(field.as_str()) {
                    return Err(format!("optional property {at}"));
                }
                fields.push((field.clone(), openapi_type(&at, schema, names, 0)?));
            }
            record_from_fields(&fields).map_err(located)
        }
        Some("string") => {
            only_keys(schema, &["type", "enum"], name)?;
            let Some(Json::Array(values)) = schema.get("enum") else {
                return Err(unsupported(name, "a named string needs an `enum`"));
            };
            let variants = values
                .iter()
                .map(|v| Some((v.as_str()?.to_owned(), None)))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| unsupported(name, "`enum` is not a list of strings"))?;
            sum_from_variants(&variants).map_err(located)
        }
        _ => Err(unsupported(
            name,
            "a named schema is an `object`, or a `string` with an `enum`",
        )),
    }
}

// The strings of a list, none when it is absent; `None` when it is anything else
fn strings(json: Option<&Json>) -> Option<HashSet<&str>> {
    match json {
        None => Some(HashSet::new()),
        Some(Json::Array(items)) => items.iter().map(Json::as_str).collect(),
        Some(_) => None,
    }
}

// The type of the field at `at`, inside `depth` lists
fn openapi_type(
    at: &str,
    schema: &Json,
    names: &HashSet<&str>,
    depth: usize,
) -> Result<Type, String> {
    if let Some(target) = schema.get("$ref") {
        only_keys(schema, &["$ref"], at)?;
        return target
            .as_str()
            .and_then(|t| t.strip_prefix("#/components/schemas/"))
            .filter(|name| names.contains(name))
            .map(|name| Type::Pending(name.to_owned()))
            .ok_or_else(|| {
                let target = json::stringify(target);
                unsupported(
                    at,
                    &format!("`$ref` {target} is no schema of this document"),
                )
            });
    }
    match schema.get("type").and_then(Json::as_str) {
        Some("string") => {
            only_keys(schema, &["type", "format"], at)?;
            Ok(Type::Text)
        }
        Some("boolean") => {
            only_keys(schema, &["type"], at)?;
            Ok(Type::Bool)
        }
        Some("integer") => {
            only_keys(schema, &["type", "minimum", "maximum"], at)?;
            // The spelling, so `1.5`, `1e3`, and what `Int` cannot hold are not rounded
            let bound = |key: &str| match schema.get(key) {
                None => Ok(None),
                Some(Json::Number(n)) if n.parse::<i64>().is_ok() => Ok(n.parse().ok()),
                Some(_) => Err(unsupported(at, &format!("`{key}` is not an `Int` literal"))),
            };
            match (bound("minimum")?, bound("maximum")?) {
                (None, Some(_)) => Err(unsupported(at, "`maximum` needs a `minimum`")),
                // The least `Int` bounds nothing, and has no literal
                (None, None) | (Some(i64::MIN), None | Some(i64::MAX)) => Ok(Type::Int),
                (Some(i64::MIN), Some(_)) => {
                    Err(unsupported(at, "`minimum` is not an `Int` literal"))
                }
                (Some(lo), hi) => {
                    let hi = hi.unwrap_or(i64::MAX);
                    if lo > hi {
                        return Err(unsupported(at, "`minimum` is over `maximum`"));
                    }
                    Ok(Type::Bound { lo, hi })
                }
            }
        }
        Some("array") => {
            only_keys(schema, &["type", "items"], at)?;
            if depth == crate::parse::MAX_NESTING {
                return Err(unsupported(at, "its arrays nest too deep"));
            }
            let Some(items) = schema.get("items") else {
                return Err(unsupported(at, "an `array` needs `items`"));
            };
            Ok(match openapi_type(at, items, names, depth + 1)? {
                // A list of a pending type is pending, as its text
                Type::Pending(name) => Type::Pending(format!("List<{name}>")),
                item => Type::List(Box::new(item)),
            })
        }
        _ => Err(unsupported(
            at,
            "a field is a `string`, `integer`, `boolean`, `array`, or `$ref`",
        )),
    }
}

/// `schema`: the type `name` of a module, or the `fail` message.
///
/// # Errors
/// `"unknown schema"` for a missing name, or a `Type` that is not a module.
pub fn schema<T: Clone>(module: &Generated<T>, name: &str) -> Built<T> {
    match module {
        Generated::Module(types) => types
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, g)| g.clone()),
        Generated::Record(_) | Generated::Sum(_) => None,
    }
    .ok_or("unknown schema")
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
        Generated::Module(_) => unreachable!("`L073` rejects a module before it is declared"),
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
        // Its own declarations; the module itself has no name in source
        Generated::Module(types) => {
            return types
                .iter()
                .map(|(name, g)| print(name, g))
                .collect::<Vec<_>>()
                .join("\n");
        }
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
        record.map(&|t| crate::check::types::show(&[], t))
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
            Ok(_) => Err("not a record"),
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

    // A document of these schemas, each `"Name": {...}`
    fn openapi(schemas: &str) -> String {
        format!("{{\"openapi\": \"3.1.0\", \"components\": {{\"schemas\": {{{schemas}}}}}}}")
    }

    // The printed module, or the message
    fn converted(schemas: &str) -> Result<String, String> {
        types_from_openapi(&openapi(schemas)).map(|g| print("", &shown(&g)))
    }

    // The field `x` of `T` with this schema
    fn field(schema: &str) -> Result<String, String> {
        let t = format!(
            r#""T": {{"type": "object", "properties": {{"x": {schema}}}, "required": ["x"]}}"#
        );
        let text = converted(&format!(
            r#"{t}, "Color": {{"type": "string", "enum": ["Red"]}}"#
        ))?;
        let line = text.lines().nth(1).unwrap_or_default();
        Ok(line.trim_start_matches("  x: ").to_owned())
    }

    #[test]
    fn openapi_schemas_become_a_module_in_key_order() {
        assert_eq!(
            converted(
                r##"
                "Order": {
                  "type": "object", "title": "An order", "x-table": "orders",
                  "properties": {
                    "id": {"type": "string", "format": "uuid"},
                    "status": {"$ref": "#/components/schemas/Status", "description": "now"}
                  },
                  "required": ["status", "id"],
                  "additionalProperties": false
                },
                "Status": {"type": "string", "enum": ["Open", "Closed"]}
                "##
            )
            .as_deref(),
            Ok(
                "type Order\n  id: Text\n  status: Status\nend type Order\n\ntype Status\n  Open\n  Closed\nend type Status\n"
            )
        );
    }

    #[test]
    fn openapi_field_types() {
        for (schema, ty) in [
            (r#"{"type": "string"}"#, "Text"),
            (r#"{"type": "boolean"}"#, "Bool"),
            (r#"{"type": "integer"}"#, "Int"),
            (r#"{"type": "integer", "minimum": -1}"#, "Int at least -1"),
            (
                r#"{"type": "integer", "minimum": 1, "maximum": 100}"#,
                "Int in 1 through 100",
            ),
            (
                r#"{"type": "integer", "minimum": 0, "maximum": 9223372036854775807}"#,
                "Int at least 0",
            ),
            (
                r#"{"type": "integer", "minimum": -9223372036854775808}"#,
                "Int",
            ),
            (
                r#"{"type": "array", "items": {"type": "array", "items": {"type": "integer", "minimum": 0}}}"#,
                "List<List<Int at least 0>>",
            ),
            (
                r##"{"type": "array", "items": {"$ref": "#/components/schemas/Color"}}"##,
                "List<Color>",
            ),
        ] {
            assert_eq!(field(schema).as_deref(), Ok(ty), "{schema}");
        }
    }

    #[test]
    fn openapi_outside_the_subset_says_where() {
        for (schema, why) in [
            ("true", "a field is a"),
            ("{}", "a field is a"),
            (r#"{"type": "number"}"#, "a field is a"),
            (r#"{"type": ["string", "null"]}"#, "a field is a"),
            (r#"{"allOf": []}"#, "a field is a"),
            (r#"{"type": "object", "properties": {}}"#, "a field is a"),
            (r#"{"type": "string", "enum": ["A"]}"#, "the key `enum`"),
            (
                r#"{"type": "string", "nullable": true}"#,
                "the key `nullable`",
            ),
            (r#"{"type": "string", "a\nb": 1}"#, "the key `a\\nb`"),
            (
                r#"{"type": "integer", "format": "int32"}"#,
                "the key `format`",
            ),
            (
                r#"{"type": "integer", "minimum": 1.5}"#,
                "`minimum` is not an `Int` literal",
            ),
            (
                r#"{"type": "integer", "minimum": 0, "maximum": 1e3}"#,
                "`maximum` is not an `Int` literal",
            ),
            (
                r#"{"type": "integer", "minimum": 9223372036854775808}"#,
                "`minimum` is not an `Int` literal",
            ),
            (
                r#"{"type": "integer", "minimum": "1"}"#,
                "`minimum` is not an `Int` literal",
            ),
            (
                r#"{"type": "integer", "minimum": -9223372036854775808, "maximum": 1}"#,
                "`minimum` is not an `Int` literal",
            ),
            (r#"{"type": "integer", "maximum": 1}"#, "`maximum` needs a"),
            (
                r#"{"type": "integer", "minimum": 2, "maximum": 1}"#,
                "`minimum` is over `maximum`",
            ),
            (r#"{"type": "array"}"#, "an `array` needs `items`"),
            (
                r##"{"$ref": "#/components/schemas/Nope"}"##,
                "`$ref` \"#/components/schemas/Nope\" is no schema",
            ),
            (r#"{"$ref": "other.json#/Color"}"#, "`$ref` \"other.json"),
            (r#"{"$ref": 1}"#, "`$ref` 1 is no"),
        ] {
            let message = field(schema).unwrap_err();
            let expected = format!("unsupported schema at T.x: {why}");
            assert!(message.starts_with(&expected), "{schema}: {message}");
        }
        // A field's lists nest as deep as source can spell, and no deeper
        let lists = |n: usize| {
            let open = r#"{"type": "array", "items": "#.repeat(n);
            field(&format!("{open}{{\"type\": \"string\"}}{}", "}".repeat(n)))
        };
        let deepest = lists(crate::parse::MAX_NESTING).unwrap();
        assert_eq!(type_text(&deepest), Some(deepest));
        assert!(lists(crate::parse::MAX_NESTING + 1).is_err());
    }

    #[test]
    fn openapi_names_must_be_idents_and_unique() {
        let object = |properties: &str, required: &str| {
            format!(
                r#""T": {{"type": "object", "properties": {{{properties}}}, "required": {required}}}"#
            )
        };
        let int = r#"{"type": "integer"}"#;
        for (schemas, message) in [
            (String::new(), "no schemas in components.schemas"),
            (
                r#""A\nend type A": {"type": "string", "enum": ["B"]}"#.to_owned(),
                "bad schema name `A\\nend type A`",
            ),
            (
                r#""T": {"type": "string", "enum": ["B"]}, "T": {}"#.to_owned(),
                "duplicate schema T",
            ),
            (
                r#""T": {"type": "string", "enum": []}"#.to_owned(),
                "no variants in T",
            ),
            (
                r#""T": {"type": "string", "enum": ["in-progress"]}"#.to_owned(),
                "bad variant name in T",
            ),
            (
                r#""T": {"type": "string", "enum": ["A", "A"]}"#.to_owned(),
                "duplicate variant in T",
            ),
            (
                r#""T": {"type": "string", "enum": ["A", null]}"#.to_owned(),
                "unsupported schema at T: `enum` is not a list of strings",
            ),
            (
                r#""T": {"type": "string"}"#.to_owned(),
                "unsupported schema at T: a named string needs an `enum`",
            ),
            (
                r#""T": {"type": "integer"}"#.to_owned(),
                "unsupported schema at T: a named schema is an `object`, or a `string` with an `enum`",
            ),
            (r#""T": {"type": "object"}"#.to_owned(), "no fields in T"),
            (object("", "[]"), "no fields in T"),
            (
                object(&format!("\"x: Int\": {int}"), r#"["x: Int"]"#),
                "bad field name `x: Int` in T",
            ),
            (
                object(&format!("\"type\": {int}"), r#"["type"]"#),
                "bad field name `type` in T",
            ),
            (
                object(&format!("\"x\": {int}, \"x\": {int}"), r#"["x"]"#),
                "duplicate field in T",
            ),
            (
                object(&format!("\"x\": {int}"), "[]"),
                "optional property T.x",
            ),
            (
                object(&format!("\"x\": {int}"), r#"["x", "y"]"#),
                "unsupported schema at T: `required` names no property `y`",
            ),
            (
                object(&format!("\"x\": {int}"), "true"),
                "unsupported schema at T: `required` is not a list of strings",
            ),
            (
                r#""T": {"type": "object", "additionalProperties": true}"#.to_owned(),
                "unsupported schema at T: `additionalProperties` is not `false`",
            ),
        ] {
            assert_eq!(converted(&schemas), Err(message.to_owned()), "{schemas}");
        }
        for (spec, message) in [
            ("{", "invalid JSON at 1:2: expected a string key"),
            (
                "[]",
                "unsupported schema at components.schemas: it is not an object",
            ),
            (
                r#"{"components": {"schemas": []}}"#,
                "unsupported schema at components.schemas: it is not an object",
            ),
        ] {
            assert_eq!(types_from_openapi(spec), Err(message.to_owned()));
        }
    }

    #[test]
    fn schema_takes_one_type_of_a_module() {
        let a = Generated::Record(texts(&[("x", "Int")]));
        let module = Generated::Module(vec![("A".to_owned(), a.clone())]);
        assert_eq!(schema(&module, "A"), Ok(a.clone()));
        assert_eq!(schema(&module, "B"), Err("unknown schema"));
        assert_eq!(schema(&a, "A"), Err("unknown schema"));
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

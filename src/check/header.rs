//! `lingua header` (docs/runtime-resources.md, Host ABI): the C interface that a host adapter
//! for a user resource implements. Every C name is made here and used only by the adapter's
//! source; the link depends on the fingerprinted symbols alone.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::path::PathBuf;

use super::package::{Loaded, Options, Source, parse_module};
use super::{Checked, Diagnostic, Error, Package, finish, pack};
use crate::ast::{Decl, Span, print};
use crate::tir::{SymbolId, SymbolKind, Type, TypeKind, prelude};

const PREAMBLE: &str = "\
#include <stdint.h>

#ifndef LINGUA_HOST_ABI
#define LINGUA_HOST_ABI 1
typedef struct { const char *ptr; int64_t len; } lf_text; /* UTF-8, no NUL */
#endif
";

/// The keywords of C23 and C++20, and the lower-case macros that compilers and `errno.h` define.
#[rustfmt::skip]
const RESERVED: &[&str] = &[
    "_Alignas", "_Alignof", "_Atomic", "_BitInt", "_Bool", "_Complex", "_Decimal128",
    "_Decimal32", "_Decimal64", "_Generic", "_Imaginary", "_Noreturn", "_Static_assert",
    "_Thread_local", "alignas", "alignof", "and", "and_eq", "asm", "auto", "bitand", "bitor",
    "bool", "break", "case", "catch", "char", "char16_t", "char32_t", "char8_t", "class",
    "co_await", "co_return", "co_yield", "compl", "concept", "const", "const_cast", "consteval",
    "constexpr", "constinit", "continue", "decltype", "default", "delete", "do", "double",
    "dynamic_cast", "else", "enum", "errno", "explicit", "export", "extern", "false", "float",
    "for", "friend", "goto", "if", "inline", "int", "linux", "long", "mutable", "namespace",
    "new", "noexcept", "not", "not_eq", "nullptr", "operator", "or", "or_eq", "private",
    "protected", "public", "register", "reinterpret_cast", "requires", "restrict", "return",
    "short", "signed", "sizeof", "static", "static_assert", "static_cast", "struct", "switch",
    "template", "this", "thread_local", "throw", "true", "try", "typedef", "typeid", "typename",
    "typeof", "typeof_unqual", "union", "unix", "unsigned", "using", "virtual", "void",
    "volatile", "wchar_t", "while", "xor", "xor_eq",
];

/// `lingua header FILE`: checks `FILE` and prints the C header of each resource it declares.
///
/// # Errors
/// A usage error: not one file, or a file with no resource. Otherwise every diagnostic, or
/// `L081` for each operation whose signature has no finite layout.
pub fn header(paths: &[PathBuf], options: &Options) -> Result<String, Error> {
    let file = pack::one_file("header", paths)?;
    let package = Package::load(std::slice::from_ref(file), options, &parse_module)?;
    let checked = package.check().map_err(Error::Diagnostics)?;
    let loaded = &package.modules;
    let m = checked.requested.first().and_then(|key| loaded.index(key));
    let ops = m.map_or_else(Vec::new, |m| ops(&checked, loaded, m));
    let (Some(m), false) = (m, ops.is_empty()) else {
        return Err(Error::Usage(format!(
            "`{}` declares no resource, so no host adapter implements it; name a file with a `resource` declaration",
            file.display()
        )));
    };
    let source = &loaded.sources[m];
    let infinite: Vec<Diagnostic> = ops
        .iter()
        .filter_map(|op| op.infinite(&checked, source))
        .collect();
    if !infinite.is_empty() {
        return Err(Error::Diagnostics(finish(infinite)));
    }
    Ok(Names::new(&checked, &source.key, &ops).header(&source.path, &ops))
}

// One resource operation
pub(super) struct Op<'a> {
    pub id: SymbolId,
    pub span: Span,
    pub resource: &'a str,
    name: &'a str,
    /// `fn open_orders(customer: CustomerId) -> Page`, its bounds folded.
    signature: String,
    pub params: &'a [(String, Type)],
    ret: &'a Type,
    /// The nominal types the signature reaches, breadth first.
    reached: Vec<SymbolId>,
    /// The C function an adapter exports for it.
    pub symbol: String,
}

impl Op<'_> {
    /// `L081` when the signature has no finite layout.
    pub fn infinite(&self, checked: &Checked, source: &Source) -> Option<Diagnostic> {
        let mut reached = self.reached.iter();
        let id = reached.find(|id| contains_itself(checked, **id))?;
        let name = &checked.symbols[*id as usize].name;
        let summary = format!(
            "`{}.{}` has no finite layout: `{name}` contains itself",
            self.resource, self.name
        );
        let help = format!("hold the inner `{name}` in a `List` or in a variant of a sum");
        Some(
            Diagnostic::new("L081", summary, &source.path)
                .at(&source.text, self.span)
                .help(help),
        )
    }

    /// The return type as the signature spells it.
    pub fn returns(&self) -> &str {
        self.signature
            .rsplit_once(" -> ")
            .map_or("", |(_, ret)| ret)
    }
}

// The operations of module `m`'s resources, in source order
pub(super) fn ops<'a>(checked: &'a Checked, loaded: &'a Loaded, m: usize) -> Vec<Op<'a>> {
    let source = &loaded.sources[m];
    let Some(module) = source.module.as_deref() else {
        return Vec::new();
    };
    let find = |resource: &str| {
        checked.op_params.iter().find(|(id, _)| {
            let op = &checked.symbols[**id as usize];
            op.module == source.key
                && matches!(op.kind, SymbolKind::ResourceOp { resource: r }
                    if checked.symbols[r as usize].name == resource)
        })
    };
    module
        .decls
        .iter()
        .filter_map(|decl| {
            let Decl::Resource { span, name, op } = decl else {
                return None;
            };
            let (id, params) = find(name)?;
            let ret = &checked.symbols[*id as usize].ty;
            let text = print::decl(decl, &|_| None, &|span| {
                pack::folded(checked, m, module, span)
            })?;
            let signature = text.lines().nth(1)?.trim_start().to_owned();
            let reached = reached(checked, params, ret);
            let path = format!("{}.{name}.{}", source.key, op.name);
            let fingerprint = fingerprint(checked, loaded, &path, &signature, &reached);
            Some(Op {
                id: *id,
                span: *span,
                resource: name,
                name: &op.name,
                symbol: format!("lingua_{}_{name}_{}_{fingerprint}", source.key, op.name),
                signature,
                params,
                ret,
                reached,
            })
        })
        .collect()
}

// Each nominal type the signature reaches, once, breadth first. A `List` or a `Result` is not
// a step of its own: its element types are at its place.
fn reached(checked: &Checked, params: &[(String, Type)], ret: &Type) -> Vec<SymbolId> {
    fn named(checked: &Checked, ty: &Type, out: &mut VecDeque<SymbolId>) {
        match ty {
            Type::Nominal(id) => out.push_back(*id),
            _ => {
                for (_, t) in parts(checked, ty) {
                    named(checked, &t, out);
                }
            }
        }
    }
    let mut queue = VecDeque::new();
    for ty in params.iter().map(|(_, ty)| ty).chain([ret]) {
        named(checked, ty, &mut queue);
    }
    let mut out = Vec::new();
    while let Some(id) = queue.pop_front() {
        if !out.contains(&id) {
            out.push(id);
            for (_, t) in parts(checked, &Type::Nominal(id)) {
                named(checked, &t, &mut queue);
            }
        }
    }
    out
}

// The 64-bit FNV-1a hash of the text docs/runtime-resources.md (Host ABI, Fingerprint) lists
fn fingerprint(
    checked: &Checked,
    loaded: &Loaded,
    path: &str,
    signature: &str,
    reached: &[SymbolId],
) -> String {
    let mut text = format!("lingua host-abi 1\n{path}\n{signature}\n");
    for id in reached.iter().filter(|id| **id >= prelude::END) {
        let symbol = &checked.symbols[*id as usize];
        let decl = loaded.index(&symbol.module).and_then(|m| {
            let module = loaded.sources[m].module.as_deref()?;
            pack::type_decl(checked, m, module, &symbol.name)
        });
        let _ = write!(
            text,
            "from \"{}\"\n{}",
            symbol.module,
            decl.expect("a checked type is declared in its module")
        );
    }
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

#[derive(Clone, Copy, PartialEq)]
enum Held {
    Inline,
    Pointer,
}

// The types in `ty`'s C struct, in order, and how it holds each
fn parts(checked: &Checked, ty: &Type) -> Vec<(Held, Type)> {
    match ty {
        Type::List(t) => vec![(Held::Pointer, shape(t))],
        Type::Result(t, e) => vec![(Held::Pointer, shape(t)), (Held::Pointer, shape(e))],
        Type::Nominal(id) => match &checked.symbols[*id as usize].kind {
            SymbolKind::Type(TypeKind::Newtype { base, .. }) => vec![(Held::Inline, shape(base))],
            SymbolKind::Type(TypeKind::Sum) => variants(checked, *id)
                .into_iter()
                .filter_map(|(_, payload)| Some((Held::Pointer, shape(&payload?))))
                .collect(),
            _ => fields(checked, *id)
                .iter()
                .map(|(_, t)| (Held::Inline, shape(t)))
                .collect(),
        },
        _ => Vec::new(),
    }
}

// `ty` without its bounds, which C does not see: types of one shape are one C type
fn shape(ty: &Type) -> Type {
    match ty {
        Type::Bound { .. } => Type::Int,
        Type::List(t) => Type::List(Box::new(shape(t))),
        Type::Result(t, e) => Type::Result(Box::new(shape(t)), Box::new(shape(e))),
        ty => ty.clone(),
    }
}

fn fields(checked: &Checked, product: SymbolId) -> &[(String, Type)] {
    checked.fields.get(&product).map_or(&[], Vec::as_slice)
}

// A sum's variants in declaration order, which is tag order
fn variants(checked: &Checked, sum: SymbolId) -> Vec<(&str, Option<Type>)> {
    let mut out: Vec<(u32, &str, Option<Type>)> = checked
        .symbols
        .iter()
        .filter_map(|s| match &s.kind {
            SymbolKind::Variant {
                parent,
                tag,
                payload,
            } if *parent == sum => Some((*tag, s.name.as_str(), payload.clone())),
            _ => None,
        })
        .collect();
    out.sort_by_key(|(tag, ..)| *tag);
    out.into_iter().map(|(_, name, p)| (name, p)).collect()
}

// Whether the C struct of `from` reaches the type `to`, through inline parts only or all
fn reaches(checked: &Checked, from: &Type, to: &Type, inline_only: bool) -> bool {
    let mut seen = HashSet::new();
    let mut stack = vec![from.clone()];
    while let Some(ty) = stack.pop() {
        for (held, part) in parts(checked, &ty) {
            if inline_only && held == Held::Pointer {
                continue;
            }
            if part == *to {
                return true;
            }
            if seen.insert(part.clone()) {
                stack.push(part);
            }
        }
    }
    false
}

fn contains_itself(checked: &Checked, id: SymbolId) -> bool {
    let ty = Type::Nominal(id);
    reaches(checked, &ty, &ty, true)
}

// `name`, or with a trailing underscore when C or C++ has a meaning for it
fn ident(name: &str) -> String {
    // `int64_t` and `INT64_MAX` belong to `stdint.h`
    let stdint = (name.starts_with("int") || name.starts_with("uint")) && name.ends_with("_t")
        || (name.starts_with("INT") || name.starts_with("UINT"))
            && ["_C", "_MAX", "_MIN"].iter().any(|s| name.ends_with(s));
    if stdint || RESERVED.contains(&name) {
        format!("{name}_")
    } else {
        name.to_owned()
    }
}

// Takes `name`, or the first free `name_2`, `name_3`, ... for which each of `endings` is free
fn claim(taken: &mut HashSet<String>, name: &str, endings: &[&str]) -> String {
    let name = ident(name);
    let free = |name: &String| {
        endings
            .iter()
            .all(|end| !taken.contains(&(name.clone() + end)))
    };
    let mut candidates = std::iter::once(name.clone()).chain((2..).map(|n| format!("{name}_{n}")));
    let found = candidates.find(free).unwrap_or(name);
    taken.extend(endings.iter().map(|end| found.clone() + end));
    found
}

// The C names of one struct's or union's members
fn members<'a>(first: &[&str], names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut taken = first.iter().map(|&n| n.to_owned()).collect();
    names.map(|n| claim(&mut taken, n, &[""])).collect()
}

// The C names of one header, and the order of its definitions
struct Names<'a> {
    checked: &'a Checked,
    module: &'a str,
    taken: HashSet<String>,
    // Each operation's short name, in the order of the operations
    ops: Vec<String>,
    types: HashMap<Type, String>,
    // Each sum's enum constants, in tag order
    tags: HashMap<SymbolId, Vec<String>>,
    // The types to define, each after the types it holds inline
    order: Vec<Type>,
    placed: HashSet<Type>,
    // Recursive types that a pointer names before their definition
    forward: Vec<Type>,
}

impl<'a> Names<'a> {
    // Operations take their names first, then the types that have one in the source, then the
    // enum constants, then lists and results, so what the author named changes least
    fn new(checked: &'a Checked, module: &'a str, ops: &[Op]) -> Self {
        let mut names = Self {
            checked,
            module,
            taken: ["lf_text", "LINGUA_HOST_ABI"].map(str::to_owned).into(),
            ops: Vec::new(),
            types: HashMap::new(),
            tags: HashMap::new(),
            order: Vec::new(),
            placed: HashSet::new(),
            forward: Vec::new(),
        };
        for op in ops {
            let name = format!("{module}_{}_{}", op.resource, op.name);
            let name = claim(&mut names.taken, &name, &["", "_release", "_in", "_out"]);
            names.ops.push(name);
        }
        let reached: Vec<SymbolId> = ops.iter().flat_map(|op| &op.reached).copied().collect();
        for id in &reached {
            let ty = Type::Nominal(*id);
            if !names.types.contains_key(&ty) {
                let name = format!("{module}_{}", checked.symbols[*id as usize].name);
                let name = claim(&mut names.taken, &name, &[""]);
                names.types.insert(ty, name);
            }
        }
        for id in reached {
            if !names.tags.contains_key(&id) {
                let ty = names.c_type(&Type::Nominal(id));
                let tags = variants(checked, id)
                    .into_iter()
                    .map(|(v, _)| claim(&mut names.taken, &format!("{ty}_{v}"), &[""]))
                    .collect();
                names.tags.insert(id, tags);
            }
        }
        for op in ops {
            for (_, ty) in op.params {
                names.place_all(&shape(ty));
            }
            match shape(op.ret) {
                // The `_out` struct is this result
                Type::Result(t, e) => {
                    names.place_all(&t);
                    names.place_all(&e);
                }
                ty => names.place_all(&ty),
            }
        }
        names
    }

    // The C type of a value of type `ty`. A list or a result takes its name on first use
    fn c_type(&mut self, ty: &Type) -> String {
        let ty = shape(ty);
        if let Some(name) = self.types.get(&ty) {
            return name.clone();
        }
        let spelled = match &ty {
            Type::Text => return "lf_text".into(),
            Type::List(t) => format!("List_{}", self.word(t)),
            Type::Result(t, e) => format!("Result_{}_{}", self.word(t), self.word(e)),
            _ => return "int64_t".into(),
        };
        let name = claim(
            &mut self.taken,
            &format!("{}_{spelled}", self.module),
            &[""],
        );
        self.types.insert(ty, name.clone());
        name
    }

    // `ty` inside the name of a list or a result
    fn word(&mut self, ty: &Type) -> String {
        match ty {
            Type::Text => "Text".into(),
            Type::Bool => "Bool".into(),
            Type::Nothing => "Nothing".into(),
            Type::Nominal(_) | Type::List(_) | Type::Result(..) => {
                let name = self.c_type(ty);
                name[self.module.len() + 1..].to_owned()
            }
            _ => "Int".into(),
        }
    }

    fn place_all(&mut self, ty: &Type) {
        let mut next = self.forward.len();
        self.place(ty);
        while let Some(ty) = self.forward.get(next).cloned() {
            next += 1;
            self.place(&ty);
        }
    }

    // Puts `ty` in the order after what its definition needs. A pointer to a type that leads
    // back here needs only a forward declaration, so what is left has no cycle
    fn place(&mut self, ty: &Type) {
        let defined = matches!(ty, Type::Nominal(_) | Type::List(_) | Type::Result(..));
        if !defined || !self.placed.insert(ty.clone()) {
            return;
        }
        for (held, part) in parts(self.checked, ty) {
            if held == Held::Pointer && reaches(self.checked, &part, ty, false) {
                if !self.forward.contains(&part) {
                    self.forward.push(part);
                }
            } else {
                self.place(&part);
            }
        }
        self.order.push(ty.clone());
    }

    fn header(mut self, path: &str, ops: &[Op]) -> String {
        let mut out = format!(
            "/* lingua header {path} (host ABI 1). Generated; do not edit. */\n{PREAMBLE}\n"
        );
        let forward = std::mem::take(&mut self.forward);
        for ty in &forward {
            let name = self.c_type(ty);
            let _ = writeln!(out, "typedef struct {name} {name};");
        }
        if !forward.is_empty() {
            out.push('\n');
        }
        // One-line definitions stand together, and a blank line sets off the others
        let mut short = true;
        let order = std::mem::take(&mut self.order);
        for (i, ty) in order.iter().enumerate() {
            let name = self.c_type(ty);
            let text = self.definition(ty, &name, forward.contains(ty));
            let line = text.lines().count() == 1;
            if i > 0 && !(short && line) {
                out.push('\n');
            }
            out += &text;
            short = line;
        }
        if !order.is_empty() {
            out.push('\n');
        }
        let ops: Vec<String> = ops
            .iter()
            .enumerate()
            .map(|(i, op)| self.operation(op, i))
            .collect();
        out + &ops.join("\n")
    }

    fn definition(&mut self, ty: &Type, name: &str, recursive: bool) -> String {
        let Type::Nominal(id) = ty else {
            let (lines, short) = match ty {
                Type::Result(t, e) => (self.result(t, e), false),
                Type::List(t) => {
                    let element = self.c_type(t);
                    let lines = vec![format!("const {element} *ptr;"), "int64_t len;".into()];
                    (lines, true)
                }
                _ => (Vec::new(), true),
            };
            return structure(name, &lines, short, recursive);
        };
        let checked = self.checked;
        match &checked.symbols[*id as usize].kind {
            SymbolKind::Type(TypeKind::Newtype { base, .. }) => {
                let base = self.c_type(base);
                structure(name, &[format!("{base} value;")], true, recursive)
            }
            SymbolKind::Type(TypeKind::Sum) => {
                let variants = variants(checked, *id);
                let tags: Vec<String> = self.tags[id]
                    .iter()
                    .enumerate()
                    .map(|(tag, name)| format!("{name} = {tag}"))
                    .collect();
                let short = variants.iter().all(|(_, payload)| payload.is_none());
                let lines = ["int64_t tag;".to_owned(), self.union(&variants)];
                format!(
                    "enum {{ {} }};\n{}",
                    tags.join(", "),
                    structure(name, &lines, short, recursive)
                )
            }
            _ => self.record(name, fields(checked, *id), recursive),
        }
    }

    fn record(&mut self, name: &str, fields: &[(String, Type)], recursive: bool) -> String {
        let names = members(&[], fields.iter().map(|(n, _)| n.as_str()));
        let lines: Vec<String> = fields
            .iter()
            .zip(names)
            .map(|((_, ty), member)| format!("{} {member};", self.c_type(ty)))
            .collect();
        structure(name, &lines, lines.len() == 1, recursive)
    }

    fn result(&mut self, ok: &Type, err: &Type) -> Vec<String> {
        let variants = [("Ok", Some(ok.clone())), ("Err", Some(err.clone()))];
        vec![
            "int64_t tag; /* 0 Ok, 1 Err */".into(),
            self.union(&variants),
        ]
    }

    // A pointer per variant with a payload, and `none` when a variant has none
    fn union(&mut self, variants: &[(&str, Option<Type>)]) -> String {
        let payloads: Vec<(&str, &Type)> = variants
            .iter()
            .filter_map(|(name, payload)| Some((*name, payload.as_ref()?)))
            .collect();
        let none = payloads.len() < variants.len();
        let first: &[&str] = if none { &["none"] } else { &[] };
        let names = members(first, payloads.iter().map(|(n, _)| *n));
        let mut out = String::from("union { ");
        if none {
            out += "const void *none; ";
        }
        for ((_, ty), member) in payloads.iter().zip(names) {
            let _ = write!(out, "const {} *{member}; ", self.c_type(ty));
        }
        out + "} as;"
    }

    fn operation(&mut self, op: &Op, i: usize) -> String {
        let name = self.ops[i].clone();
        let symbol = &op.symbol;
        let mut out = format!("/* resource {}: {} */\n", op.resource, op.signature);
        let input = if op.params.is_empty() {
            "void".to_owned()
        } else {
            out += &self.record(&format!("{name}_in"), op.params, false);
            format!("{name}_in")
        };
        let output = match op.ret {
            Type::Result(t, e) => {
                let lines = self.result(t, e);
                structure(&format!("{name}_out"), &lines, false, false)
            }
            ty => format!("typedef {} {name}_out;\n", self.c_type(ty)),
        };
        out += &output;
        let indent = " ".repeat(name.len() + "void (".len());
        out + &format!(
            "
#define {name} {symbol}
#define {name}_release {symbol}_release
void {name}(const {input} *in,
{indent}{name}_out *out);
void {name}_release({name}_out *out);
"
        )
    }
}

// A struct definition; a recursive one completes its forward declaration
fn structure(name: &str, lines: &[String], short: bool, recursive: bool) -> String {
    let (open, close) = if recursive {
        (format!("struct {name} {{"), "};".to_owned())
    } else {
        ("typedef struct {".to_owned(), format!("}} {name};"))
    };
    if short {
        format!("{open} {} {close}\n", lines.join(" "))
    } else {
        format!("{open}\n  {}\n{close}\n", lines.join("\n  "))
    }
}

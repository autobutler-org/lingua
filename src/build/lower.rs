//! Lowering TIR to LIR (docs/build.md, Lowering TIR to LIR): one `LirFn` per function in the
//! runtime residue, plus `rt.entry`, the interned Text blocks, variant singletons, and fault
//! and exception sites with their reports rendered by `crate::report`.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::lir::{
    Abi, BinOp, BlockId, Children, ChkOp, CmpOp, FnBuilder, Inst, LirFn, LirProgram, REGISTER_ARGS,
    Report, ReportKind, RoData, Shape, ShapeId, Site, SiteId, VReg, singleton_block, text_block,
};
use super::prog::{Loc, SymName};
use super::runtime;
use super::{Error, Profile};
use crate::ast::{self, Span};
use crate::check::types;
use crate::report;
use crate::tir::{
    self, HostOp, Symbol, SymbolId, SymbolKind, TirArm, TirArmBody, TirBody, TirExpr, TirFn,
    TirKind, TirModule, TirPat, TirProgram, TirStmt, Type, TypeKind, prelude, self_update,
};

mod host;

type Lowered<T> = Result<T, Error>;

fn internal(what: &str) -> Error {
    Error::Internal(format!("internal error: {what}"))
}

/// The symbol name of a user function: `<module>.<name>`.
#[must_use]
pub fn function_symbol(symbol: &Symbol) -> String {
    format!("{}.{}", symbol.module, symbol.name)
}

// Per-program state
struct Lowerer<'a> {
    tir: &'a TirProgram,
    profile: Profile,
    abi: Abi,
    strings: Vec<String>,
    /// The bytes of each promoted compound literal, `const.<index>`. `Release` only.
    consts: Vec<Vec<u8>>,
    singletons: Vec<RoData>,
    sites: Vec<Site>,
    /// Each user function's parameter count, or its tail-call group's widest where the group
    /// must share one incoming area. The words past its own parameters are padding.
    widths: HashMap<SymbolId, u32>,
    /// `(caller, callee)` for each tail call of another user function.
    tails: Vec<(SymbolId, SymbolId)>,
    /// The heap types met so far, `Release` only, and the shape of each; `None` for a type
    /// whose values are never on the heap.
    shapes: Vec<Shape>,
    shape_ids: HashMap<Type, Option<ShapeId>>,
    /// `LirProgram.host`.
    host: Option<(u32, Span)>,
    /// `LirProgram.imports`.
    imports: Vec<SymName>,
    /// The stubs of resource operations and what they call, and the name of each, which is here
    /// before its function is.
    host_functions: Vec<LirFn>,
    converted: HashSet<SymName>,
}

impl<'a> Lowerer<'a> {
    fn symbol(&self, id: SymbolId) -> Lowered<&'a Symbol> {
        self.tir
            .symbols
            .get(id as usize)
            .ok_or_else(|| internal(&format!("unknown symbol {id}")))
    }

    fn site(&mut self, module: &TirModule, span: Option<Span>, reports: Vec<Report>) -> SiteId {
        let at = span.map_or_else(String::new, |span| {
            format!("{}:{}:{}", module.path, span.start.line, span.start.column)
        });
        self.sites.push(Site {
            at,
            reports,
            operands: Vec::new(),
        });
        SiteId::try_from(self.sites.len() - 1).unwrap_or(SiteId::MAX)
    }

    fn fault_site(&mut self, module: &TirModule, span: Span, codes: &[&'static str]) -> SiteId {
        let reports = codes
            .iter()
            .map(|code| Report {
                kind: ReportKind::Fault(code),
                text: report::fault(code, &module.path, &module.source, Some(span)),
            })
            .collect();
        self.site(module, Some(span), reports)
    }

    // The range the type of a value gives it. Lowering trusts the checker: a value of a bounded
    // type is always in bounds.
    fn range(&self, ty: &Type) -> Option<(i64, i64)> {
        types::range(&self.tir.symbols, ty).map(|r| (r.lo, r.hi))
    }

    // As `fault_site`, for arithmetic on `operands`
    fn arithmetic_site(
        &mut self,
        module: &TirModule,
        span: Span,
        codes: &[&'static str],
        operands: &[&TirExpr],
    ) -> SiteId {
        let ranges = operands
            .iter()
            .map(|e| types::exact_range(&self.tir.symbols, e).map(|r| (r.lo, r.hi)))
            .collect();
        let site = self.fault_site(module, span, codes);
        self.sites[site as usize].operands = Option::unwrap_or_default(ranges);
        site
    }

    fn intern(&mut self, text: &str) -> String {
        let index = self
            .strings
            .iter()
            .position(|s| s == text)
            .unwrap_or_else(|| {
                self.strings.push(text.to_owned());
                self.strings.len() - 1
            });
        format!("str.{index}")
    }

    // The rodata block of a list, record, or variant whose every word is an immediate, laid out
    // like the heap value. `None` leaves `expr` to be built on the heap: anything else in it
    // would be a pointer, which static data must not hold (docs/build.md, Linker), or computed.
    // Values are immutable, so equal blocks can be one.
    fn constant(&mut self, expr: &TirExpr) -> Lowered<Option<String>> {
        let immediate = |e: &TirExpr| match e.kind {
            TirKind::Int(n) => Some(n),
            TirKind::Bool(value) => Some(i64::from(value)),
            TirKind::Nothing => Some(0),
            _ => None,
        };
        let (header, words) = match &expr.kind {
            TirKind::List(elems) => (
                Some(i64::try_from(elems.len()).map_err(|_| internal("list too long"))?),
                elems.iter().map(immediate).collect(),
            ),
            TirKind::Record(_, fields) => (None, fields.iter().map(immediate).collect()),
            TirKind::Variant(variant, Some(payload)) => (
                Some(self.tag(*variant)?),
                immediate(payload).map(|word| vec![word]),
            ),
            _ => (None, None),
        };
        let words: Option<Vec<i64>> = words;
        let Some(words) = words else {
            return Ok(None);
        };
        let bytes: Vec<u8> = header
            .into_iter()
            .chain(words)
            .flat_map(i64::to_le_bytes)
            .collect();
        let index = self
            .consts
            .iter()
            .position(|block| *block == bytes)
            .unwrap_or_else(|| {
                self.consts.push(bytes);
                self.consts.len() - 1
            });
        Ok(Some(format!("const.{index}")))
    }

    // The singleton of a zero-payload variant. The runtime defines the ones it uses.
    fn singleton(&mut self, variant: SymbolId) -> Lowered<String> {
        let symbol = self.symbol(variant)?;
        let SymbolKind::Variant { parent, tag, .. } = symbol.kind else {
            return Err(internal(&format!("`{}` is not a variant", symbol.name)));
        };
        let name = format!(
            "var.{}.{}.{}",
            symbol.module,
            self.symbol(parent)?.name,
            symbol.name
        );
        let defined = |blocks: &[RoData]| blocks.iter().any(|block| block.name == name);
        if !defined(&self.singletons) && !defined(&runtime::rodata()) {
            self.singletons.push(singleton_block(&name, tag));
        }
        Ok(name)
    }

    fn tag(&self, variant: SymbolId) -> Lowered<i64> {
        match self.symbol(variant)?.kind {
            SymbolKind::Variant { tag, .. } => Ok(i64::from(tag)),
            _ => Err(internal(&format!("symbol {variant} is not a variant"))),
        }
    }

    fn base(&self, ty: &'a Type) -> &'a Type {
        match ty {
            Type::Nominal(id) => match self.tir.symbols.get(*id as usize).map(|s| &s.kind) {
                Some(SymbolKind::Type(TypeKind::Newtype { base, .. })) => self.base(base),
                _ => ty,
            },
            _ => ty,
        }
    }

    fn is_text(&self, ty: &'a Type) -> bool {
        *self.base(ty) == Type::Text
    }

    // The shape of `ty`'s heap blocks. `None` when its values are immediate words, or are all
    // singletons in rodata.
    fn shape(&mut self, ty: &Type) -> Option<ShapeId> {
        if self.profile == Profile::Debug {
            return None;
        }
        if let Some(id) = self.shape_ids.get(ty) {
            return *id;
        }
        let tir = self.tir;
        let nominal = match ty {
            Type::Text | Type::List(_) | Type::Result(..) => None,
            Type::Nominal(id) => {
                let symbol = tir.symbols.get(*id as usize)?;
                let SymbolKind::Type(kind) = &symbol.kind else {
                    return None;
                };
                let id = *id;
                let has_payload = |s: &Symbol| matches!(&s.kind, SymbolKind::Variant { parent, payload: Some(_), .. } if *parent == id);
                match kind {
                    TypeKind::Newtype { base, .. } => return self.shape(base),
                    TypeKind::Sum if !tir.symbols.iter().any(has_payload) => {
                        self.shape_ids.insert(ty.clone(), None);
                        return None;
                    }
                    TypeKind::Sum | TypeKind::Product => Some((id, kind)),
                }
            }
            _ => return None,
        };
        // Before its children, which may lead back here: a type can be recursive
        let id = ShapeId::try_from(self.shapes.len()).unwrap_or(ShapeId::MAX);
        self.shapes.push(Shape {
            name: self.type_name(ty),
            children: Children::Fields(Vec::new()),
        });
        self.shape_ids.insert(ty.clone(), Some(id));
        let children = match (ty, nominal) {
            (Type::List(elem), _) => match self.shape(elem) {
                Some(elem) => Children::Elems(elem),
                None => Children::Fields(Vec::new()),
            },
            (Type::Result(ok, err), _) => Children::Payload(
                [(0, self.shape(ok)), (1, self.shape(err))]
                    .into_iter()
                    .filter_map(|(tag, shape)| Some((tag, shape?)))
                    .collect(),
            ),
            (_, Some((of, TypeKind::Sum))) => Children::Payload(
                tir.symbols
                    .iter()
                    .filter_map(|symbol| match &symbol.kind {
                        SymbolKind::Variant {
                            parent,
                            tag,
                            payload: Some(payload),
                        } if *parent == of => Some((*tag, self.shape(payload)?)),
                        _ => None,
                    })
                    .collect(),
            ),
            (_, Some((of, _))) => Children::Fields(
                tir.symbols
                    .iter()
                    .filter_map(|symbol| match symbol.kind {
                        SymbolKind::Field { parent, index } if parent == of => {
                            Some((bytes_offset(index as usize).ok()?, self.shape(&symbol.ty)?))
                        }
                        _ => None,
                    })
                    .collect(),
            ),
            _ => Children::Fields(Vec::new()),
        };
        self.shapes[id as usize].children = children;
        Some(id)
    }

    fn type_name(&self, ty: &Type) -> String {
        match ty {
            Type::Nominal(id) => self.tir.symbols.get(*id as usize).map_or_else(
                || format!("type.{id}"),
                |symbol| format!("{}.{}", symbol.module, symbol.name),
            ),
            Type::List(elem) => format!("List<{}>", self.type_name(elem)),
            Type::Result(ok, err) => {
                format!("Result<{}, {}>", self.type_name(ok), self.type_name(err))
            }
            Type::Bound { lo, hi } => format!("Int[{lo}..{hi}]"),
            ty => format!("{ty:?}"),
        }
    }

    fn width(&self, id: SymbolId) -> Lowered<u32> {
        self.widths
            .get(&id)
            .copied()
            .ok_or_else(|| internal(&format!("symbol {id} is not a function in the link set")))
    }

    // Whether functions of these widths can tail call each other: the caller's incoming area
    // must fit both, and one that is all registers has no area
    fn joins(&self, a: u32, b: u32) -> bool {
        a == b || self.abi == Abi::Register && a.max(b) <= REGISTER_ARGS
    }
}

/// With fewer different variants or integers than this, a match tests its arms in order.
const MIN_SEARCH: usize = 5;

// The arms of a match that is a search
struct Cases<'a> {
    /// The arms for each tag or integer, in source order.
    by_key: BTreeMap<i64, Vec<&'a TirArm>>,
    /// The arm for everything else.
    default: Option<&'a TirArm>,
    /// Whether the keys are tags.
    variants: bool,
    /// What the key can be.
    range: (i64, i64),
}

// Per-function state
struct FnLowerer<'a, 'p> {
    program: &'p mut Lowerer<'a>,
    module: &'a TirModule,
    /// `module`'s index in the program.
    file: u32,
    b: FnBuilder,
    locals: HashMap<SymbolId, VReg>,
    /// The function being lowered, for tail calls.
    id: SymbolId,
    /// `LirFn.heap`.
    heap: BTreeMap<VReg, ShapeId>,
    /// `Debug` only: the lists with a self-update, and the capacity of each one bound so far,
    /// how many elements its buffer has room for. Zero means that the buffer may be shared.
    /// A `Release` block has a count instead, which is 1 when it is not.
    updated: HashSet<SymbolId>,
    capacities: HashMap<SymbolId, VReg>,
}

// The variables that `stmts` update in place
fn self_updated(stmts: &[TirStmt], out: &mut HashSet<SymbolId>) {
    for stmt in stmts {
        match stmt {
            TirStmt::Set(id, e) if self_update(*id, e).is_some() => {
                out.insert(*id);
            }
            TirStmt::If(_, then, otherwise, _) => {
                self_updated(then, out);
                self_updated(otherwise, out);
            }
            TirStmt::ForList(_, _, body)
            | TirStmt::ForRange(_, _, _, body)
            | TirStmt::WhileIs { body, .. } => self_updated(body, out),
            TirStmt::Match(_, arms) => {
                for arm in arms {
                    if let TirArmBody::Stmts(body) = &arm.body {
                        self_updated(body, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn bytes_offset(i: usize) -> Lowered<i32> {
    i32::try_from(8 * i).map_err(|_| internal("block offset out of range"))
}

fn loc(file: u32, span: Span) -> Loc {
    (file, u32::try_from(span.start.line).unwrap_or(u32::MAX))
}

impl<'a> FnLowerer<'a, '_> {
    // Runs `lower` with what it builds placed at `span`, except for the expressions and
    // statements inside it, which have their own
    fn at<T>(&mut self, span: Span, lower: impl FnOnce(&mut Self) -> Lowered<T>) -> Lowered<T> {
        let outer = self.b.at(loc(self.file, span));
        let value = lower(self)?;
        if let Some(outer) = outer {
            self.b.at(outer);
        }
        Ok(value)
    }

    fn local(&self, id: SymbolId) -> Lowered<VReg> {
        self.locals
            .get(&id)
            .copied()
            .ok_or_else(|| internal(&format!("unbound local {id}")))
    }

    fn bind(&mut self, id: SymbolId, value: VReg) {
        let v = self.copy(value);
        self.locals.insert(id, v);
    }

    // A new register holding `value`
    fn copy(&mut self, value: VReg) -> VReg {
        let v = self.b.fresh();
        self.b.mov(v, value);
        self.track_shape(v, self.heap.get(&value).copied());
        v
    }

    fn track(&mut self, v: VReg, ty: &Type) {
        let shape = self.program.shape(ty);
        self.track_shape(v, shape);
    }

    fn track_shape(&mut self, v: VReg, shape: Option<ShapeId>) {
        if let Some(shape) = shape {
            self.heap.insert(v, shape);
        }
    }

    fn children(&self, v: VReg) -> Option<&Children> {
        let shape = self.heap.get(&v)?;
        Some(&self.program.shapes[*shape as usize].children)
    }

    // The payload of the variant `tag` in `value`
    fn payload(&mut self, value: VReg, tag: i64) -> VReg {
        let shape = match self.children(value) {
            Some(Children::Payload(variants)) => variants
                .iter()
                .find_map(|&(of, shape)| (i64::from(of) == tag).then_some(shape)),
            _ => None,
        };
        let payload = self.b.load(value, 8);
        self.track_shape(payload, shape);
        payload
    }

    // The element at `off(at)`, which is in `list`
    fn item(&mut self, list: VReg, at: VReg, off: i32) -> VReg {
        let shape = match self.children(list) {
            Some(Children::Elems(shape)) => Some(*shape),
            _ => None,
        };
        let item = self.b.load(at, off);
        self.track_shape(item, shape);
        item
    }

    fn alloc_words(&mut self, words: usize) -> Lowered<VReg> {
        let size = self.b.konst(i64::from(bytes_offset(words)?));
        Ok(self.b.call("rt.alloc", &[size]))
    }

    // A block of `{len, elem...}` or `{field...}` from already-lowered words
    fn block_of(&mut self, header: Option<usize>, words: &[VReg]) -> Lowered<VReg> {
        let skip = usize::from(header.is_some());
        let p = self.alloc_words(skip + words.len())?;
        if let Some(len) = header {
            let n = self.b.konst(i64::try_from(len).unwrap_or(i64::MAX));
            self.b.store(p, 0, n);
        }
        for (i, word) in words.iter().enumerate() {
            self.b.store(p, bytes_offset(skip + i)?, *word);
        }
        Ok(p)
    }

    // `list.elems[index]`, for an index already known to be in bounds
    fn elem(&mut self, list: VReg, index: VReg) -> VReg {
        let three = self.b.konst(3);
        let off = self.b.bin(BinOp::Shl, index, three);
        let at = self.b.bin(BinOp::Add, list, off);
        self.item(list, at, 8)
    }

    fn exprs(&mut self, exprs: &'a [TirExpr]) -> Lowered<Vec<VReg>> {
        exprs.iter().map(|e| self.expr(e)).collect()
    }

    fn chk(&mut self, op: ChkOp, span: Span, a: &'a TirExpr, b: &'a TirExpr) -> Lowered<VReg> {
        let (x, y) = (self.expr(a)?, self.expr(b)?);
        // `/` and `%` have no unchecked form here; `opt::range` drops their checks
        let unchecked = match op {
            ChkOp::Add => Some((ast::BinOp::Add, BinOp::Add)),
            ChkOp::Sub => Some((ast::BinOp::Sub, BinOp::Sub)),
            ChkOp::Mul => Some((ast::BinOp::Mul, BinOp::Mul)),
            _ => None,
        };
        let range = |e| types::exact_range(&self.program.tir.symbols, e);
        if let (Some((op, bin)), Some(a), Some(b)) = (unchecked, range(a), range(b))
            && types::never_overflows(op, a, b)
        {
            return Ok(self.b.bin(bin, x, y));
        }
        let codes: &[&'static str] = if matches!(op, ChkOp::Div | ChkOp::Rem) {
            &["L076", "L040"]
        } else {
            &["L040"]
        };
        let site = self
            .program
            .arithmetic_site(self.module, span, codes, &[a, b]);
        Ok(self.b.chk(op, x, y, site))
    }

    fn neg(&mut self, span: Span, a: &'a TirExpr) -> Lowered<VReg> {
        let v = self.expr(a)?;
        let site = self
            .program
            .arithmetic_site(self.module, span, &["L040"], &[a]);
        Ok(self.b.neg(v, site))
    }

    // `abs(a)`, whose value is `v`
    fn abs(&mut self, span: Span, a: &TirExpr, v: VReg) -> VReg {
        let range = types::exact_range(&self.program.tir.symbols, a).unwrap_or(types::FULL);
        if range.lo >= 0 {
            return v;
        }
        let site = (range.lo == i64::MIN).then(|| {
            self.program
                .arithmetic_site(self.module, span, &["L040"], &[a])
        });
        let zero = self.b.konst(0);
        let result = self.b.fresh();
        let natural = self.b.cmp(CmpOp::Ge, v, zero);
        self.b.if_else(
            natural,
            |b| b.mov(result, v),
            |b| {
                let negated = match site {
                    Some(site) => b.neg(v, site),
                    None => b.bin(BinOp::Sub, zero, v),
                };
                b.mov(result, negated);
            },
        );
        result
    }

    // Says that something else may hold the buffer of the list `id`
    fn share(&mut self, id: SymbolId) {
        if let Some(&capacity) = self.capacities.get(&id) {
            self.b.push(Inst::Const(capacity, 0));
        }
    }

    // The list in `length(list)` or `list[i]`, which reads one word of it and keeps nothing
    fn peek(&mut self, list: &'a TirExpr) -> Lowered<VReg> {
        match list.kind {
            TirKind::Local(id) => self.local(id),
            _ => self.expr(list),
        }
    }

    // `set var = append(var, item)`, `Debug` only: `Release` appends in place in `rt.append`
    fn append(&mut self, var: VReg, capacity: VReg, item: VReg) {
        let len = self.b.load(var, 0);
        // A capacity of 0 is always full
        let full = self.b.cmp(CmpOp::Le, capacity, len);
        self.b.if_(full, |b| {
            b.bin_into(capacity, BinOp::Add, len, len);
            let small = b.cmp_imm(CmpOp::Lt, capacity, 4);
            b.if_(small, |b| b.push(Inst::Const(capacity, 4)));
            let grown = b.call("rt.grow", &[var, capacity]);
            b.mov(var, grown);
        });
        self.set_elem(var, len, item);
        let one = self.b.konst(1);
        let longer = self.b.bin(BinOp::Add, len, one);
        self.b.store(var, 0, longer);
    }

    // `list.elems[index] = item`
    fn set_elem(&mut self, list: VReg, index: VReg, item: VReg) {
        let three = self.b.konst(3);
        let off = self.b.bin(BinOp::Shl, index, three);
        let at = self.b.bin(BinOp::Add, list, off);
        self.b.store(at, 8, item);
    }

    // `set var = put(var, index: index, item: item) or ...`, without the `Result`: `miss` is the
    // arm for an index out of range
    fn put(&mut self, id: SymbolId, index: VReg, item: VReg, miss: &'a TirArm) -> Lowered<()> {
        let var = self.local(id)?;
        let len = self.b.load(var, 0);
        // Unsigned, so a negative index is past every length
        let inside = self.b.cmp(CmpOp::ULt, index, len);
        let (ok, err, done) = (self.b.block(), self.b.block(), self.b.block());
        self.b.branch(inside, ok, err);
        self.b.switch(err);
        let payload = self.b.addr(runtime::OUT_OF_RANGE);
        if let TirPat::Variant(_, Some(inner)) = &miss.pat {
            // The checker's `or` binds the error or ignores it, so this never fails
            self.pattern(payload, inner, err)?;
        }
        self.arm_body(miss, None, done)?;
        self.b.switch(ok);
        if let Some(&capacity) = self.capacities.get(&id) {
            let shared = self.b.cmp_imm(CmpOp::Eq, capacity, 0);
            self.b.if_(shared, |b| {
                let copy = b.call("rt.grow", &[var, len]);
                b.mov(var, copy);
                b.mov(capacity, len);
            });
            self.set_elem(var, index, item);
        } else {
            let own = self.b.call("rt.own", &[var]);
            self.track_shape(own, self.heap.get(&var).copied());
            let replaced = self.b.call("rt.swap", &[own, index, item]);
            if let Some(&Children::Elems(shape)) = self.children(own) {
                self.track_shape(replaced, Some(shape));
            }
            self.b.mov(var, own);
        }
        self.b.jump(done);
        self.b.switch(done);
        Ok(())
    }

    // Lowers `set id = e` as an update in place, if it is one that needs its own code
    fn update(&mut self, id: SymbolId, e: &'a TirExpr) -> Lowered<bool> {
        let Some(update) = self_update(id, e) else {
            return Ok(false);
        };
        if self.program.profile == Profile::Release && update.index.is_none() {
            return Ok(false);
        }
        self.binds(update.binds)?;
        let index = match update.index {
            Some((index, miss)) => Some((self.expr(index)?, miss)),
            None => None,
        };
        let item = self.expr(update.item)?;
        self.at(update.call.span, |f| {
            if let Some((index, miss)) = index {
                return f.put(id, index, item, miss);
            }
            let capacity = f.capacities.get(&id).copied();
            let capacity = capacity.ok_or_else(|| internal("a list without a capacity"))?;
            let var = f.local(id)?;
            f.append(var, capacity, item);
            Ok(())
        })?;
        Ok(true)
    }

    fn call(&mut self, expr: &'a TirExpr, callee: SymbolId, args: &'a [TirExpr]) -> Lowered<VReg> {
        if let (prelude::LENGTH, [list]) = (callee, args) {
            let list = self.peek(list)?;
            return Ok(self.b.load(list, 0));
        }
        let values = self.exprs(args)?;
        let routine = match callee {
            prelude::TRIM => "rt.trim",
            prelude::LOWER => "rt.lower",
            prelude::JOIN => "rt.join",
            prelude::CONTAINS => "rt.contains",
            prelude::STARTS_WITH => "rt.starts_with",
            prelude::ENDS_WITH => "rt.ends_with",
            prelude::CHARS => "rt.chars",
            prelude::BYTES => "rt.bytes",
            prelude::SLICE => "rt.slice",
            prelude::REVERSE => "rt.reverse",
            prelude::APPEND => "rt.append",
            prelude::PUT => "rt.put",
            prelude::REPEAT => "rt.repeat",
            prelude::SPLIT | prelude::REPLACE => {
                let site = self.program.fault_site(self.module, expr.span, &["L046"]);
                let mut values = values;
                values.push(self.b.addr(&super::lir::site_symbol(site, 0)));
                let split = callee == prelude::SPLIT;
                let routine = if split { "rt.split" } else { "rt.replace" };
                return Ok(self.b.call(routine, &values));
            }
            prelude::MAX | prelude::MIN => {
                let (a, b) = (values[0], values[1]);
                let result = self.b.fresh();
                let op = if callee == prelude::MAX {
                    CmpOp::Ge
                } else {
                    CmpOp::Le
                };
                let first = self.b.cmp(op, a, b);
                self.b
                    .if_else(first, |f| f.mov(result, a), |f| f.mov(result, b));
                return Ok(result);
            }
            prelude::ABS => return Ok(self.abs(expr.span, &args[0], values[0])),
            _ => {
                let symbol = self.program.symbol(callee)?;
                if symbol.kind != SymbolKind::Function {
                    return Err(internal(&format!("call of non-function `{}`", symbol.name)));
                }
                let values = self.padded(callee, values)?;
                return Ok(self.b.call(&function_symbol(symbol), &values));
            }
        };
        Ok(self.b.call(routine, &values))
    }

    // `values` padded to `callee`'s width; the padding words are never read
    fn padded(&mut self, callee: SymbolId, mut values: Vec<VReg>) -> Lowered<Vec<VReg>> {
        let width = self.program.width(callee)? as usize;
        if values.len() < width {
            let pad = self.b.konst(0);
            values.resize(width, pad);
        }
        Ok(values)
    }

    fn cmp(&mut self, op: tir::CmpOp, a: &'a TirExpr, b: &'a TirExpr) -> Lowered<VReg> {
        let text = self.program.is_text(&a.ty);
        let (a, b) = (self.expr(a)?, self.expr(b)?);
        let op = match op {
            tir::CmpOp::Eq => CmpOp::Eq,
            tir::CmpOp::Ne => CmpOp::Ne,
            tir::CmpOp::Lt => CmpOp::Lt,
            tir::CmpOp::Le => CmpOp::Le,
            tir::CmpOp::Gt => CmpOp::Gt,
            tir::CmpOp::Ge => CmpOp::Ge,
        };
        if text {
            let equal = self.b.call("rt.text_eq", &[a, b]);
            Ok(self.b.cmp_imm(op, equal, 1))
        } else {
            Ok(self.b.cmp(op, a, b))
        }
    }

    fn expr(&mut self, expr: &'a TirExpr) -> Lowered<VReg> {
        if self.program.profile == Profile::Release
            && let Some(sym) = self.program.constant(expr)?
        {
            let v = self.b.addr(&sym);
            self.track(v, &expr.ty);
            return Ok(v);
        }
        let v = self.at(expr.span, |f| f.compute(expr))?;
        self.track(v, &expr.ty);
        Ok(v)
    }

    #[allow(clippy::too_many_lines)]
    fn compute(&mut self, expr: &'a TirExpr) -> Lowered<VReg> {
        Ok(match &expr.kind {
            TirKind::Int(n) => self.b.konst(*n),
            TirKind::Bool(value) => self.b.konst(i64::from(*value)),
            TirKind::Nothing => self.b.konst(0),
            TirKind::Text(text) => {
                let sym = self.program.intern(text);
                self.b.addr(&sym)
            }
            TirKind::Local(id) => {
                self.share(*id);
                self.local(*id)?
            }
            TirKind::List(elems) => {
                let values = self.exprs(elems)?;
                self.block_of(Some(values.len()), &values)?
            }
            TirKind::Record(_, fields) => {
                let values = self.exprs(fields)?;
                self.block_of(None, &values)?
            }
            TirKind::Variant(variant, None) => {
                let sym = self.program.singleton(*variant)?;
                self.b.addr(&sym)
            }
            TirKind::Variant(variant, Some(payload)) => {
                let tag = self.program.tag(*variant)?;
                let payload = self.expr(payload)?;
                let tag = self.b.konst(tag);
                self.block_of(None, &[tag, payload])?
            }
            TirKind::Call(callee, args) => self.call(expr, *callee, args)?,
            TirKind::Field(record, index) => {
                let record = self.expr(record)?;
                self.b.load(record, bytes_offset(*index as usize)?)
            }
            TirKind::Index {
                list,
                index,
                checked,
            } => {
                let (list, index) = (self.peek(list)?, self.expr(index)?);
                if *checked {
                    self.b.call("rt.list_index", &[list, index])
                } else {
                    self.elem(list, index)
                }
            }
            TirKind::Neg(a) => self.neg(expr.span, a)?,
            TirKind::Add(a, b) => self.chk(ChkOp::Add, expr.span, a, b)?,
            TirKind::Sub(a, b) => self.chk(ChkOp::Sub, expr.span, a, b)?,
            TirKind::Mul(a, b) => self.chk(ChkOp::Mul, expr.span, a, b)?,
            TirKind::Div(a, b) => self.chk(ChkOp::Div, expr.span, a, b)?,
            TirKind::Rem(a, b) => self.chk(ChkOp::Rem, expr.span, a, b)?,
            TirKind::Cmp(op, a, b) => self.cmp(*op, a, b)?,
            TirKind::Match(scrutinee, arms) => {
                let result = self.b.fresh();
                self.lower_match(expr.span, scrutinee, arms, Some(result))?;
                result
            }
            TirKind::Concat(parts) => self.concat(parts)?,
            TirKind::IntIn(source, lo, hi) => self.int_in(source, *lo, *hi)?,
            TirKind::IntAtLeast(source, lo) => self.int_in(source, *lo, i64::MAX)?,
            TirKind::ClockNow => self.b.call("rt.clock_now", &[]),
            TirKind::Log(text) => {
                let text = self.expr(text)?;
                self.b.call("rt.log", &[text])
            }
            TirKind::Let(binds, body) => {
                self.binds(binds)?;
                self.expr(body)?
            }
            TirKind::HostCall(op, args) => {
                let values = self.exprs(args)?;
                self.program.host.get_or_insert((self.file, expr.span));
                let routine = match op {
                    HostOp::StdioReadLine => "rt.stdin_line",
                    HostOp::StdioReadAll => "rt.stdin_all",
                    HostOp::StdioWriteStdout => "rt.stdout_write",
                    HostOp::FsReadText => "rt.fs_read",
                    HostOp::FsWriteText => "rt.fs_write",
                };
                self.b.call(routine, &values)
            }
            TirKind::ResourceCall(op, args) => {
                let mut values = self.exprs(args)?;
                self.program.host.get_or_insert((self.file, expr.span));
                let stub = self.program.host_stub(*op)?;
                let site = self.program.host_value_site(self.module, expr.span, *op);
                values.push(self.b.addr(&super::lir::site_symbol(site, 0)));
                self.b.call(&stub, &values)
            }
            TirKind::FsRead(_)
            | TirKind::CatalogColumns(_)
            | TirKind::TypeValue(_)
            | TirKind::TypeExpr(_)
            | TirKind::TypeList(_)
            | TirKind::TypeResult(..)
            | TirKind::Quote(..) => {
                return Err(internal(
                    "a comptime-only operation reached the runtime residue",
                ));
            }
        })
    }

    fn concat(&mut self, parts: &'a [TirExpr]) -> Lowered<VReg> {
        let mut texts = Vec::new();
        for part in parts {
            let value = self.expr(part)?;
            texts.push(if self.program.is_text(&part.ty) {
                value
            } else {
                let text = self.b.call("rt.int_to_text", &[value]);
                self.track(text, &Type::Text);
                text
            });
        }
        Ok(match (self.program.profile, texts.len()) {
            (Profile::Release, 2) => self.b.call("rt.text_concat2", &texts),
            (Profile::Release, 3) => self.b.call("rt.text_concat3", &texts),
            _ => {
                let list = self.block_of(Some(texts.len()), &texts)?;
                self.track(list, &Type::List(Box::new(Type::Text)));
                self.b.call("rt.text_concat", &[list])
            }
        })
    }

    fn binds(&mut self, binds: &'a [(SymbolId, TirExpr)]) -> Lowered<()> {
        for (id, e) in binds {
            let value = self.expr(e)?;
            self.bind(*id, value);
        }
        Ok(())
    }

    // `return e`. A returned call of a user function in this function's tail-call group reuses
    // the frame: the arguments are evaluated in order into temporaries and moved into the
    // first registers, the parameters, which the group shares (`Lowerer.widths`). A self call then restarts at the
    // entry block, after the prologue's stack check; any other call is `TailCall`, which tears
    // the frame down and enters the callee through its prologue. A `Let` is the checker's
    // source-order binding of the arguments.
    fn ret(&mut self, e: &'a TirExpr) -> Lowered<()> {
        match &e.kind {
            TirKind::Let(binds, body) => {
                self.binds(binds)?;
                self.ret(body)
            }
            TirKind::Call(callee, args) if self.program.widths.contains_key(callee) => {
                if *callee != self.id {
                    self.program.tails.push((self.id, *callee));
                }
                // Not one group yet; `lower` widens the group and lowers again
                let width = self.program.width(*callee)?;
                if !self.program.joins(width, self.program.width(self.id)?) {
                    return self.ret_value(e);
                }
                let temps: Vec<VReg> = self
                    .exprs(args)?
                    .into_iter()
                    .map(|value| self.copy(value))
                    .collect();
                for (param, temp) in (0..).zip(temps) {
                    self.b.mov(param, temp);
                }
                if *callee == self.id {
                    self.b.jump(0);
                } else {
                    let name = function_symbol(self.program.symbol(*callee)?);
                    self.b.tail_call(&name, width);
                }
                Ok(())
            }
            _ => self.ret_value(e),
        }
    }

    fn ret_value(&mut self, e: &'a TirExpr) -> Lowered<()> {
        let v = self.expr(e)?;
        self.b.ret(Some(v));
        Ok(())
    }

    fn int_in(&mut self, source: &'a TirExpr, lo: i64, hi: i64) -> Lowered<VReg> {
        let routine = if self.program.is_text(&source.ty) {
            "rt.int_in_text"
        } else {
            "rt.int_in_int"
        };
        let source = self.expr(source)?;
        let (lo, hi) = (self.b.konst(lo), self.b.konst(hi));
        Ok(self.b.call(routine, &[source, lo, hi]))
    }

    // Tests `value` against `pat`, binding as it goes; jumps to `fail` on a mismatch and
    // leaves the current block at the success path.
    fn pattern(&mut self, value: VReg, pat: &'a TirPat, fail: BlockId) -> Lowered<()> {
        let check = |f: &mut Self, cond: VReg| {
            let ok = f.b.block();
            f.b.branch(cond, ok, fail);
            f.b.switch(ok);
        };
        match pat {
            TirPat::Wild => {}
            TirPat::Bind(id) => self.bind(*id, value),
            TirPat::Variant(variant, inner) => {
                let tag = self.program.tag(*variant)?;
                let actual = self.b.load(value, 0);
                let cond = self.b.cmp_imm(CmpOp::Eq, actual, tag);
                check(self, cond);
                if let Some(inner) = inner {
                    let payload = self.payload(value, tag);
                    self.pattern(payload, inner, fail)?;
                }
            }
            TirPat::LitInt(n) => {
                let cond = self.b.cmp_imm(CmpOp::Eq, value, *n);
                check(self, cond);
            }
            TirPat::LitText(text) => {
                let sym = self.program.intern(text);
                let literal = self.b.addr(&sym);
                let cond = self.b.call("rt.text_eq", &[value, literal]);
                check(self, cond);
            }
            TirPat::List(elems) => {
                let len = self.b.load(value, 0);
                let cond = self
                    .b
                    .cmp_imm(CmpOp::Eq, len, i64::try_from(elems.len()).unwrap_or(-1));
                check(self, cond);
                for (i, elem) in elems.iter().enumerate() {
                    let item = self.item(value, value, bytes_offset(1 + i)?);
                    self.pattern(item, elem, fail)?;
                }
            }
        }
        Ok(())
    }

    // Arms in order; an expression arm writes `result` and joins. Falling off the last arm is
    // unreachable in a checked program and raises an internal site.
    fn lower_match(
        &mut self,
        span: Span,
        scrutinee: &'a TirExpr,
        arms: &'a [TirArm],
        result: Option<VReg>,
    ) -> Lowered<()> {
        let join = self.b.block();
        if let TirKind::Index {
            list,
            index,
            checked: true,
        } = &scrutinee.kind
            && self.program.profile == Profile::Release
            && arms.iter().all(|a| matches!(a.pat, TirPat::Variant(..)))
        {
            self.index_arms(list, index, arms, result, join)?;
        } else {
            let value = self.expr(scrutinee)?;
            let cases = self.cases(&scrutinee.ty, arms)?;
            if let Some(cases) = &cases {
                self.search_arms(value, cases, result, join)?;
            }
            for arm in cases.map_or(arms, |_| &[]) {
                let next = self.b.block();
                self.pattern(value, &arm.pat, next)?;
                self.arm_body(arm, result, join)?;
                self.b.switch(next);
            }
        }
        let text = format!(
            "internal error: no match arm matched at {}:{}:{}\n",
            self.module.path, span.start.line, span.start.column
        );
        let site = self.program.site(
            self.module,
            Some(span),
            vec![Report {
                kind: ReportKind::Internal,
                text,
            }],
        );
        self.b.raise(site);
        self.b.switch(join);
        Ok(())
    }

    // The arms grouped by the variant or integer they are for, when a release build should
    // search for the group instead of testing the arms in order
    fn cases(&self, ty: &'a Type, arms: &'a [TirArm]) -> Lowered<Option<Cases<'a>>> {
        let mut cases = Cases {
            by_key: BTreeMap::new(),
            default: None,
            variants: false,
            range: self.program.range(ty).unwrap_or((i64::MIN, i64::MAX)),
        };
        for arm in arms {
            let key = match &arm.pat {
                TirPat::Variant(variant, _) => {
                    cases.variants = true;
                    self.program.tag(*variant)?
                }
                TirPat::LitInt(n) => *n,
                // Nothing reaches the arms after it
                TirPat::Wild | TirPat::Bind(_) => {
                    cases.default = Some(arm);
                    break;
                }
                TirPat::LitText(_) | TirPat::List(_) => return Ok(None),
            };
            cases.by_key.entry(key).or_default().push(arm);
        }
        if let (true, Type::Nominal(id)) = (cases.variants, self.program.base(ty)) {
            let variants = self.program.tir.symbols.iter().filter(
                |symbol| matches!(symbol.kind, SymbolKind::Variant { parent, .. } if parent == *id),
            );
            cases.range = (0, i64::try_from(variants.count()).unwrap_or(i64::MAX) - 1);
        }
        let search = self.program.profile == Profile::Release && cases.by_key.len() >= MIN_SEARCH;
        Ok(search.then_some(cases))
    }

    // A binary search for `value`'s tag, or `value` itself, then the arms for it in source
    // order. Leaves the current block where no arm matched.
    fn search_arms(
        &mut self,
        value: VReg,
        cases: &Cases<'a>,
        result: Option<VReg>,
        join: BlockId,
    ) -> Lowered<()> {
        let key = if cases.variants {
            self.b.load(value, 0)
        } else {
            value
        };
        let blocks: Vec<(i64, BlockId)> = cases
            .by_key
            .keys()
            .map(|key| (*key, self.b.block()))
            .collect();
        let miss = self.b.block();
        self.search(key, cases.range, &blocks, miss);
        for ((key, block), arms) in blocks.into_iter().zip(cases.by_key.values()) {
            self.b.switch(block);
            for arm in arms {
                let next = self.b.block();
                if let TirPat::Variant(_, Some(inner)) = &arm.pat {
                    let payload = self.payload(value, key);
                    self.pattern(payload, inner, next)?;
                }
                self.arm_body(arm, result, join)?;
                self.b.switch(next);
            }
            self.b.jump(miss);
        }
        self.b.switch(miss);
        if let Some(arm) = cases.default {
            self.pattern(value, &arm.pat, miss)?;
            self.arm_body(arm, result, join)?;
        }
        Ok(())
    }

    // Branches to the block for `key`, which is in `lo ..= hi`, or to `miss`
    fn search(&mut self, key: VReg, (lo, hi): (i64, i64), of: &[(i64, BlockId)], miss: BlockId) {
        match *of {
            [] => self.b.jump(miss),
            [(only, block)] if lo == hi && only == lo => self.b.jump(block),
            [(only, block)] => {
                let equal = self.b.cmp_imm(CmpOp::Eq, key, only);
                self.b.branch(equal, block, miss);
            }
            _ => {
                let (low, high) = of.split_at(of.len() / 2);
                let first = high[0].0;
                let (below, above) = (self.b.block(), self.b.block());
                let less = self.b.cmp_imm(CmpOp::Lt, key, first);
                self.b.branch(less, below, above);
                self.b.switch(below);
                self.search(key, (lo, first - 1), low, miss);
                self.b.switch(above);
                self.search(key, (first, hi), high, miss);
            }
        }
    }

    fn arm_body(&mut self, arm: &'a TirArm, result: Option<VReg>, join: BlockId) -> Lowered<()> {
        match &arm.body {
            TirArmBody::Expr(e) => {
                let v = self.expr(e)?;
                if let Some(result) = result {
                    self.b.mov(result, v);
                }
            }
            TirArmBody::Stmts(stmts) => self.stmts(stmts)?,
        }
        self.b.jump(join);
        Ok(())
    }

    // The arms of a match on a checked index, without `rt.list_index`'s `Result` block: the
    // bounds test picks the `Ok` arms or the `Err` arms, and each group tests its payload
    // patterns in order. Leaves the current block where no arm matched.
    fn index_arms(
        &mut self,
        list: &'a TirExpr,
        index: &'a TirExpr,
        arms: &'a [TirArm],
        result: Option<VReg>,
        join: BlockId,
    ) -> Lowered<()> {
        let (list, index) = (self.expr(list)?, self.expr(index)?);
        let len = self.b.load(list, 0);
        // Unsigned, so a negative index is past every length
        let inside = self.b.cmp(CmpOp::ULt, index, len);
        let (ok, err, unmatched) = (self.b.block(), self.b.block(), self.b.block());
        self.b.branch(inside, ok, err);
        for (block, variant) in [(ok, prelude::OK), (err, prelude::ERR)] {
            self.b.switch(block);
            let payload = if variant == prelude::OK {
                self.elem(list, index)
            } else {
                self.b.addr(runtime::OUT_OF_RANGE)
            };
            for arm in arms {
                let TirPat::Variant(of, inner) = &arm.pat else {
                    return Err(internal("a fused index arm has no variant"));
                };
                if *of != variant {
                    continue;
                }
                let next = self.b.block();
                if let Some(inner) = inner {
                    self.pattern(payload, inner, next)?;
                }
                self.arm_body(arm, result, join)?;
                self.b.switch(next);
            }
            self.b.jump(unmatched);
        }
        self.b.switch(unmatched);
        Ok(())
    }

    fn exception(&mut self, message: &str, span: Span) {
        let text = report::exception(message, &self.module.path, &self.module.source, span);
        let site = self.program.site(
            self.module,
            Some(span),
            vec![Report {
                kind: ReportKind::Exception,
                text,
            }],
        );
        self.b.raise(site);
    }

    // `i` counts from `start` (moved in) while `i < end`; `body` sees `i` each iteration
    fn counted(
        &mut self,
        start: VReg,
        end: VReg,
        body: impl FnOnce(&mut Self, VReg) -> Lowered<()>,
    ) -> Lowered<()> {
        let i = self.b.fresh();
        self.b.mov(i, start);
        let (head, body_block, exit) = (self.b.block(), self.b.block(), self.b.block());
        self.b.jump(head);
        self.b.switch(head);
        let cond = self.b.cmp(CmpOp::Lt, i, end);
        self.b.branch(cond, body_block, exit);
        self.b.switch(body_block);
        body(self, i)?;
        if self.b.is_open() {
            // i < end <= INT_MAX, so i + 1 cannot overflow
            self.b.add_imm(i, 1);
            self.b.jump(head);
        }
        self.b.switch(exit);
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn stmt(&mut self, stmt: &'a TirStmt) -> Lowered<()> {
        match stmt {
            TirStmt::Let(id, e) => {
                let v = self.expr(e)?;
                self.bind(*id, v);
                if self.updated.contains(id) {
                    let capacity = self.b.konst(0);
                    self.capacities.insert(*id, capacity);
                }
            }
            TirStmt::Set(id, e) => {
                if self.update(*id, e)? {
                    return Ok(());
                }
                let v = self.expr(e)?;
                let var = self.local(*id)?;
                self.b.mov(var, v);
                self.share(*id);
            }
            TirStmt::Return(e) => self.ret(e)?,
            TirStmt::Assert {
                cond,
                message,
                span,
            } => {
                let cond = self.expr(cond)?;
                let (ok, fail) = (self.b.block(), self.b.block());
                self.b.branch(cond, ok, fail);
                self.b.switch(fail);
                self.exception(message, *span);
                self.b.switch(ok);
            }
            TirStmt::Fail { message, span } => self.exception(message, *span),
            TirStmt::If(cond, then, otherwise, _) => {
                let cond = self.expr(cond)?;
                let (then_block, else_block, join) =
                    (self.b.block(), self.b.block(), self.b.block());
                self.b.branch(cond, then_block, else_block);
                for (block, body) in [(then_block, then), (else_block, otherwise)] {
                    self.b.switch(block);
                    self.stmts(body)?;
                    self.b.jump(join);
                }
                self.b.switch(join);
            }
            TirStmt::ForList(id, list, body) => {
                // A copy: the list may be a `var` the body sets
                let list = self.expr(list)?;
                let list = self.copy(list);
                let len = self.b.load(list, 0);
                let zero = self.b.konst(0);
                self.counted(zero, len, |f, i| {
                    let item = f.elem(list, i);
                    f.locals.insert(*id, item);
                    f.stmts(body)
                })?;
            }
            TirStmt::ForRange(id, low, high, body) => {
                // Both bounds are evaluated once, on entry: copy `high` out of any `var`
                let (low, high) = (self.expr(low)?, self.expr(high)?);
                let end = self.b.fresh();
                self.b.mov(end, high);
                self.counted(low, end, |f, i| {
                    f.bind(*id, i);
                    f.stmts(body)
                })?;
            }
            TirStmt::WhileIs {
                scrutinee,
                variant,
                payload,
                body,
                ..
            } => {
                let tag = self.program.tag(*variant)?;
                let var = self.local(*scrutinee)?;
                let (head, body_block, exit) = (self.b.block(), self.b.block(), self.b.block());
                self.b.jump(head);
                self.b.switch(head);
                let actual = self.b.load(var, 0);
                let cond = self.b.cmp_imm(CmpOp::Eq, actual, tag);
                self.b.branch(cond, body_block, exit);
                self.b.switch(body_block);
                if let Some(id) = payload {
                    let value = self.payload(var, tag);
                    self.bind(*id, value);
                }
                self.stmts(body)?;
                self.b.jump(head);
                self.b.switch(exit);
            }
            TirStmt::Match(scrutinee, arms) => {
                self.lower_match(scrutinee.span, scrutinee, arms, None)?;
            }
            TirStmt::Expr(e) => {
                self.expr(e)?;
            }
        }
        Ok(())
    }

    // Statements after a diverging one are unreachable (L018) and are not lowered
    fn stmts(&mut self, stmts: &'a [TirStmt]) -> Lowered<()> {
        for stmt in stmts {
            if !self.b.is_open() {
                break;
            }
            self.at(stmt.span(), |f| f.stmt(stmt))?;
        }
        Ok(())
    }
}

fn lower_fn<'a>(
    program: &mut Lowerer<'a>,
    module: &'a TirModule,
    file: u32,
    function: &'a TirFn,
) -> Lowered<LirFn> {
    let symbol = program.symbol(function.id)?;
    let name = function_symbol(symbol);
    let stack = program.fault_site(module, function.span, &["L077"]);
    let params = function.params.len();
    let width = program.width(function.id)?;
    let param_ranges = function
        .params
        .iter()
        .map(|id| Ok(program.range(&program.symbol(*id)?.ty)))
        .collect::<Lowered<_>>()?;
    let mut b = FnBuilder::new(&name, width, Some(stack));
    if program.profile == Profile::Debug {
        b.track(loc(file, function.span));
    }
    if program.abi == Abi::Register {
        b.reserve(REGISTER_ARGS);
    }
    let mut lowerer = FnLowerer {
        program,
        module,
        file,
        b,
        locals: function.params.iter().copied().zip(0..).collect(),
        id: function.id,
        heap: BTreeMap::new(),
        updated: HashSet::new(),
        capacities: HashMap::new(),
    };
    if let (Profile::Debug, TirBody::Stmts(stmts)) = (lowerer.program.profile, &function.body) {
        self_updated(stmts, &mut lowerer.updated);
    }
    for (param, id) in (0..).zip(&function.params) {
        let ty = &lowerer.program.symbol(*id)?.ty;
        lowerer.track(param, ty);
    }
    match &function.body {
        TirBody::Primitive if name == "money.percent" && params == 3 => {
            let result = lowerer.b.call("rt.percent", &[0, 1, 2]);
            lowerer.b.ret(Some(result));
        }
        TirBody::Primitive => {
            return Err(internal(&format!("`{name}` is not an allowed primitive")));
        }
        TirBody::Stmts(stmts) => {
            lowerer.stmts(stmts)?;
            // Every path returns (L012); this only closes a `Nothing` body left open
            if lowerer.b.is_open() {
                let nothing = lowerer.b.konst(0);
                lowerer.b.ret(Some(nothing));
            }
        }
    }
    Ok(LirFn {
        heap: lowerer.heap,
        param_ranges,
        ..lowerer.b.finish()
    })
}

// rt.entry: `rt.host_init` if the program uses `stdio`, `fs`, or an adapter, `Process` if `main`
// takes it, `main` (padded to `width`), then exit with its integer, or 0 when it returns `Nothing`.
// `exit` is the shim: with an adapter, the one that flushes C stdio
fn entry(
    main: &str,
    takes_process: bool,
    exits: bool,
    width: u32,
    host: bool,
    exit: &str,
) -> LirFn {
    let mut b = FnBuilder::new("rt.entry", 0, None);
    if host {
        b.call_void("rt.host_init", &[]);
    }
    let mut args = if takes_process {
        vec![b.call("rt.process", &[])]
    } else {
        Vec::new()
    };
    if args.len() < width as usize {
        let pad = b.konst(0);
        args.resize(width as usize, pad);
    }
    let code = if exits {
        b.call(main, &args)
    } else {
        b.call_void(main, &args);
        b.konst(0)
    };
    b.call_void(exit, &[code]);
    b.ret(None);
    b.finish()
}

/// Lowers the runtime residue of `program`. Text literals are interned once per program, and
/// under [`Profile::Release`] so is each compound literal made only of immediates.
/// `Release` also fuses a matched checked index with its match and joins two or three text
/// parts without a list. `abi` decides which functions tail calls can join without padding.
///
/// # Errors
/// An internal error for TIR that cannot reach the backend: an unknown symbol, a
/// comptime-only node, or a primitive other than `money.percent`.
pub fn lower(program: &TirProgram, profile: Profile, abi: Abi) -> Lowered<LirProgram> {
    let own: HashMap<SymbolId, u32> = program
        .modules
        .iter()
        .flat_map(|module| &module.functions)
        .map(|function| {
            u32::try_from(function.params.len())
                .map(|params| (function.id, params))
                .map_err(|_| internal("too many params"))
        })
        .collect::<Lowered<_>>()?;
    let (lowered, tails) = lower_with(program, profile, abi, own.clone())?;
    let mut widths = group_widths(own.clone(), &tails);
    if abi == Abi::Register {
        for (id, width) in &mut widths {
            if *width <= REGISTER_ARGS {
                *width = own[id];
            }
        }
    }
    if widths == own {
        Ok(lowered)
    } else {
        Ok(lower_with(program, profile, abi, widths)?.0)
    }
}

// Functions joined by tail calls share one incoming area (docs/build.md, Tail calls): a tail
// call leaves the callee's arguments in this frame's parameter slots and its result in this
// function's result slot, so every member takes the group's widest parameter count and each
// caller reserves that much. Widening the narrow members is a fixpoint over the tail edges.
// `Abi::Register` leaves a group alone when its widest member has no argument on the stack.
// ponytail: any other group is as wide as its widest member, so a narrow function in a wide group
// pays padding at every call; per-edge sliding of the return address is the upgrade, and needs
// callers that do not assume `SP` survives a call.
fn group_widths(
    mut widths: HashMap<SymbolId, u32>,
    tails: &[(SymbolId, SymbolId)],
) -> HashMap<SymbolId, u32> {
    let mut changed = true;
    while changed {
        changed = false;
        for (caller, callee) in tails {
            let widest = widths[caller].max(widths[callee]);
            for id in [caller, callee] {
                if widths[id] != widest {
                    widths.insert(*id, widest);
                    changed = true;
                }
            }
        }
    }
    widths
}

// One lowering with the given widths, and the tail calls it found. A tail call across
// different widths lowers as a call, so a first pass with each function's own width is sound;
// `lower` runs a second pass only when a group needs widening.
fn lower_with(
    program: &TirProgram,
    profile: Profile,
    abi: Abi,
    widths: HashMap<SymbolId, u32>,
) -> Lowered<(LirProgram, Vec<(SymbolId, SymbolId)>)> {
    let mut lowerer = Lowerer {
        tir: program,
        profile,
        abi,
        strings: Vec::new(),
        consts: Vec::new(),
        singletons: Vec::new(),
        sites: Vec::new(),
        widths,
        tails: Vec::new(),
        shapes: Vec::new(),
        shape_ids: HashMap::new(),
        host: None,
        imports: Vec::new(),
        host_functions: Vec::new(),
        converted: HashSet::new(),
    };
    let mut functions = Vec::new();
    for (file, module) in (0..).zip(&program.modules) {
        for function in &module.functions {
            functions.push(lower_fn(&mut lowerer, module, file, function)?);
        }
    }
    functions.append(&mut lowerer.host_functions);
    let main = program
        .modules
        .iter()
        .flat_map(|module| &module.functions)
        .find(|function| function.id == program.main)
        .ok_or_else(|| internal("`main` is not in the link set"))?;
    let entry = entry(
        &function_symbol(lowerer.symbol(program.main)?),
        main.params.len() == 1,
        main.ret != Type::Nothing,
        lowerer.width(program.main)?,
        lowerer.host.is_some(),
        if lowerer.imports.is_empty() {
            "rt.sys_exit"
        } else {
            "rt.host_exit"
        },
    );
    let mut rodata: Vec<RoData> = lowerer
        .strings
        .iter()
        .enumerate()
        .map(|(index, text)| text_block(&format!("str.{index}"), text))
        .collect();
    rodata.extend(
        (0..)
            .zip(lowerer.consts)
            .map(|(index, bytes): (usize, _)| RoData {
                name: format!("const.{index}"),
                bytes,
            }),
    );
    rodata.append(&mut lowerer.singletons);
    for (id, site) in lowerer.sites.iter().enumerate() {
        for (index, report) in site.reports.iter().enumerate() {
            let id = SiteId::try_from(id).unwrap_or(SiteId::MAX);
            rodata.push(text_block(
                &super::lir::site_symbol(id, index),
                &report.text,
            ));
        }
    }
    Ok((
        LirProgram {
            functions,
            entry,
            rodata,
            sites: lowerer.sites,
            shapes: lowerer.shapes,
            host: lowerer.host,
            imports: lowerer.imports,
        },
        lowerer.tails,
    ))
}

#[cfg(test)]
#[path = "lower_tests.rs"]
mod tests;

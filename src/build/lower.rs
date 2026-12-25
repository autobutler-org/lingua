//! Lowering TIR to LIR (docs/build.md, Lowering TIR to LIR): one `LirFn` per function in the
//! runtime residue, plus `rt.entry`, the interned Text blocks, variant singletons, and fault
//! and exception sites with their reports rendered by `crate::report`.

use std::collections::HashMap;

use super::Profile;
use super::lir::{
    BinOp, BlockId, ChkOp, CmpOp, FnBuilder, LirFn, LirProgram, Report, ReportKind, RoData, Site,
    SiteId, VReg, singleton_block, text_block,
};
use super::prog::Loc;
use super::runtime;
use crate::ast::Span;
use crate::check::types;
use crate::report;
use crate::tir::{
    self, Symbol, SymbolId, SymbolKind, TirArm, TirArmBody, TirBody, TirExpr, TirFn, TirKind,
    TirModule, TirPat, TirProgram, TirStmt, Type, TypeKind, prelude,
};

type Lowered<T> = Result<T, String>;

fn internal(what: &str) -> String {
    format!("internal error: {what}")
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
    strings: Vec<String>,
    /// The bytes of each promoted compound literal, `const.<index>`. `Release` only.
    consts: Vec<Vec<u8>>,
    singletons: Vec<RoData>,
    sites: Vec<Site>,
    /// Each user function's incoming area: its parameter count, or its tail-call group's
    /// widest. The words past its own parameters are padding.
    widths: HashMap<SymbolId, u32>,
    /// `(caller, callee)` for each tail call of another user function.
    tails: Vec<(SymbolId, SymbolId)>,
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
        let ranges = operands.iter().map(|e| self.range(&e.ty)).collect();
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

    // The singleton of a zero-payload variant. The runtime defines the prelude's own.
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
        if symbol.module != "prelude" && !self.singletons.iter().any(|block| block.name == name) {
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

    // The value is the word itself, not a pointer to a block
    fn is_scalar(&self, ty: &'a Type) -> bool {
        matches!(
            self.base(ty),
            Type::Int | Type::Bool | Type::Nothing | Type::Bound { .. }
        )
    }

    fn width(&self, id: SymbolId) -> Lowered<u32> {
        self.widths
            .get(&id)
            .copied()
            .ok_or_else(|| internal(&format!("symbol {id} is not a function in the link set")))
    }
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
        let v = self.b.fresh();
        self.b.mov(v, value);
        self.locals.insert(id, v);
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
        self.b.load(at, 8)
    }

    fn exprs(&mut self, exprs: &'a [TirExpr]) -> Lowered<Vec<VReg>> {
        exprs.iter().map(|e| self.expr(e)).collect()
    }

    fn chk(&mut self, op: ChkOp, span: Span, a: &'a TirExpr, b: &'a TirExpr) -> Lowered<VReg> {
        let (x, y) = (self.expr(a)?, self.expr(b)?);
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

    fn call(&mut self, expr: &'a TirExpr, callee: SymbolId, args: &'a [TirExpr]) -> Lowered<VReg> {
        let values = self.exprs(args)?;
        let routine = match callee {
            prelude::TRIM => "rt.trim",
            prelude::LOWER => "rt.lower",
            prelude::JOIN => "rt.join",
            prelude::SPLIT => {
                let site = self.program.fault_site(self.module, expr.span, &["L046"]);
                let report = self.b.addr(&super::lir::site_symbol(site, 0));
                return Ok(self.b.call("rt.split", &[values[0], values[1], report]));
            }
            prelude::LENGTH => return Ok(self.b.load(values[0], 0)),
            prelude::MAX => {
                let (a, b) = (values[0], values[1]);
                let result = self.b.fresh();
                let ge = self.b.cmp(CmpOp::Ge, a, b);
                self.b
                    .if_else(ge, |f| f.mov(result, a), |f| f.mov(result, b));
                return Ok(result);
            }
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
            return Ok(self.b.addr(&sym));
        }
        self.at(expr.span, |f| f.compute(expr))
    }

    fn compute(&mut self, expr: &'a TirExpr) -> Lowered<VReg> {
        Ok(match &expr.kind {
            TirKind::Int(n) => self.b.konst(*n),
            TirKind::Bool(value) => self.b.konst(i64::from(*value)),
            TirKind::Nothing => self.b.konst(0),
            TirKind::Text(text) => {
                let sym = self.program.intern(text);
                self.b.addr(&sym)
            }
            TirKind::Local(id) => self.local(*id)?,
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
                let (list, index) = (self.expr(list)?, self.expr(index)?);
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
            TirKind::FsRead(_)
            | TirKind::CatalogColumns(_)
            | TirKind::TypeValue(_)
            | TirKind::TypeExpr(_)
            | TirKind::TypeList(_)
            | TirKind::TypeResult(..)
            | TirKind::Quote(..)
            | TirKind::ResourceCall(..) => {
                return Err(internal(
                    "a comptime-only or resource operation reached the runtime residue",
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
                self.b.call("rt.int_to_text", &[value])
            });
        }
        Ok(match (self.program.profile, texts.len()) {
            (Profile::Release, 2) => self.b.call("rt.text_concat2", &texts),
            (Profile::Release, 3) => self.b.call("rt.text_concat3", &texts),
            _ => {
                let list = self.block_of(Some(texts.len()), &texts)?;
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
    // parameters, which the group shares (`Lowerer.widths`). A self call then restarts at the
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
                if self.program.width(*callee)? != self.program.width(self.id)? {
                    return self.ret_value(e);
                }
                let temps: Vec<VReg> = self
                    .exprs(args)?
                    .into_iter()
                    .map(|value| {
                        let temp = self.b.fresh();
                        self.b.mov(temp, value);
                        temp
                    })
                    .collect();
                for (param, temp) in (0..).zip(temps) {
                    self.b.mov(param, temp);
                }
                if *callee == self.id {
                    self.b.jump(0);
                } else {
                    let name = function_symbol(self.program.symbol(*callee)?);
                    self.b.tail_call(&name);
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
                    let payload = self.b.load(value, 8);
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
                    let item = self.b.load(value, bytes_offset(1 + i)?);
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
            for arm in arms {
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
            }
            TirStmt::Set(id, e) => {
                let v = self.expr(e)?;
                let var = self.local(*id)?;
                self.b.mov(var, v);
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
            TirStmt::If(cond, then, otherwise) => {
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
                let list = {
                    let copy = self.b.fresh();
                    self.b.mov(copy, list);
                    copy
                };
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
                    let value = self.b.load(var, 8);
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
    let returns_scalar = program.is_scalar(&function.ret);
    let param_ranges = function
        .params
        .iter()
        .map(|id| Ok(program.range(&program.symbol(*id)?.ty)))
        .collect::<Lowered<_>>()?;
    let mut b = FnBuilder::new(&name, width, Some(stack));
    if program.profile == Profile::Debug {
        b.track(loc(file, function.span));
    }
    let mut lowerer = FnLowerer {
        program,
        module,
        file,
        b,
        locals: function.params.iter().copied().zip(0..).collect(),
        id: function.id,
    };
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
        returns_scalar,
        param_ranges,
        ..lowerer.b.finish()
    })
}

// rt.entry: `Process` if `main` takes it, `main` (padded to `width`), then exit 0
fn entry(main: &str, takes_process: bool, width: u32) -> LirFn {
    let mut b = FnBuilder::new("rt.entry", 0, None);
    let mut args = if takes_process {
        vec![b.call("rt.process", &[])]
    } else {
        Vec::new()
    };
    if args.len() < width as usize {
        let pad = b.konst(0);
        args.resize(width as usize, pad);
    }
    b.call_void(main, &args);
    let zero = b.konst(0);
    b.call_void("rt.sys_exit", &[zero]);
    b.ret(None);
    b.finish()
}

/// Lowers the runtime residue of `program`. Text literals are interned once per program, and
/// under [`Profile::Release`] so is each compound literal made only of immediates.
/// `Release` also fuses a matched checked index with its match and joins two or three text
/// parts without a list.
///
/// # Errors
/// An internal error for TIR that cannot reach the backend: an unknown symbol, a resource
/// or comptime-only node, or a primitive other than `money.percent`.
pub fn lower(program: &TirProgram, profile: Profile) -> Lowered<LirProgram> {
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
    let (lowered, tails) = lower_with(program, profile, own.clone())?;
    let widths = group_widths(own.clone(), &tails);
    if widths == own {
        Ok(lowered)
    } else {
        Ok(lower_with(program, profile, widths)?.0)
    }
}

// Functions joined by tail calls share one incoming area (docs/build.md, Tail calls): a tail
// call leaves the callee's arguments in this frame's parameter slots and its result in this
// function's result slot, so every member takes the group's widest parameter count and each
// caller reserves that much. Widening the narrow members is a fixpoint over the tail edges.
// ponytail: a group is as wide as its widest member, so a narrow function in a wide group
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
    widths: HashMap<SymbolId, u32>,
) -> Lowered<(LirProgram, Vec<(SymbolId, SymbolId)>)> {
    let mut lowerer = Lowerer {
        tir: program,
        profile,
        strings: Vec::new(),
        consts: Vec::new(),
        singletons: Vec::new(),
        sites: Vec::new(),
        widths,
        tails: Vec::new(),
    };
    let mut functions = Vec::new();
    for (file, module) in (0..).zip(&program.modules) {
        for function in &module.functions {
            functions.push(lower_fn(&mut lowerer, module, file, function)?);
        }
    }
    let main = program
        .modules
        .iter()
        .flat_map(|module| &module.functions)
        .find(|function| function.id == program.main)
        .ok_or_else(|| internal("`main` is not in the link set"))?;
    let entry = entry(
        &function_symbol(lowerer.symbol(program.main)?),
        main.params.len() == 1,
        lowerer.width(program.main)?,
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
        },
        lowerer.tails,
    ))
}

#[cfg(test)]
#[path = "lower_tests.rs"]
mod tests;

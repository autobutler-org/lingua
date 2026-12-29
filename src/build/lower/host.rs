//! Host stubs (docs/runtime-resources.md, Host ABI): for each user resource operation called, a
//! function `host.<module>.<resource>.<operation>` that builds the C structs of its arguments,
//! calls the adapter, validates and copies the result, and releases it. A struct type has a
//! function of its own for each direction, `host.in:<type>` and `host.out:<type>`, so a
//! recursive type is a recursive function. The `:` keeps those names apart from a stub's.
//!
//! In the C layout every field is a multiple of 8 bytes, a list or a text is `{ptr, len}`, a sum
//! is `{tag, ptr}`, a product is its fields inline, and a newtype is its base.

use super::{Error, Lowered, Lowerer, bytes_offset, internal};
use crate::ast::Span;
use crate::build::link::slot;
use crate::build::lir::{
    BinOp, CmpOp, FnBuilder, LirFn, Report, ReportKind, SiteId, VReg, site_symbol,
};
use crate::build::runtime::host::{checked_len, reject_if};
use crate::build::runtime::{elem_addr, for_each};
use crate::report;
use crate::tir::{SymbolId, SymbolKind, TirModule, Type, TypeKind};

/// A type in the C layout, without its newtypes.
enum Layout {
    /// One word, and the values it may have.
    Word(Option<(i64, i64)>),
    Text,
    List(Type),
    Product(Vec<Type>),
    /// Each variant in tag order: its symbol and its payload.
    Sum(Vec<(SymbolId, Option<Type>)>),
}

impl Layout {
    /// Whether it is more than one word, and so has functions of its own.
    fn is_struct(&self) -> bool {
        !matches!(self, Layout::Word(_))
    }
}

fn add_n(b: &mut FnBuilder, x: VReg, n: i32) -> VReg {
    let n = b.konst(n.into());
    b.bin(BinOp::Add, x, n)
}

impl Lowerer<'_> {
    /// The stub of the resource operation `op`, which takes its arguments and then the report of
    /// a bad result. Lowers it on the first call.
    pub(super) fn host_stub(&mut self, op: SymbolId) -> Lowered<String> {
        let tir = self.tir;
        let operation = tir
            .resources
            .iter()
            .find(|operation| operation.op == op)
            .ok_or_else(|| internal(&format!("symbol {op} is not a resource operation")))?;
        let symbol = self.symbol(op)?;
        let name = format!("host.{}.{}", operation.resource, symbol.name);
        if !self.converted.insert(name.clone()) {
            return Ok(name);
        }
        let (module, span) = operation.declared;
        let module = tir
            .modules
            .get(module)
            .ok_or_else(|| internal("a resource's module is not in the link set"))?;
        let stack = self.fault_site(module, span, &["L077"]);
        let release = operation.release();
        self.imports
            .extend([operation.symbol.clone(), release.clone()]);

        let params =
            u32::try_from(operation.params.len()).map_err(|_| internal("too many params"))?;
        let mut b = FnBuilder::new(&name, params + 1, Some(stack));
        let report = params;
        let input = if operation.params.is_empty() {
            b.konst(0)
        } else {
            let mut size = 0;
            for ty in &operation.params {
                size += self.c_size(ty)?;
            }
            let size = b.konst(size.into());
            let input = b.call("rt.host_scratch", &[size]);
            let mut off = 0;
            for (value, ty) in (0..).zip(&operation.params) {
                self.give(&mut b, value, input, off, ty, stack)?;
                off += self.c_size(ty)?;
            }
            input
        };
        let size = self.c_size(&symbol.ty)?;
        let bytes = b.konst(size.into());
        let output = b.call("rt.host_scratch", &[bytes]);
        let zero = b.konst(0);
        for off in (0..size).step_by(8) {
            b.store(output, off, zero);
        }
        let overflow = b.addr(&site_symbol(stack, 0));
        let call = |b: &mut FnBuilder, symbol: &str, x: VReg, y: VReg| {
            let slot = b.addr(&slot(symbol));
            b.call_void("rt.host_call", &[slot, x, y, overflow]);
        };
        call(&mut b, &operation.symbol, input, output);
        let result = self.take(&mut b, output, 0, &symbol.ty, report, stack)?;
        call(&mut b, &release, output, zero);
        b.call_void("rt.host_scratch_free", &[]);
        b.ret(Some(result));
        self.host_functions.push(b.finish());
        Ok(name)
    }

    /// The site of a value from an adapter that is not a `returns`, at the call at `span`.
    pub(super) fn host_value_site(
        &mut self,
        module: &TirModule,
        span: Span,
        op: SymbolId,
    ) -> SiteId {
        let operation = self.tir.resources.iter().find(|o| o.op == op);
        let returns = operation.map_or("", |operation| &operation.returns);
        let text = report::bad_host_value(returns, &module.path, &module.source, span);
        let kind = ReportKind::Fault("L080");
        self.site(module, Some(span), vec![Report { kind, text }])
    }

    fn layout(&self, ty: &Type) -> Lowered<Layout> {
        let symbols = &self.tir.symbols;
        Ok(match ty {
            Type::Int => Layout::Word(None),
            Type::Bound { lo, hi } => Layout::Word(Some((*lo, *hi))),
            Type::Bool => Layout::Word(Some((0, 1))),
            Type::Nothing => Layout::Word(Some((0, 0))),
            Type::Text => Layout::Text,
            Type::List(elem) => Layout::List((**elem).clone()),
            Type::Result(ok, err) => Layout::Sum(vec![
                (crate::tir::prelude::OK, Some((**ok).clone())),
                (crate::tir::prelude::ERR, Some((**err).clone())),
            ]),
            Type::Nominal(id) => match &self.symbol(*id)?.kind {
                SymbolKind::Type(TypeKind::Newtype { base, .. }) => match self.layout(base)? {
                    Layout::Word(range) => Layout::Word(self.range(ty).or(range)),
                    layout => layout,
                },
                SymbolKind::Type(TypeKind::Sum) => {
                    let mut variants: Vec<(u32, SymbolId, Option<Type>)> = (0..)
                        .zip(symbols)
                        .filter_map(|(variant, symbol)| match &symbol.kind {
                            SymbolKind::Variant {
                                parent,
                                tag,
                                payload,
                            } if parent == id => Some((*tag, variant, payload.clone())),
                            _ => None,
                        })
                        .collect();
                    variants.sort_by_key(|(tag, ..)| *tag);
                    Layout::Sum(variants.into_iter().map(|(_, v, p)| (v, p)).collect())
                }
                SymbolKind::Type(TypeKind::Product) => {
                    let mut fields: Vec<(u32, Type)> = symbols
                        .iter()
                        .filter_map(|symbol| match symbol.kind {
                            SymbolKind::Field { parent, index } if parent == *id => {
                                Some((index, symbol.ty.clone()))
                            }
                            _ => None,
                        })
                        .collect();
                    fields.sort_by_key(|(index, _)| *index);
                    Layout::Product(fields.into_iter().map(|(_, ty)| ty).collect())
                }
                _ => return Err(no_layout(self, ty)),
            },
            _ => return Err(no_layout(self, ty)),
        })
    }

    // The bytes of `ty`'s C struct. The link-set rules reject a type that contains itself (`L081`)
    fn c_size(&self, ty: &Type) -> Lowered<i32> {
        Ok(match self.layout(ty)? {
            Layout::Word(_) => 8,
            Layout::Text | Layout::List(_) | Layout::Sum(_) => 16,
            Layout::Product(fields) => {
                let mut size = 0;
                for ty in &fields {
                    size += self.c_size(ty)?;
                }
                size
            }
        })
    }

    // Writes the C form of `value` at `to + off`
    fn give(
        &mut self,
        b: &mut FnBuilder,
        value: VReg,
        to: VReg,
        off: i32,
        ty: &Type,
        stack: SiteId,
    ) -> Lowered<()> {
        let layout = self.layout(ty)?;
        if layout.is_struct() {
            let name = format!("host.in:{}", self.type_name(ty));
            if self.converted.insert(name.clone()) {
                let function = self.give_fn(&name, &layout, stack)?;
                self.host_functions.push(function);
            }
            let to = add_n(b, to, off);
            b.call_void(&name, &[value, to]);
        } else {
            b.store(to, off, value);
        }
        Ok(())
    }

    // host.in:<type>(value, to)
    fn give_fn(&mut self, name: &str, layout: &Layout, stack: SiteId) -> Lowered<LirFn> {
        let mut b = FnBuilder::new(name, 2, Some(stack));
        let (value, to) = (0, 1);
        match layout {
            Layout::Word(_) => return Err(internal("a word has no C struct")),
            Layout::Text => {
                let len = b.load(value, 0);
                let bytes = add_n(&mut b, value, 8);
                b.store(to, 0, bytes);
                b.store(to, 8, len);
            }
            Layout::List(elem) => {
                let len = b.load(value, 0);
                let size = b.konst(self.c_size(elem)?.into());
                let bytes = b.bin(BinOp::Mul, len, size);
                let items = b.call("rt.host_scratch", &[bytes]);
                b.store(to, 0, items);
                b.store(to, 8, len);
                let mut done = Ok(());
                for_each(&mut b, len, |b, i| {
                    let at = elem_addr(b, value, i);
                    let item = b.load(at, 0);
                    let off = b.bin(BinOp::Mul, i, size);
                    let to = b.bin(BinOp::Add, items, off);
                    done = self.give(b, item, to, 0, elem, stack);
                });
                done?;
            }
            Layout::Product(fields) => {
                let mut off = 0;
                for (i, ty) in fields.iter().enumerate() {
                    let field = b.load(value, bytes_offset(i)?);
                    self.give(&mut b, field, to, off, ty, stack)?;
                    off += self.c_size(ty)?;
                }
            }
            Layout::Sum(variants) => {
                let tag = b.load(value, 0);
                b.store(to, 0, tag);
                let zero = b.konst(0);
                b.store(to, 8, zero);
                for (i, (_, payload)) in (0..).zip(variants) {
                    let Some(ty) = payload else { continue };
                    let size = self.c_size(ty)?;
                    let this = b.cmp_imm(CmpOp::Eq, tag, i);
                    let mut done = Ok(());
                    b.if_(this, |b| {
                        let size = b.konst(size.into());
                        let held = b.call("rt.host_scratch", &[size]);
                        b.store(to, 8, held);
                        let payload = b.load(value, 8);
                        done = self.give(b, payload, held, 0, ty, stack);
                    });
                    done?;
                }
            }
        }
        b.ret(None);
        Ok(b.finish())
    }

    // The value of the C form at `from + off`, or `report` when it is not a `ty`
    fn take(
        &mut self,
        b: &mut FnBuilder,
        from: VReg,
        off: i32,
        ty: &Type,
        report: VReg,
        stack: SiteId,
    ) -> Lowered<VReg> {
        let layout = self.layout(ty)?;
        if let Layout::Word(range) = layout {
            let value = b.load(from, off);
            if let Some((lo, hi)) = range {
                if lo > i64::MIN {
                    let low = b.cmp_imm(CmpOp::Lt, value, lo);
                    reject_if(b, low, report);
                }
                if hi < i64::MAX {
                    let high = b.cmp_imm(CmpOp::Gt, value, hi);
                    reject_if(b, high, report);
                }
            }
            return Ok(value);
        }
        let name = if matches!(layout, Layout::Text) {
            "rt.host_text".to_owned()
        } else {
            let name = format!("host.out:{}", self.type_name(ty));
            if self.converted.insert(name.clone()) {
                let function = self.take_fn(&name, &layout, stack)?;
                self.host_functions.push(function);
            }
            name
        };
        let from = add_n(b, from, off);
        Ok(b.call(&name, &[from, report]))
    }

    // host.out:<type>(from, report) -> value
    fn take_fn(&mut self, name: &str, layout: &Layout, stack: SiteId) -> Lowered<LirFn> {
        let mut b = FnBuilder::new(name, 2, Some(stack));
        let (from, report) = (0, 1);
        match layout {
            Layout::Word(_) | Layout::Text => return Err(internal("no struct to validate")),
            Layout::List(elem) => {
                let size = b.konst(self.c_size(elem)?.into());
                let items = b.load(from, 0);
                let len = checked_len(&mut b, items, from, report);
                let three = b.konst(3);
                let bytes = b.bin(BinOp::Shl, len, three);
                let bytes = add_n(&mut b, bytes, 8);
                let list = b.call("rt.alloc", &[bytes]);
                b.store(list, 0, len);
                let mut done = Ok(());
                for_each(&mut b, len, |b, i| {
                    let off = b.bin(BinOp::Mul, i, size);
                    let from = b.bin(BinOp::Add, items, off);
                    done = self.take(b, from, 0, elem, report, stack).map(|item| {
                        let at = elem_addr(b, list, i);
                        b.store(at, 0, item);
                    });
                });
                done?;
                b.ret(Some(list));
            }
            Layout::Product(fields) => {
                let mut off = 0;
                let mut values = Vec::new();
                for ty in fields {
                    values.push(self.take(&mut b, from, off, ty, report, stack)?);
                    off += self.c_size(ty)?;
                }
                let bytes = b.konst(bytes_offset(values.len())?.into());
                let record = b.call("rt.alloc", &[bytes]);
                for (i, value) in values.into_iter().enumerate() {
                    b.store(record, bytes_offset(i)?, value);
                }
                b.ret(Some(record));
            }
            Layout::Sum(variants) => {
                let tag = b.load(from, 0);
                let zero = b.konst(0);
                for (i, (variant, payload)) in (0..).zip(variants) {
                    let this = b.cmp_imm(CmpOp::Eq, tag, i);
                    let Some(ty) = payload else {
                        let singleton = self.singleton(*variant)?;
                        b.if_(this, |b| {
                            let value = b.addr(&singleton);
                            b.ret(Some(value));
                        });
                        continue;
                    };
                    let mut done = Ok(());
                    b.if_(this, |b| {
                        let held = b.load(from, 8);
                        let null = b.cmp(CmpOp::Eq, held, zero);
                        reject_if(b, null, report);
                        done = self.take(b, held, 0, ty, report, stack).map(|payload| {
                            let size = b.konst(16);
                            let value = b.call("rt.alloc", &[size]);
                            b.store(value, 0, tag);
                            b.store(value, 8, payload);
                            b.ret(Some(value));
                        });
                    });
                    done?;
                }
                b.call_void("rt.die", &[report]);
                b.ret(Some(zero));
            }
        }
        Ok(b.finish())
    }
}

fn no_layout(lowerer: &Lowerer, ty: &Type) -> Error {
    internal(&format!("`{}` has no C layout", lowerer.type_name(ty)))
}

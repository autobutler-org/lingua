//! Macros (docs/lingua1.md, Macros, Compilation pipeline): a `quote` template checked in the
//! macro's scope, and a macro call spliced into the caller's body before the caller's check
//! goes on.
//!
//! Hygiene works on the template's names (see `crate::ast::quote`). When the macro is
//! checked, each free name in a quote resolves on the macro's scope stack and is qualified
//! with the macro's module, and each binder the quote introduces is marked. Each splice then
//! makes the marked binders fresh, so they neither clash with nor capture a caller local.
//! The caller's AST enters only through `unquote` and keeps its own names and spans; every
//! node from the template gets the call site's span.

use std::collections::HashSet;

use super::body::{FnCx, tx};
use super::decl::{Binding, Checker, Item};
use super::types::comptime_only;
use crate::ast::quote::{self, BINDER, HOLE, QUALIFIED, VisitMut};
use crate::ast::{Expr, QuoteBody, Span};
use crate::eval::{Root, Value};
use crate::lex::Location;
use crate::tir::{SymbolId, TirExpr, TirKind, TirStmt, Type};

/// A template span, which a splice replaces with the call site.
const NOWHERE: Span = Span {
    start: Location { line: 0, column: 0 },
    end: Location { line: 0, column: 0 },
};

/// A macro call and the tree that replaced it, for `lingua expand`.
#[derive(Debug)]
pub(super) struct Splice {
    pub module: usize,
    pub call: Expr,
    /// Any macro call inside it is spliced too.
    pub body: QuoteBody,
    /// What `module` must import for the names in `body` to mean there what they mean here;
    /// `None` if one cannot be imported.
    pub imports: Option<Vec<Import>>,
}

/// One name a [`Splice`] needs, the key of the module that declares it, and every name the
/// import binds: a sum brings its constructors.
#[derive(Debug)]
pub(super) struct Import {
    pub name: String,
    pub from: String,
    pub binds: Vec<String>,
}

// Marks the binders, resolves and qualifies the free names, numbers the `unquote` holes, and
// empties the spans
struct Prepare<'c, 'a> {
    checker: &'c mut Checker<'a>,
    cx: &'c FnCx,
    // The binders in scope: per quote, outermost first, its scopes, outermost first. A quote
    // in the template is one level deeper, and an `unquote` in that is back at this one.
    quotes: Vec<Vec<HashSet<String>>>,
    holes: Vec<Expr>,
    ok: bool,
}

impl Prepare<'_, '_> {
    // A name no binder in the quote has, on the macro's scope stack
    fn free(&mut self, name: &mut String, span: Span) {
        if name == "Ok" || name == "Err" {
            return;
        }
        let m = self.cx.m;
        match self.checker.resolve_name(self.cx, name) {
            Some(Binding::Local(_)) => {
                // The name is the macro's local, a comptime value. lingua1.md gives a value no
                // tree, and only `unquote` inserts one.
                let what = format!(
                    "a quoted name for the macro's local `{name}` (write `unquote({name})` for an `Expr`)"
                );
                self.checker.not_yet(m, span, &what);
                self.ok = false;
            }
            Some(Binding::Poison) => self.ok = false,
            // A prelude name means the same in every module, and a caller cannot shadow one
            Some(_) if !self.checker.mods[m].names.contains_key(name.as_str()) => {}
            Some(_) => {
                name.push(QUALIFIED);
                name.push_str(&m.to_string());
            }
            None => {
                self.checker.unknown(self.cx, span, name);
                self.ok = false;
            }
        }
    }
}

impl VisitMut for Prepare<'_, '_> {
    fn expr(&mut self, e: &mut Expr) -> bool {
        match e {
            Expr::Unquote(span, inner) if self.quotes.len() == 1 => {
                let hole = Expr::Name(*span, format!("{HOLE}{}", self.holes.len()));
                self.holes.push(std::mem::replace(inner.as_mut(), hole));
                true
            }
            Expr::Unquote(span, inner) => {
                let quote = self.quotes.pop();
                quote::expr_mut(self, inner);
                self.quotes.extend(quote);
                self.span(span);
                true
            }
            Expr::Quote(span, body) => {
                self.quotes.push(vec![HashSet::new()]);
                quote::body_mut(self, body);
                self.quotes.pop();
                self.span(span);
                true
            }
            _ => false,
        }
    }

    fn span(&mut self, span: &mut Span) {
        *span = NOWHERE;
    }

    fn stray_unquote(&mut self, span: Span) {
        self.checker.stray_type_unquote(self.cx.m, span);
        self.ok = false;
    }

    fn enter(&mut self) {
        if let Some(scopes) = self.quotes.last_mut() {
            scopes.push(HashSet::new());
        }
    }

    fn exit(&mut self) {
        if let Some(scopes) = self.quotes.last_mut() {
            scopes.pop();
        }
    }

    fn binder(&mut self, name: &mut String, span: Span, pattern: bool) {
        // A bare pattern ident that is a variant binds nothing
        if pattern
            && matches!(
                self.checker.lookup(self.cx.m, name),
                Some(Binding::Variant(_))
            )
        {
            self.free(name, span);
            return;
        }
        if let Some(scope) = self.quotes.last_mut().and_then(|s| s.last_mut()) {
            scope.insert(name.clone());
        }
        name.push(BINDER);
    }

    fn name(&mut self, name: &mut String, span: Span) {
        if self.quotes.iter().flatten().any(|s| s.contains(name)) {
            name.push(BINDER);
        } else {
            self.free(name, span);
        }
    }
}

impl Checker<'_> {
    /// `quote`, legal in a comptime context or an example: the template with each free name
    /// resolved now, on `cx`'s scope stack (`L011` if it is unknown), and the `unquote`
    /// operands checked as `Expr`s in `cx`.
    pub(super) fn quote(&mut self, cx: &mut FnCx, span: Span, body: &QuoteBody) -> Option<TirExpr> {
        if !cx.comptime && !cx.example {
            let summary = "`quote` builds an `Expr`, which only exists at compile time".into();
            let help = "quote in a function that returns `Expr`, or in an example".into();
            self.report_help(cx.m, "L063", span, summary, help);
            return None;
        }
        let mut template = body.clone();
        let mut prepare = Prepare {
            checker: self,
            cx,
            quotes: vec![vec![HashSet::new()]],
            holes: Vec::new(),
            ok: true,
        };
        quote::body_mut(&mut prepare, &mut template);
        let (holes, ok) = (prepare.holes, prepare.ok);
        let holes: Vec<Option<TirExpr>> = holes
            .iter()
            .map(|h| self.check(cx, h, &Type::ExprAst))
            .collect();
        let holes = holes.into_iter().collect::<Option<Vec<_>>>()?;
        ok.then(|| {
            tx(
                Type::ExprAst,
                span,
                TirKind::Quote(Box::new(template), holes),
            )
        })
    }

    /// The macro that `e` calls, `comptime f(...)` or `f(...)` with `f` returning `Expr`, and
    /// the call. `None` in an example or in a body that returns a comptime-only type, where
    /// such a call is an ordinary call that builds a tree.
    pub(super) fn macro_call<'e>(
        &mut self,
        cx: &FnCx,
        e: &'e Expr,
    ) -> Option<(SymbolId, &'e Expr)> {
        if cx.example || comptime_only(&cx.ret) {
            return None;
        }
        let call = match e {
            Expr::Comptime(_, inner) => inner.as_ref(),
            _ => e,
        };
        let Expr::Call(_, callee, ..) = call else {
            return None;
        };
        let Expr::Name(_, name) = callee.as_ref() else {
            return None;
        };
        let Some(Binding::Function(id)) = self.resolve_name(cx, name) else {
            return None;
        };
        if !self.ensure(id) {
            return None;
        }
        (self.sigs.get(&id)?.ret == Type::ExprAst).then_some((id, call))
    }

    /// The macro call `e` in statement position: its splice must be a statement (`L065`).
    pub(super) fn splice_stmt(
        &mut self,
        cx: &mut FnCx,
        e: &Expr,
        id: SymbolId,
        call: &Expr,
    ) -> Option<(Option<TirStmt>, bool)> {
        let site = e.span();
        self.splice(cx, e, id, call, |c, cx, body| match body {
            QuoteBody::QuotedStmt(s) => {
                let outer = std::mem::replace(&mut cx.spliced, true);
                let (out, diverges) = c.stmt(cx, &s, false);
                cx.spliced = outer;
                // An exception report points at the whole call site
                let out = out.map(|stmt| match stmt {
                    TirStmt::Assert { cond, message, .. } => TirStmt::Assert {
                        cond,
                        message,
                        span: site,
                    },
                    TirStmt::Fail { message, .. } => TirStmt::Fail {
                        message,
                        span: site,
                    },
                    other => other,
                });
                Some((out, diverges))
            }
            QuoteBody::QuotedExpr(_) => {
                c.kind_mismatch(cx.m, site, id, "an expression", "a statement");
                None
            }
        })
    }

    /// The macro call `e` in expression position, checked against `want` if given: its
    /// splice must be an expression (`L065`).
    pub(super) fn splice_expr(
        &mut self,
        cx: &mut FnCx,
        e: &Expr,
        id: SymbolId,
        call: &Expr,
        want: Option<&Type>,
    ) -> Option<TirExpr> {
        let site = e.span();
        self.splice(cx, e, id, call, |c, cx, body| match body {
            QuoteBody::QuotedExpr(x) => match want {
                Some(t) => c.check(cx, &x, t),
                None => c.synth(cx, &x),
            },
            QuoteBody::QuotedStmt(_) => {
                c.kind_mismatch(cx.m, site, id, "a statement", "an expression");
                None
            }
        })
    }

    fn kind_mismatch(&mut self, m: usize, site: Span, id: SymbolId, got: &str, want: &str) {
        let name = &self.symbols[id as usize].name;
        let summary = format!("`{name}` splices {got} where {want} goes");
        self.report(m, "L065", site, summary);
    }

    // Runs the macro `id` on the call `call` at `e` and hands `then` the tree, its binders
    // fresh and its spans the call site. Each `Expr` argument is the caller's AST; any other
    // folds in a comptime context. Without `comptime` in a runtime body it is `L063`.
    fn splice<T>(
        &mut self,
        cx: &mut FnCx,
        e: &Expr,
        id: SymbolId,
        call: &Expr,
        then: impl FnOnce(&mut Self, &mut FnCx, QuoteBody) -> Option<T>,
    ) -> Option<T> {
        let (m, site) = (cx.m, e.span());
        let Expr::Call(span, callee, args, _) = call else {
            return None;
        };
        let name = self.symbols[id as usize].name.clone();
        if !matches!(e, Expr::Comptime(..)) && !cx.comptime {
            let summary = format!("`{name}` returns `Expr`, which only exists at compile time");
            let help = format!("splice it with `comptime {name}(...)`");
            self.report_help(m, "L063", site, summary, help);
            return None;
        }
        let sig = self.sigs.get(&id)?.clone();
        let matched = self.match_args(cx, *span, &name, &sig.params, args)?;
        let mut root = cx.comptime();
        if !self.effect_check(&root, callee.span(), &name, &sig.effects, sig.module) {
            return None;
        }
        let args: Vec<Option<TirExpr>> = matched
            .args
            .iter()
            .zip(&sig.params)
            .map(|(a, (_, t))| {
                let a = (*a)?;
                if *t == Type::ExprAst {
                    let ast = QuoteBody::QuotedExpr(Box::new(a.clone()));
                    Some(tx(
                        t.clone(),
                        a.span(),
                        TirKind::Quote(Box::new(ast), Vec::new()),
                    ))
                } else {
                    self.check(&mut root, a, t)
                }
            })
            .collect();
        let args = args.into_iter().collect::<Option<Vec<_>>>()?;
        if self.is_poisoned(id) {
            return None;
        }
        if self.stack.contains(&Item::Splice(id)) {
            self.cycle(Item::Splice(id));
            return None;
        }
        self.stack.push(Item::Splice(id));
        let run = tx(Type::ExprAst, *span, TirKind::Call(id, args));
        let out = match self.eval_root(m, Root::Expr(&run), &format!("the macro `{name}`")) {
            Some(Value::Expr(ast)) => {
                let mut body = ast.0.as_ref().clone();
                quote::freshen(&mut body, self.splices, site);
                self.splices += 1;
                let inner = self.spliced.len();
                let out = then(self, cx, body.clone());
                self.keep_splice(m, e, body, inner);
                out
            }
            _ => None,
        };
        self.stack.pop();
        out
    }

    // Records the splice of `call`, taking in the ones made since `inner` that are calls in
    // `body`. The rest are other bodies', checked on demand.
    fn keep_splice(&mut self, m: usize, call: &Expr, mut body: QuoteBody, inner: usize) {
        let (mut calls, mut rest) = (Vec::new(), Vec::new());
        for s in self.spliced.drain(inner..) {
            calls.push((s.module == m).then(|| (s.call.clone(), s.body.clone())));
            rest.push(s);
        }
        let mine: Vec<bool> = calls.iter().map(Option::is_some).collect();
        quote::nest(&mut body, &mut calls);
        let taken = mine
            .iter()
            .zip(&calls)
            .map(|(mine, c)| *mine && c.is_none());
        self.spliced.extend(
            rest.into_iter()
                .zip(taken)
                .filter(|(_, taken)| !taken)
                .map(|(s, _)| s),
        );
        let imports = self.imports_of(m, &mut body);
        self.spliced.push(Splice {
            module: m,
            call: call.clone(),
            body,
            imports,
        });
    }

    // What module `m` must import to print the spliced `body`; see [`Splice::imports`]
    fn imports_of(&self, m: usize, body: &mut QuoteBody) -> Option<Vec<Import>> {
        struct Qualified(Vec<String>);
        impl VisitMut for Qualified {
            fn name(&mut self, name: &mut String, _: Span) {
                if name.contains(QUALIFIED) && !self.0.contains(name) {
                    self.0.push(name.clone());
                }
            }
        }
        let mut names = Qualified(Vec::new());
        quote::body_mut(&mut names, body);
        let mut out = Vec::new();
        for qualified in names.0 {
            let name = qualified.split(QUALIFIED).next().unwrap_or_default();
            let binding = self.lookup(m, &qualified)?;
            match self.mods[m].names.get(name) {
                Some(here) if *here == binding => continue,
                Some(_) => return None,
                None => {}
            }
            let (Binding::Type(id)
            | Binding::Variant(id)
            | Binding::Function(id)
            | Binding::Const(id)) = binding
            else {
                return None;
            };
            let variants = self.variants.get(&id).into_iter().flatten();
            let binds = variants
                .map(|v| (&self.symbols[*v as usize].name, Binding::Variant(*v)))
                .filter(|(n, b)| self.mods[m].names.get(*n) != Some(b))
                .map(|(n, _)| n.clone())
                .chain([name.to_owned()])
                .collect();
            out.push(Import {
                name: name.to_owned(),
                from: self.symbols[id as usize].module.clone(),
                binds,
            });
        }
        Some(out)
    }
}

//! Generative types and package `comptime` blocks (docs/lingua1.md, Type providers): each
//! generated name is a type symbol from the first pass; expanding it runs its body on the
//! interpreter, or reuses `provided/<module>.lf` under the cache policy, and the result is an
//! ordinary product or sum declaration the rest of the checker resolves like a written one.

use std::collections::HashMap;

use super::Cache;
use super::body::FnCx;
use super::decl::{Binding, Checker, find_word, word_at};
use crate::ast::{Decl, Effect, Span, Stmt};
use crate::eval::{Root, Value};
use crate::provider::{self, Generated};
use crate::tir::{SymbolKind, TirStmt, Type, TypeKind};

// One step of a package `comptime` block
enum Step {
    Run(Vec<TirStmt>),
    Provide(crate::tir::TirExpr),
}

impl Checker<'_> {
    /// Declares and exports the generated type `name`, still unexpanded.
    pub(super) fn generated_name(&mut self, m: usize, name: &str, span: Span) -> u32 {
        let kind = SymbolKind::Type(TypeKind::Newtype {
            base: Type::Nothing,
            range: None,
        });
        let id = self.push_symbol(name, kind, Type::Nothing, m, span);
        self.symbols[id as usize].ty = Type::Nominal(id);
        self.declare(m, name, Binding::Type(id), span);
        self.export(m, name, Binding::Type(id));
        id
    }

    /// Expands module `m`'s generative types and package `comptime` blocks, in source
    /// order, before anything else in it resolves, so every generated name is a product or a
    /// sum, with its constructors declared and exported, by the time a body, another
    /// declaration, or an importing module uses it.
    pub(super) fn expand(&mut self, m: usize) {
        let Some(module) = &self.loaded.sources[m].module else {
            return;
        };
        for (i, decl) in module.decls.iter().enumerate() {
            if !matches!(decl, Decl::Generative { .. } | Decl::ComptimeBlock { .. }) {
                continue;
            }
            match self.decl_ids.get(&(m, i)) {
                Some(&id) => {
                    self.ensure(id);
                }
                None => self.comptime_block_decl(m, decl),
            }
        }
    }

    fn comptime_block_decl(&mut self, m: usize, decl: &Decl) {
        if let Decl::ComptimeBlock { span, effect, body } = decl {
            self.comptime_block(m, *span, effect, body);
        }
    }

    // `L025` unless `effect` is legal on a generative type, a package `comptime` block, or a
    // file-level const
    fn provider_effect(&mut self, m: usize, span: Span, effect: &Effect) -> bool {
        if matches!(
            effect,
            Effect::Pure | Effect::ReadsNet | Effect::ReadsFs | Effect::ReadsCatalog
        ) {
            return true;
        }
        let summary = "a generative type or a package `comptime` block may be `pure`, `reads net`, `reads fs`, or `reads catalog`";
        self.report(m, "L025", span, summary.into());
        false
    }

    // The declarations in module `m`'s cache file, empty under `--refresh`. `None` when the
    // file is corrupt, reported the first time: a hand edit is neither a miss to write over nor
    // a hit.
    fn cache_file(&mut self, m: usize) -> Option<&HashMap<String, Generated>> {
        if !self.caches.contains_key(&m) {
            let read = if self.loaded.cache == Cache::Refresh {
                Some(HashMap::new())
            } else {
                match provider::read_cache(&self.loaded.root, self.key(m)) {
                    Ok(decls) => Some(decls),
                    Err(corrupt) => {
                        self.corrupt_cache(m, &corrupt);
                        None
                    }
                }
            };
            self.caches.insert(m, read);
        }
        self.caches[&m].as_ref()
    }

    fn corrupt_cache(&mut self, m: usize, corrupt: &provider::Corrupt) {
        let path = provider::cache_name(self.key(m));
        for error in &corrupt.errors {
            let d = super::Diagnostic::from_parse(error, &path, &corrupt.text);
            let refresh = "fix the cache file, or run with `--refresh` to replace it";
            let help = match &d.help {
                Some(help) => format!("{help}; {refresh}"),
                None => refresh.to_owned(),
            };
            self.diags.push(d.help(help));
        }
    }

    // `L071` for `name`, which `by` (see [`Cache::refuses`]) does not generate
    fn refused(&mut self, m: usize, name: &str, span: Span, by: &str) {
        let path = provider::cache_name(self.key(m));
        self.report_help(
            m,
            "L071",
            span,
            format!("`{by}` and `{name}` has no entry in {path}"),
            if by == "--offline" {
                "run without `--offline` once to expand it and write the cache".into()
            } else {
                "run `lingua check` once to expand it and write the cache".into()
            },
        );
    }

    /// A generative `type Name`: its body, a comptime program under its own effect, must
    /// return a `Type` on every path. It is checked even on a cache hit, which skips only
    /// the effect and the evaluation.
    pub(super) fn generative(
        &mut self,
        m: usize,
        span: Span,
        name: &str,
        effect: &Effect,
        body: &[Stmt],
    ) {
        let Some(Binding::Type(id)) = self.mods[m].names.get(name).copied() else {
            return;
        };
        let name_span = find_word(self.source(m), span, name);
        let generated = if self.provider_effect(m, span, effect) {
            let cached = self.cache_file(m).map(|decls| decls.get(name).cloned());
            let refused = self.loaded.cache.refuses(effect);
            let run = matches!(cached, Some(None)) && refused.is_none();
            let stmts = self.generative_body(m, name, name_span, effect, body, !run);
            match (stmts, cached) {
                (None, _) | (_, None) => None,
                (_, Some(Some(hit))) => Some(hit),
                (Some(stmts), Some(None)) => {
                    if let Some(by) = refused {
                        self.refused(m, name, name_span, by);
                        return self.adopt(m, id, name, name_span, None);
                    }
                    self.loaded.set_live();
                    let what = format!("`type {name}`");
                    match self.eval_root(m, Root::Body(&stmts, name_span), &what) {
                        Some(Value::Type(generated)) => self.spell(m, name, name_span, &generated),
                        _ => None,
                    }
                }
            }
        } else {
            None
        };
        self.adopt(m, id, name, name_span, generated);
    }

    // The checked body, or `None` after a diagnostic. A `dry` check runs no effect, and its
    // body is not one to run.
    fn generative_body(
        &mut self,
        m: usize,
        name: &str,
        name_span: Span,
        effect: &Effect,
        body: &[Stmt],
        dry: bool,
    ) -> Option<Vec<TirStmt>> {
        let mut cx = FnCx {
            ret: Type::TypeAst,
            ..FnCx::root(m, effect.clone())
        };
        let (mark, poison) = (self.diags.len(), self.hit_poison.replace(false));
        let ((stmts, returns), skipped) =
            self.provider_body(dry, |checker| checker.block(&mut cx, body));
        if !returns {
            let summary =
                format!("`type {name}` can reach the end of its body without returning a `Type`");
            self.report(m, "L012", name_span, summary);
        }
        let clean = self.diags.len() == mark && (!self.hit_poison.replace(poison) || skipped);
        clean.then_some(stmts)
    }

    // A built `Type` as the declaration `name` in module `m` prints it: each type under `m`'s
    // spellings, or `L079` at `span` for each named type `m` cannot see under its name. A
    // module is `L073`: only `schema` makes one of its types a declaration.
    fn spell(
        &mut self,
        m: usize,
        name: &str,
        span: Span,
        generated: &Generated<Type>,
    ) -> Option<Generated> {
        fn named(ty: &Type, out: &mut Vec<u32>) {
            match ty {
                Type::Nominal(id) if !out.contains(id) => out.push(*id),
                Type::List(t) => named(t, out),
                Type::Result(t, e) => {
                    named(t, out);
                    named(e, out);
                }
                _ => {}
            }
        }
        if let Generated::Module(types) = generated {
            let summary = format!(
                "`{name}` is a module `Type` from `types_from_openapi`, where one record or sum is required"
            );
            let names: Vec<&str> = types.iter().map(|(n, _)| n.as_str()).collect();
            let help = format!(
                "take one of its types with `schema(module_type, name)`; {}",
                super::decl::alternatives(&names)
            );
            self.report_help(m, "L073", span, summary, help);
            return None;
        }
        let mut ids = Vec::new();
        for ty in generated.types() {
            named(ty, &mut ids);
        }
        let mut seen = true;
        for id in ids {
            let symbol = &self.symbols[id as usize];
            let (tname, key) = (symbol.name.clone(), symbol.module.clone());
            if self.lookup(m, &tname) == Some(Binding::Type(id)) {
                continue;
            }
            seen = false;
            let summary = format!(
                "`type {name}` names `{tname}`, which {} cannot see",
                self.path(m)
            );
            let help = format!("import {tname} from \"{key}\"");
            let top = crate::lex::Location { line: 1, column: 1 };
            let edit = super::Edit {
                path: self.path(m).to_owned(),
                span: Span {
                    start: top,
                    end: top,
                },
                replacement: format!("{help}\n"),
                title: help.clone(),
            };
            let d = self.diag(m, "L079", span, summary).help(help).edit(edit);
            self.diags.push(d);
        }
        seen.then(|| generated.map(&|t| super::types::show(&self.symbols, t)))
    }

    // The expansion of `name` becomes a product or sum declaration that resolves like a
    // written one, in module `m`, with every diagnostic at the generated name; without one,
    // the name is poisoned and its uses report nothing more.
    fn adopt(&mut self, m: usize, id: u32, name: &str, span: Span, generated: Option<Generated>) {
        let Some(generated) = generated else {
            self.provider_failed.insert(m);
            self.poisoned.insert(id);
            self.mods[m].names.insert(name.to_owned(), Binding::Poison);
            for export in &mut self.mods[m].exports {
                if export.0 == name {
                    export.1 = Binding::Poison;
                }
            }
            return;
        };
        let decl = provider::decl(name, &generated, span);
        let kind = match &generated {
            Generated::Record(_) | Generated::Module(_) => TypeKind::Product,
            Generated::Sum(variants) => {
                // A written sum's constructors, as `collect` declares them
                let ids = (0..)
                    .zip(variants)
                    .map(|(tag, (vname, _))| {
                        let kind = SymbolKind::Variant {
                            parent: id,
                            tag,
                            payload: None,
                        };
                        let vid =
                            self.push_symbol(vname.as_str(), kind, Type::Nominal(id), m, span);
                        self.declare(m, vname.as_str(), Binding::Variant(vid), span);
                        self.export(m, vname.as_str(), Binding::Variant(vid));
                        vid
                    })
                    .collect();
                self.variants.insert(id, ids);
                TypeKind::Sum
            }
        };
        self.symbols[id as usize].kind = SymbolKind::Type(kind);
        self.resolve_decl(m, &decl);
        self.generated.push((m, span, name.to_owned(), generated));
    }

    /// A package `comptime` block: its statements run in order under its effect, and each
    /// `provide` names one generated type. It runs once, on the first use of any name it
    /// provides, and not at all when the cache has every one.
    ///
    /// When the cache lacks only some, the block's statements all run again, with their
    /// effects, but only a missing name's `provide` does: a cached declaration is what it was,
    /// even if the effect would now give another. `--refresh` rebuilds them together. A block
    /// that provides nothing has no cache entry, so it runs at every check.
    pub(super) fn comptime_block(&mut self, m: usize, span: Span, effect: &Effect, body: &[Stmt]) {
        if !self
            .blocks_done
            .insert((m, span.start.line, span.start.column))
        {
            return;
        }
        let provides: Vec<(String, Span, u32)> = body
            .iter()
            .filter_map(|stmt| match stmt {
                Stmt::Provide { span, name, .. } => {
                    let name_span = find_word(self.source(m), *span, name);
                    match self.mods[m].names.get(name) {
                        Some(Binding::Type(id)) => Some((name.clone(), name_span, *id)),
                        _ => None,
                    }
                }
                _ => None,
            })
            .collect();
        let cached: Option<Vec<Option<Generated>>> = if provides.is_empty() {
            Some(Vec::new())
        } else {
            self.cache_file(m).map(|decls| {
                provides
                    .iter()
                    .map(|(name, ..)| decls.get(name).cloned())
                    .collect()
            })
        };
        let hit = |c: &Vec<Option<Generated>>| !c.is_empty() && c.iter().all(Option::is_some);
        let refused = self.loaded.cache.refuses(effect);
        let run = refused.is_none() && cached.as_ref().is_some_and(|c| !hit(c));
        let steps = if self.provider_effect(m, span, effect) {
            self.block_steps(m, effect, body, !run)
        } else {
            None
        };
        let expansions: Vec<Option<Generated>> = match steps.zip(cached) {
            None => vec![None; provides.len()],
            Some((_, cached)) if hit(&cached) => cached,
            Some((steps, cached)) => {
                if let Some(by) = refused {
                    for ((name, name_span, _), hit) in provides.iter().zip(&cached) {
                        if hit.is_none() {
                            self.refused(m, name, *name_span, by);
                        }
                    }
                    cached
                } else {
                    self.loaded.set_live();
                    let built = self.run_block(m, span, &steps, &cached);
                    provides
                        .iter()
                        .zip(cached.into_iter().zip(built))
                        .map(|((name, name_span, _), (hit, g))| {
                            hit.or_else(|| self.spell(m, name, *name_span, &g?))
                        })
                        .collect()
                }
            }
        };
        for ((name, name_span, id), generated) in provides.into_iter().zip(expansions) {
            self.adopt(m, id, &name, name_span, generated);
        }
    }

    // The block's statements, checked and split at each `provide`, or `None` after a
    // diagnostic. A `dry` check runs no effect, and its steps are not ones to run.
    fn block_steps(
        &mut self,
        m: usize,
        effect: &Effect,
        body: &[Stmt],
        dry: bool,
    ) -> Option<Vec<Step>> {
        let (mark, poison) = (self.diags.len(), self.hit_poison.replace(false));
        let (steps, skipped) = self.provider_body(dry, |checker| checker.steps(m, effect, body));
        let clean = self.diags.len() == mark && (!self.hit_poison.replace(poison) || skipped);
        clean.then_some(steps)
    }

    fn steps(&mut self, m: usize, effect: &Effect, body: &[Stmt]) -> Vec<Step> {
        let mut cx = FnCx::root(m, effect.clone());
        // Statements between `provide`s run as one body; nothing flows between steps but
        // consts, which are already folded
        let mut steps = vec![Step::Run(Vec::new())];
        for (i, stmt) in body.iter().enumerate() {
            if let Stmt::Provide { init, .. } = stmt {
                if let Some(e) = self.check(&mut cx, init, &Type::TypeAst) {
                    steps.extend([Step::Provide(e), Step::Run(Vec::new())]);
                }
            } else {
                let (out, _) = self.stmt(&mut cx, stmt, i + 1 < body.len());
                if let Some(Step::Run(last)) = steps.last_mut() {
                    last.extend(out);
                }
            }
        }
        steps
    }

    // Runs the checked steps in order, but for a `provide` that `cached` has; the built `Type`
    // of each `provide` in source order, `None` for a cached one and for all after a failure
    fn run_block(
        &mut self,
        m: usize,
        span: Span,
        steps: &[Step],
        cached: &[Option<Generated>],
    ) -> Vec<Option<Generated<Type>>> {
        let what = "the package `comptime` block";
        let mut out = Vec::new();
        for step in steps {
            match step {
                Step::Run(stmts) if stmts.is_empty() => {}
                Step::Run(stmts) => {
                    let at = word_at(span, "comptime".len());
                    if self.eval_root(m, Root::Body(stmts, at), what).is_none() {
                        return vec![None; cached.len()];
                    }
                }
                Step::Provide(_) if cached.get(out.len()).is_some_and(Option::is_some) => {
                    out.push(None);
                }
                Step::Provide(e) => match self.eval_root(m, Root::Expr(e), what) {
                    Some(Value::Type(generated)) => out.push(Some(generated.as_ref().clone())),
                    _ => return vec![None; cached.len()],
                },
            }
        }
        out
    }

    /// Writes each module's cache file, its expanded declarations in source order, unless
    /// the policy writes none or one of its providers failed.
    pub(super) fn write_caches(&mut self) {
        let mut generated = self.generated.clone();
        generated.sort_by_key(|(m, span, ..)| (*m, span.start.line, span.start.column));
        for m in 0..self.loaded.sources.len() {
            let decls: Vec<(&str, &Generated)> = generated
                .iter()
                .filter(|(gm, ..)| *gm == m)
                .map(|(.., name, g)| (name.as_str(), g))
                .collect();
            if decls.is_empty() || !self.loaded.cache.writes() || self.provider_failed.contains(&m)
            {
                continue;
            }
            let key = self.key(m);
            if let Err(err) =
                provider::write_cache(&self.loaded.root, key, &provider::print_all(&decls))
            {
                let summary = format!(
                    "cannot write {}: {err}; check that the source root is writable",
                    provider::cache_name(key)
                );
                let d = super::Diagnostic::new(super::NOT_YET, summary, self.path(m));
                self.diags.push(d);
            }
        }
    }
}

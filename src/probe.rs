//! `lingua probe` (docs/lingua1.md, API): calls every `pure` runtime function with values at
//! the edges of its parameter types, then seeded random ones, and reports each fault or
//! exception with an example that reproduces it. An `Err` is a value, not a finding.
//!
//! The same modules, seed, and budget always print the same bytes.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use crate::check::types::{comptime_only, range};
use crate::check::{self, Checked, Error, Options};
use crate::eval::{Failure, Items, Sandbox, Value, quote};
use crate::parse::parse_source;
use crate::tir::{Symbol, SymbolId, SymbolKind, TirFn, TirModule, Type, TypeKind, prelude};

/// How many times a path into a value may enter types that contain themselves.
const DEPTH: u32 = 3;
/// Boundary values kept for a type inside another; the parameters share the whole budget.
const SPREAD: usize = 32;
/// Calls spent making one finding's inputs simpler.
const SHRINKS: usize = 500;
const TEXTS: [&str; 7] = ["", " ", "0", "-1", "a", "a,b", "é"];

/// `lingua probe`'s own flags.
#[derive(Debug, Clone)]
pub struct Config {
    /// The most calls per function, not counting those that simplify a finding.
    pub budget: usize,
    pub seed: u64,
    /// Probe only the functions with this name.
    pub focus: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            budget: 256,
            seed: 0,
            focus: None,
        }
    }
}

/// Checks `paths`, probes the modules they name, and returns the report and the number of
/// findings.
///
/// # Errors
/// As [`check::check`], or a usage error when no probed function is `config.focus`.
pub fn probe(
    paths: &[PathBuf],
    options: &Options,
    config: &Config,
) -> Result<(String, usize), Error> {
    let checked = check::check(paths, options)?;
    let targets: Vec<(&TirModule, &TirFn)> = checked
        .modules
        .iter()
        .filter(|m| checked.requested.contains(&m.key))
        .flat_map(|m| m.functions.iter().map(move |f| (m, f)))
        .filter(|(_, f)| runtime(&checked.symbols, f))
        .filter(|(_, f)| {
            let name = &checked.symbols[f.id as usize].name;
            config.focus.as_ref().is_none_or(|focus| focus == name)
        })
        .collect();
    if let (Some(name), true) = (&config.focus, targets.is_empty()) {
        return Err(Error::Usage(format!(
            "no `pure` runtime function `{name}` in the probed modules; `main`, functions with another effect, and comptime functions are not probed"
        )));
    }
    let mut sandbox = Sandbox::new(&checked.symbols, &checked.modules);
    let mut out = String::new();
    let mut findings = 0;
    for (module, f) in &targets {
        let (text, found) = function(&checked, &mut sandbox, module, f, config);
        out.push_str(&text);
        findings += found;
    }
    let _ = writeln!(
        out,
        "probed {}: {}",
        count(targets.len(), "function"),
        count(findings, "finding")
    );
    Ok((out, findings))
}

fn count(n: usize, what: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {what}{s}")
}

// Whether `f` is probed: `pure`, not `main`, and callable at runtime
fn runtime(symbols: &[Symbol], f: &TirFn) -> bool {
    f.effects == [crate::ast::Effect::Pure]
        && symbols[f.id as usize].name != "main"
        && !comptime_only(&f.ret)
        && !f
            .params
            .iter()
            .any(|p| comptime_only(&symbols[*p as usize].ty))
}

// Probes one function: its report and its number of findings
fn function(
    checked: &Checked,
    sandbox: &mut Sandbox,
    module: &TirModule,
    f: &TirFn,
    config: &Config,
) -> (String, usize) {
    let symbols = &checked.symbols;
    let name = &symbols[f.id as usize].name;
    let params: Vec<Type> = f
        .params
        .iter()
        .map(|p| symbols[*p as usize].ty.clone())
        .collect();
    // Its own generator, so `--fn` tries what a probe of the whole module does
    let mut values = Values::new(checked, config.seed);
    let trials = values.trials(&params, config.budget);
    if trials.is_empty() {
        let text = format!(
            "{}: `{name}`: skipped, a parameter's type has no value nested {DEPTH} deep or less\n",
            module.path
        );
        return (text, 0);
    }
    let mut found: Vec<(Vec<Value>, Failure)> = Vec::new();
    for args in &trials {
        if let Some(failure) = sandbox.call(f.id, args.clone())
            && !found.iter().any(|(_, seen)| seen.same(&failure))
        {
            found.push(values.shrink(&params, args.clone(), failure, |args| {
                sandbox.call(f.id, args)
            }));
        }
    }
    let mut out = format!(
        "{}: `{name}`: {}, {}\n",
        module.path,
        count(trials.len(), "trial"),
        count(found.len(), "finding")
    );
    for (i, (args, failure)) in found.iter().enumerate() {
        let label = format!("probe {}: {}", i + 1, failure.code);
        let _ = write!(
            out,
            "\n{}\npaste into `{name}` to reproduce it, then replace the placeholder after `->`:\n\n{}",
            failure.report,
            example(checked, module, f, &label, args, &mut values)
        );
    }
    if !found.is_empty() {
        out.push('\n');
    }
    (out, found.len())
}

// The example block that calls `f` with `args`, after the imports its values need
fn example(
    checked: &Checked,
    module: &TirModule,
    f: &TirFn,
    label: &str,
    args: &[Value],
    values: &mut Values,
) -> String {
    let symbols = &checked.symbols;
    // Any value of the return type: the call does not reach the comparison
    let expect = values.boundary(&f.ret, DEPTH).first().cloned();
    let mut body = format!("  example {}\n", quote(label));
    for (p, v) in f.params.iter().zip(args) {
        let _ = writeln!(
            body,
            "    {}: {}",
            symbols[*p as usize].name,
            source(checked, v)
        );
    }
    let _ = match &expect {
        Some(v) => writeln!(body, "    -> {}\n  end", source(checked, v)),
        None => writeln!(body, "    -> exception \"\"\n  end"),
    };
    let mut names = Vec::new();
    for v in args.iter().chain(&expect) {
        constructors(v, &mut names);
    }
    names.sort_unstable();
    names.dedup();
    let Ok(ast) = parse_source(module.source.as_bytes(), &module.key) else {
        return body;
    };
    let mut imports = String::new();
    for id in names {
        if !check::sees(symbols, &ast, id) {
            let s = &symbols[id as usize];
            let _ = writeln!(imports, "import {} from {}", s.name, quote(&s.module));
        }
    }
    if imports.is_empty() {
        body
    } else {
        format!("{imports}\n{body}")
    }
}

// The record types and variants `v` is built with
fn constructors(v: &Value, out: &mut Vec<SymbolId>) {
    let children: &[Value] = match v {
        Value::List(items) => items,
        Value::Record(id, items) | Value::Variant(id, Some(items)) => {
            out.push(*id);
            items
        }
        Value::Variant(id, None) => {
            out.push(*id);
            &[]
        }
        _ => &[],
    };
    for child in children {
        constructors(child, out);
    }
}

// `v` as an expression that checks at its type; `DEPTH` bounds the recursion
fn source(checked: &Checked, v: &Value) -> String {
    let name = |id: SymbolId| &checked.symbols[id as usize].name;
    let all =
        |items: &[Value]| -> Vec<String> { items.iter().map(|v| source(checked, v)).collect() };
    match v {
        // No literal spells it (docs/lingua1.md, Integers), and `+` adopts a nominal type
        Value::Int(i64::MIN) => format!("{} + -1", i64::MIN + 1),
        Value::Int(n) => n.to_string(),
        Value::Text(t) => quote(t),
        Value::Bool(b) => b.to_string(),
        Value::List(items) => format!("[{}]", all(items).join(", ")),
        Value::Record(id, items) => {
            let fields: Vec<String> = checked.fields[id]
                .iter()
                .zip(all(items))
                .map(|((name, _), v)| format!("{name}: {v}"))
                .collect();
            format!("{}({})", name(*id), fields.join(", "))
        }
        Value::Variant(id, None) => name(*id).clone(),
        Value::Variant(id, Some(payload)) => {
            format!("{}({})", name(*id), all(payload).join(", "))
        }
        Value::Nothing | Value::Type(_) | Value::TypeExpr(_) | Value::Expr(_) => "nothing".into(),
    }
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        // xorshift64 stays at zero, so that one seed borrows another's stream
        let state = seed ^ 0x9E37_79B9_7F4A_7C15;
        Rng(if state == 0 { 1 } else { state })
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    // An index into something of length `n`, which is not 0
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap_or(0)
    }

    fn within(&mut self, lo: i64, hi: i64) -> i64 {
        let span = i128::from(hi) - i128::from(lo) + 1;
        i64::try_from(i128::from(lo) + i128::from(self.next()) % span).unwrap_or(lo)
    }
}

// The edges of `lo..=hi`, simplest first
fn edges(lo: i64, hi: i64) -> Vec<i64> {
    let mut out = Vec::new();
    for n in [0, 1, -1, lo, lo.saturating_add(1), hi, hi.saturating_sub(1)] {
        let n = n.clamp(lo, hi);
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

// At most `max` of `items`, evenly spaced, the first and last included
fn thin(items: Vec<Value>, max: usize) -> Vec<Value> {
    let n = items.len();
    if n <= max {
        return items;
    }
    (0..max)
        .map(|i| items[i * (n - 1) / (max - 1).max(1)].clone())
        .collect()
}

/// The values of a checked package's types.
struct Values<'a> {
    checked: &'a Checked,
    /// Each sum's variants in declaration order.
    variants: HashMap<SymbolId, Vec<(SymbolId, Option<Type>)>>,
    recursive: HashMap<SymbolId, bool>,
    boundaries: HashMap<(Type, u32), Vec<Value>>,
    rng: Rng,
}

impl<'a> Values<'a> {
    fn new(checked: &'a Checked, seed: u64) -> Self {
        let mut variants: HashMap<SymbolId, Vec<_>> = HashMap::new();
        for (id, s) in (0..).zip(&checked.symbols) {
            if let SymbolKind::Variant {
                parent,
                tag,
                payload,
            } = &s.kind
            {
                let list = variants.entry(*parent).or_default();
                list.push((*tag, id, payload.clone()));
            }
        }
        let variants = variants
            .into_iter()
            .map(|(parent, mut list)| {
                list.sort_by_key(|(tag, ..)| *tag);
                let list = list.into_iter().map(|(_, id, ty)| (id, ty)).collect();
                (parent, list)
            })
            .collect();
        Values {
            checked,
            variants,
            recursive: HashMap::new(),
            boundaries: HashMap::new(),
            rng: Rng::new(seed),
        }
    }

    // The variants of a sum or `Result`
    fn variants(&self, ty: &Type) -> Option<Vec<(SymbolId, Option<Type>)>> {
        match ty {
            Type::Result(ok, err) => Some(vec![
                (prelude::OK, Some((**ok).clone())),
                (prelude::ERR, Some((**err).clone())),
            ]),
            Type::Nominal(id) => match self.checked.symbols[*id as usize].kind {
                SymbolKind::Type(TypeKind::Sum) => self.variants.get(id).cloned(),
                _ => None,
            },
            _ => None,
        }
    }

    // The field types of a product
    fn fields(&self, id: SymbolId) -> Option<Vec<Type>> {
        let fields = self.checked.fields.get(&id)?;
        Some(fields.iter().map(|(_, ty)| ty.clone()).collect())
    }

    // What a newtype wraps
    fn base(&self, id: SymbolId) -> Option<Type> {
        match &self.checked.symbols[id as usize].kind {
            SymbolKind::Type(TypeKind::Newtype { base, .. }) => Some(base.clone()),
            _ => None,
        }
    }

    // The types directly inside `ty`
    fn inside(&self, ty: &Type) -> Vec<Type> {
        if let Some(variants) = self.variants(ty) {
            return variants.into_iter().filter_map(|(_, ty)| ty).collect();
        }
        match ty {
            Type::List(item) => vec![(**item).clone()],
            Type::Nominal(id) => self
                .fields(*id)
                .unwrap_or_else(|| self.base(*id).into_iter().collect()),
            _ => Vec::new(),
        }
    }

    // The depth left inside `ty`: one less when `ty` contains itself, `None` when it is used
    // up. Any other type ends on its own.
    fn enter(&mut self, ty: &Type, depth: u32) -> Option<u32> {
        let Type::Nominal(id) = ty else {
            return Some(depth);
        };
        let recursive = if let Some(known) = self.recursive.get(id) {
            *known
        } else {
            let mut seen = HashSet::new();
            let mut work = self.inside(ty);
            while let Some(next) = work.pop() {
                if !seen.contains(&next) {
                    work.extend(self.inside(&next));
                    seen.insert(next);
                }
            }
            self.recursive.insert(*id, seen.contains(ty));
            seen.contains(ty)
        };
        if recursive {
            depth.checked_sub(1)
        } else {
            Some(depth)
        }
    }

    // The values at the edges of `ty`, simplest first; empty when there are none this deep
    fn boundary(&mut self, ty: &Type, depth: u32) -> Vec<Value> {
        let key = (ty.clone(), depth);
        if let Some(known) = self.boundaries.get(&key) {
            return known.clone();
        }
        let values = self
            .enter(ty, depth)
            .map_or_else(Vec::new, |depth| self.edges_of(ty, depth));
        self.boundaries.insert(key, values.clone());
        values
    }

    fn edges_of(&mut self, ty: &Type, depth: u32) -> Vec<Value> {
        if let Some(r) = range(&self.checked.symbols, ty) {
            return edges(r.lo, r.hi).into_iter().map(Value::Int).collect();
        }
        if let Some(variants) = self.variants(ty) {
            let share = (SPREAD / variants.len().max(1)).max(2);
            let mut out = Vec::new();
            for (id, payload) in variants {
                match payload {
                    None => out.push(Value::Variant(id, None)),
                    Some(ty) => out.extend(
                        thin(self.boundary(&ty, depth), share)
                            .into_iter()
                            .map(|v| Value::Variant(id, Some([v].into_iter().collect()))),
                    ),
                }
            }
            return out;
        }
        match ty {
            Type::Bool => vec![Value::Bool(false), Value::Bool(true)],
            Type::Nothing => vec![Value::Nothing],
            Type::Text => TEXTS.map(|t| Value::Text(t.into())).to_vec(),
            Type::List(item) => {
                let list = |items: &[&Value]| Value::List(items.iter().copied().cloned().collect());
                let items = thin(self.boundary(item, depth), SPREAD / 3);
                let mut out = vec![list(&[])];
                out.extend(items.iter().map(|v| list(&[v])));
                out.extend(items.iter().map(|v| list(&[v, v])));
                out.extend(items.windows(2).map(|pair| list(&[&pair[0], &pair[1]])));
                out
            }
            Type::Nominal(id) => match self.fields(*id) {
                Some(fields) => {
                    let sets = self.all(&fields, depth);
                    self.product(&sets, SPREAD)
                        .into_iter()
                        .map(|values| Value::Record(*id, values.into_iter().collect()))
                        .collect()
                }
                None => match self.base(*id) {
                    Some(base) => self.boundary(&base, depth),
                    None => Vec::new(),
                },
            },
            _ => Vec::new(),
        }
    }

    fn all(&mut self, types: &[Type], depth: u32) -> Vec<Vec<Value>> {
        types.iter().map(|ty| self.boundary(ty, depth)).collect()
    }

    // One value of each set in at most `max` ways: every way when they fit. Otherwise the
    // sets in step, then each set alone beside the others' simplest, then random picks.
    fn product(&mut self, sets: &[Vec<Value>], max: usize) -> Vec<Vec<Value>> {
        if sets.iter().any(Vec::is_empty) {
            return Vec::new();
        }
        let total = sets
            .iter()
            .try_fold(1_usize, |n, set| n.checked_mul(set.len()));
        let picks: Vec<Vec<usize>> = if let Some(total) = total.filter(|n| *n <= max) {
            (0..total)
                .map(|mut n| {
                    let mut pick: Vec<usize> = sets
                        .iter()
                        .rev()
                        .map(|set| {
                            let i = n % set.len();
                            n /= set.len();
                            i
                        })
                        .collect();
                    pick.reverse();
                    pick
                })
                .collect()
        } else {
            let longest = sets.iter().map(Vec::len).max().unwrap_or(0);
            let mut picks: Vec<Vec<usize>> = (0..longest)
                .map(|n| sets.iter().map(|set| n % set.len()).collect())
                .collect();
            for (s, set) in sets.iter().enumerate() {
                picks.extend((1..set.len()).map(|i| {
                    let mut pick = vec![0; sets.len()];
                    pick[s] = i;
                    pick
                }));
            }
            // Repeats are dropped below, so this may end a few short of `max`
            while picks.len() < max.saturating_mul(2) {
                picks.push(sets.iter().map(|set| self.rng.below(set.len())).collect());
            }
            let mut seen = HashSet::new();
            picks.retain(|pick| seen.insert(pick.clone()));
            picks.truncate(max);
            picks
        };
        picks
            .into_iter()
            .map(|pick| {
                pick.iter()
                    .zip(sets)
                    .map(|(i, set)| set[*i].clone())
                    .collect()
            })
            .collect()
    }

    // A random value of `ty`, or `None` where the depth runs out
    fn random(&mut self, ty: &Type, depth: u32) -> Option<Value> {
        let depth = self.enter(ty, depth)?;
        if let Some(r) = range(&self.checked.symbols, ty) {
            // A uniform draw from a wide range is always huge, so mix in small ones
            let (lo, hi) = match self.rng.below(3) {
                0 => (r.lo, r.hi),
                1 => ((-100).clamp(r.lo, r.hi), 100.clamp(r.lo, r.hi)),
                _ => {
                    let edges = edges(r.lo, r.hi);
                    let n = edges[self.rng.below(edges.len())];
                    (n, n)
                }
            };
            return Some(Value::Int(self.rng.within(lo, hi)));
        }
        if let Some(variants) = self.variants(ty) {
            let start = self.rng.below(variants.len().max(1));
            return (0..variants.len()).find_map(|i| {
                let (id, payload) = &variants[(start + i) % variants.len()];
                let payload = match payload {
                    None => None,
                    Some(ty) => Some([self.random(ty, depth)?].into_iter().collect()),
                };
                Some(Value::Variant(*id, payload))
            });
        }
        match ty {
            Type::List(item) => {
                let len = self.rng.below(5);
                let items: Items = (0..len).filter_map(|_| self.random(item, depth)).collect();
                Some(Value::List(items))
            }
            Type::Nominal(id) => match self.fields(*id) {
                Some(fields) => {
                    let values: Option<Items> =
                        fields.iter().map(|ty| self.random(ty, depth)).collect();
                    Some(Value::Record(*id, values?))
                }
                None => self.random(&self.base(*id)?, depth),
            },
            _ => {
                let values = self.boundary(ty, depth);
                let i = self.rng.below(values.len().max(1));
                values.into_iter().nth(i)
            }
        }
    }

    // The argument lists to call a function of `params` with: at most `budget`, no two alike
    fn trials(&mut self, params: &[Type], budget: usize) -> Vec<Vec<Value>> {
        let sets = self.all(params, DEPTH);
        // A quarter is kept for values that are on no edge
        let mut trials = self.product(&sets, budget - budget / 4);
        if trials.is_empty() {
            return trials;
        }
        let shown = |checked: &Checked, args: &[Value]| -> Vec<String> {
            args.iter().map(|v| source(checked, v)).collect()
        };
        let mut seen: HashSet<Vec<String>> =
            trials.iter().map(|t| shown(self.checked, t)).collect();
        for _ in trials.len()..budget {
            let args: Option<Vec<Value>> = params.iter().map(|ty| self.random(ty, DEPTH)).collect();
            if let Some(args) = args
                && seen.insert(shown(self.checked, &args))
            {
                trials.push(args);
            }
        }
        trials
    }

    // Values one step simpler than `v`: an earlier edge of its type, a list without one item,
    // a variant without a payload, or one of these inside it
    fn simpler(&mut self, ty: &Type, v: &Value) -> Vec<Value> {
        let within = |items: &[Value], i: usize, v: Value| -> Items {
            let mut items = items.to_vec();
            items[i] = v;
            items.into_iter().collect()
        };
        match v {
            Value::Int(_) | Value::Text(_) | Value::Bool(_) => {
                let mut edges = self.boundary(ty, DEPTH);
                edges.truncate(edges.iter().position(|e| e == v).unwrap_or(edges.len()));
                edges
            }
            Value::List(items) => {
                let mut out: Vec<Value> = (0..items.len())
                    .map(|skip| {
                        let kept = items.iter().enumerate().filter(|(i, _)| *i != skip);
                        Value::List(kept.map(|(_, v)| v.clone()).collect())
                    })
                    .collect();
                for ty in self.inside(ty) {
                    for (i, item) in items.iter().enumerate() {
                        let simpler = self.simpler(&ty, item);
                        out.extend(
                            simpler
                                .into_iter()
                                .map(|v| Value::List(within(items, i, v))),
                        );
                    }
                }
                out
            }
            Value::Record(id, items) => {
                let mut out = Vec::new();
                for (i, ty) in self.fields(*id).unwrap_or_default().iter().enumerate() {
                    let simpler = self.simpler(ty, &items[i]);
                    out.extend(
                        simpler
                            .into_iter()
                            .map(|v| Value::Record(*id, within(items, i, v))),
                    );
                }
                out
            }
            Value::Variant(id, Some(payload)) => {
                let variants = self.variants(ty).unwrap_or_default();
                let bare = variants.iter().filter(|(_, payload)| payload.is_none());
                let mut out: Vec<Value> = bare.map(|(id, _)| Value::Variant(*id, None)).collect();
                if let Some((_, Some(ty))) = variants.iter().find(|(v, _)| v == id) {
                    let simpler = self.simpler(ty, &payload[0]).into_iter();
                    out.extend(
                        simpler.map(|v| Value::Variant(*id, Some([v].into_iter().collect()))),
                    );
                }
                out
            }
            _ => Vec::new(),
        }
    }

    // Takes the first simpler argument list with the same failure until none has it
    fn shrink(
        &mut self,
        params: &[Type],
        mut args: Vec<Value>,
        mut failure: Failure,
        mut call: impl FnMut(Vec<Value>) -> Option<Failure>,
    ) -> (Vec<Value>, Failure) {
        let mut left = SHRINKS;
        'simpler: loop {
            for (i, ty) in params.iter().enumerate() {
                for v in self.simpler(ty, &args[i]) {
                    if left == 0 {
                        return (args, failure);
                    }
                    left -= 1;
                    let mut next = args.clone();
                    next[i] = v;
                    if let Some(same) = call(next.clone()).filter(|f| f.same(&failure)) {
                        (args, failure) = (next, same);
                        continue 'simpler;
                    }
                }
            }
            return (args, failure);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_stay_in_range_at_the_limits_of_int() {
        let (min, max) = (i64::MIN, i64::MAX);
        assert_eq!(edges(min, max), [0, 1, -1, min, min + 1, max, max - 1]);
        assert_eq!(edges(1, 100), [1, 2, 100, 99]);
        assert_eq!(edges(max, max), [max]);
        assert_eq!(edges(min, min), [min]);
    }

    #[test]
    fn random_draws_stay_in_range() {
        // The seed that would leave xorshift at zero
        let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
        for _ in 0..1000 {
            assert!((-3..=4).contains(&rng.within(-3, 4)));
            assert_eq!(rng.within(i64::MAX, i64::MAX), i64::MAX);
        }
        assert_ne!(
            rng.within(i64::MIN, i64::MAX),
            rng.within(i64::MIN, i64::MAX)
        );
    }

    #[test]
    fn a_recursive_sum_has_values_of_every_variant() {
        let source = "type Tree\n  Leaf(Int)\n  Node(List<Tree>)\nend type Tree\n\nfn f(t: Tree) -> Int\n  pure\n  example \"e\"\n    t: Leaf(1)\n    -> 1\n  end\n\n  return 1\nend fn f\n";
        let checked = check::check_source("m", source).unwrap();
        let f = &checked.modules[0].functions[0];
        let ty = checked.symbols[f.params[0] as usize].ty.clone();
        let mut values = Values::new(&checked, 0);
        let shown: Vec<String> = values
            .boundary(&ty, DEPTH)
            .iter()
            .map(|v| super::source(&checked, v))
            .collect();
        assert!(shown.contains(&"Leaf(0)".to_owned()), "{shown:?}");
        assert!(shown.contains(&"Node([])".to_owned()), "{shown:?}");
        assert!(
            shown.iter().any(|v| v.contains("Node([Node([")),
            "{shown:?}"
        );
        assert_eq!(values.boundary(&ty, 0), []);
        // A random draw that repeats an earlier trial is dropped
        assert!((15..=20).contains(&values.trials(&[ty], 20).len()));
    }
}

//! The standing runner's memory: parsed modules, checked link sets, and encoded functions,
//! each under a hash of everything it was made from. A changed input is a different key, so
//! nothing is invalidated by time or by path.
//!
//! Only [`Runner::cached`](super::Runner::cached) makes one. A one-shot build hashes nothing.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::Profile;
use super::arch::{Arch, Encoded};
use super::lir::LirFn;
use crate::ast::Module;
use crate::check::{self, Package, Verdict};
use crate::parse;

// How many of each are kept. The least recently used goes first.
const MODULES: usize = 1024;
const CHECKS: usize = 16;
const FUNCTIONS: usize = 8192;

/// How often a runner reused an artifact (a hit) or computed it (a miss). A `--refresh` job
/// computes everything it needs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub parse_hits: u64,
    pub parse_misses: u64,
    pub check_hits: u64,
    pub check_misses: u64,
    pub function_hits: u64,
    pub function_misses: u64,
}

#[derive(Debug)]
pub(super) struct Cache {
    modules: Mutex<Lru<Arc<Module>>>,
    checks: Mutex<Lru<Verdict>>,
    functions: Mutex<Lru<Encoded>>,
}

impl Cache {
    pub fn new() -> Self {
        Self {
            modules: Mutex::new(Lru::new(MODULES)),
            checks: Mutex::new(Lru::new(CHECKS)),
            functions: Mutex::new(Lru::new(FUNCTIONS)),
        }
    }

    pub fn stats(&self) -> Stats {
        let (modules, checks, functions) = (
            lock(&self.modules),
            lock(&self.checks),
            lock(&self.functions),
        );
        Stats {
            parse_hits: modules.hits,
            parse_misses: modules.misses,
            check_hits: checks.hits,
            check_misses: checks.misses,
            function_hits: functions.hits,
            function_misses: functions.misses,
        }
    }

    /// The module `bytes` parse to. A file that does not parse is not kept.
    pub fn parse(
        &self,
        refresh: bool,
        bytes: &[u8],
        key: &str,
    ) -> Result<Arc<Module>, Vec<parse::Diagnostic>> {
        memo(&self.modules, refresh, digest(&(bytes, key)), || {
            check::parse_module(bytes, key)
        })
    }

    /// What `package` checks to. Diagnostics are kept too, but not a check that ran a provider
    /// or read a file: its result depends on more than the key.
    pub fn check(&self, refresh: bool, package: &Package) -> Verdict {
        let key = digest(&package.inputs());
        if let Some(verdict) = lock(&self.checks).get(key, refresh) {
            return verdict;
        }
        let verdict = package.verdict();
        // The second digest catches a `provided/` file edited while the check ran
        if !package.live() && digest(&package.inputs()) == key {
            lock(&self.checks).insert(key, verdict.clone());
        }
        verdict
    }

    /// `function` as machine code. Targets of one architecture share it.
    pub fn encode(
        &self,
        refresh: bool,
        arch: Arch,
        function: &LirFn,
        profile: Profile,
    ) -> Result<Encoded, String> {
        memo(
            &self.functions,
            refresh,
            digest(&(arch, function, profile)),
            || super::encode(arch, function, profile),
        )
    }
}

// The value under `key`, or what `compute` returns, kept when it is `Ok`. The lock is not held
// while computing.
fn memo<V: Clone, E>(
    entries: &Mutex<Lru<V>>,
    refresh: bool,
    key: u128,
    compute: impl FnOnce() -> Result<V, E>,
) -> Result<V, E> {
    if let Some(value) = lock(entries).get(key, refresh) {
        return Ok(value);
    }
    let value = compute()?;
    lock(entries).insert(key, value.clone());
    Ok(value)
}

// 128 bits from two differently seeded 64-bit hashes, so an accidental collision is not a
// practical concern.
fn digest(value: &impl Hash) -> u128 {
    let half = |seed: u8| {
        let mut hasher = DefaultHasher::new();
        hasher.write_u8(seed);
        value.hash(&mut hasher);
        u128::from(hasher.finish())
    };
    half(0) << 64 | half(1)
}

#[derive(Debug)]
struct Lru<V> {
    entries: HashMap<u128, (u64, V)>,
    cap: usize,
    clock: u64,
    hits: u64,
    misses: u64,
}

impl<V: Clone> Lru<V> {
    fn new(cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            cap,
            clock: 0,
            hits: 0,
            misses: 0,
        }
    }

    // `refresh` makes every lookup a miss
    fn get(&mut self, key: u128, refresh: bool) -> Option<V> {
        self.clock += 1;
        match self.entries.get_mut(&key) {
            Some((used, value)) if !refresh => {
                *used = self.clock;
                self.hits += 1;
                Some(value.clone())
            }
            _ => {
                self.misses += 1;
                None
            }
        }
    }

    // ponytail: evicting scans every entry; keep a recency list if the caps grow.
    fn insert(&mut self, key: u128, value: V) {
        self.clock += 1;
        if self.entries.len() >= self.cap
            && !self.entries.contains_key(&key)
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(key, _)| *key)
        {
            self.entries.remove(&oldest);
        }
        self.entries.insert(key, (self.clock, value));
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::{Lru, digest};

    #[test]
    fn the_least_recently_used_entry_is_evicted() {
        let mut lru = Lru::new(2);
        lru.insert(1, 'a');
        lru.insert(2, 'b');
        assert_eq!(lru.get(1, false), Some('a'));
        lru.insert(3, 'c');
        assert_eq!(lru.entries.len(), 2);
        assert_eq!(lru.get(2, false), None);
        assert_eq!(lru.get(1, false), Some('a'));
        // Replacing an entry evicts nothing
        lru.insert(3, 'd');
        assert_eq!(lru.get(3, false), Some('d'));
        assert_eq!(lru.get(1, false), Some('a'));
        assert_eq!(lru.get(1, true), None);
        assert_eq!((lru.hits, lru.misses), (4, 2));
    }

    #[test]
    fn a_digest_separates_its_parts() {
        assert_eq!(digest(&("ab", "c")), digest(&("ab", "c")));
        assert_ne!(digest(&("ab", "c")), digest(&("a", "bc")));
    }
}

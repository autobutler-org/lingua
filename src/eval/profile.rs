//! Where a run's fuel and heap go: `lingua run --trace` and `lingua check --profile-examples`.

use std::cmp::Reverse;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use super::FUEL;
use crate::tir::{Symbol, SymbolId};

/// What one function did, not counting the functions it called.
#[derive(Debug, Default, Clone, Copy)]
struct Counts {
    calls: u64,
    /// Calls that replaced their caller's frame, which `calls` does not count.
    tail_calls: u64,
    fuel: u64,
    /// Every byte it allocated, live or not.
    alloc: usize,
    /// The most live bytes in the whole heap while it was the running function.
    peak: usize,
}

/// One run's counts. Fuel is read only when the running function changes, so an untraced
/// run pays nothing per step.
#[derive(Debug, Default)]
pub(super) struct Profile {
    /// By index in `Code.fns`.
    counts: Vec<Counts>,
    /// The running function, its callers under it.
    stack: Vec<u32>,
    /// The fuel left when the running function last took over.
    fuel: u64,
}

impl Profile {
    pub fn new(fuel: u64) -> Self {
        Profile {
            fuel,
            ..Profile::default()
        }
    }

    fn running(&mut self) -> Option<&mut Counts> {
        self.counts.get_mut(*self.stack.last()? as usize)
    }

    /// Notes `live` bytes against the running function.
    pub fn observe(&mut self, live: usize) {
        if let Some(f) = self.running() {
            f.peak = f.peak.max(live);
        }
    }

    pub fn alloc(&mut self, bytes: usize, live: usize) {
        if let Some(f) = self.running() {
            f.alloc = f.alloc.saturating_add(bytes);
        }
        self.observe(live);
    }

    /// Charges the running function the steps since it took over.
    pub fn settle(&mut self, fuel: u64) {
        let used = self.fuel - fuel;
        self.fuel = fuel;
        if let Some(f) = self.running() {
            f.fuel += used;
        }
    }

    /// `fns[i]` starts running, as a tail call when `tail`.
    pub fn enter(&mut self, i: u32, tail: bool, live: usize) {
        self.stack.push(i);
        if self.counts.len() <= i as usize {
            self.counts.resize(i as usize + 1, Counts::default());
        }
        let f = &mut self.counts[i as usize];
        *(if tail {
            &mut f.tail_calls
        } else {
            &mut f.calls
        }) += 1;
        self.observe(live);
    }

    /// The running function's frame is gone.
    pub fn leave(&mut self) {
        self.stack.pop();
    }

    /// The table `run --trace` prints, most fuel first. `ids` is the function each index
    /// in `Code.fns` is.
    pub fn table(&self, symbols: &[Symbol], ids: &[SymbolId]) -> String {
        let mut rows: Vec<(Counts, String)> = self
            .counts
            .iter()
            .zip(ids)
            .filter(|(c, _)| c.calls + c.tail_calls > 0)
            .map(|(c, id)| {
                let symbol = &symbols[*id as usize];
                (*c, format!("{}.{}", symbol.module, symbol.name))
            })
            .collect();
        rows.sort_by(|(a, x), (b, y)| b.fuel.cmp(&a.fuel).then_with(|| x.cmp(y)));
        let fuel: u64 = rows.iter().map(|(c, _)| c.fuel).sum();
        let alloc = rows
            .iter()
            .fold(0_usize, |n, (c, _)| n.saturating_add(c.alloc));
        let peak = rows.iter().map(|(c, _)| c.peak).max().unwrap_or(0);
        let header = ["fuel", "calls", "tail calls", "alloc bytes", "peak live"];
        let cells = rows
            .into_iter()
            .map(|(c, name)| {
                let cells = [
                    c.fuel.to_string(),
                    c.calls.to_string(),
                    c.tail_calls.to_string(),
                    c.alloc.to_string(),
                    c.peak.to_string(),
                ];
                (cells, name)
            })
            .collect::<Vec<_>>();
        format!(
            "trace: {fuel} steps, {alloc} bytes allocated, {peak} bytes live at the peak\n{}",
            columns(header, "function", &cells)
        )
    }
}

// Right-aligned columns under `header`, then each row's name
pub(super) fn columns<const N: usize>(
    header: [&str; N],
    name: &str,
    rows: &[([String; N], String)],
) -> String {
    let widths: [usize; N] = std::array::from_fn(|i| {
        let cells = rows.iter().map(|(cells, _)| cells[i].len());
        cells.max().unwrap_or(0).max(header[i].len())
    });
    let mut out = String::new();
    let mut line = |cells: [&str; N], name: &str| {
        for (cell, width) in cells.iter().zip(widths) {
            let _ = write!(out, "{cell:>width$}  ");
        }
        out.push_str(name);
        out.push('\n');
    };
    line(header, name);
    for (cells, name) in rows {
        line(std::array::from_fn(|i| cells[i].as_str()), name);
    }
    out
}

/// The fuel one example or comptime root used. The order is the report's: most fuel first,
/// then by place.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RootCost {
    pub(super) fuel: Reverse<u64>,
    pub(super) path: String,
    pub(super) line: usize,
    pub(super) column: usize,
    pub(super) name: String,
}

/// Where a check records what each root cost, when `check::Options` has one.
pub type Costs = Arc<Mutex<Vec<RootCost>>>;

/// Rows [`examples_table`] prints.
const TOP: usize = 10;

/// The table `check --profile-examples` prints: the examples and comptime roots that used
/// the most fuel, against the limit each one has.
#[must_use]
pub fn examples_table(costs: &Costs) -> String {
    let mut costs = costs.lock().unwrap_or_else(PoisonError::into_inner).clone();
    costs.sort();
    // A module that `build.lf` imports is checked with it and again with the package
    costs.dedup();
    if costs.is_empty() {
        return "no example or comptime root ran\n".to_owned();
    }
    let rows: Vec<([String; 2], String)> = costs
        .iter()
        .take(TOP)
        .map(|c| {
            let name = format!("{}:{}:{} {}", c.path, c.line, c.column, c.name);
            let percent = c.fuel.0 * 100 / FUEL;
            ([c.fuel.0.to_string(), format!("{percent}%")], name)
        })
        .collect();
    let mut out = columns(["fuel", "of limit"], "example or comptime root", &rows);
    if costs.len() > TOP {
        let _ = writeln!(out, "{} more not shown", costs.len() - TOP);
    }
    out
}

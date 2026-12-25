//! Linear-scan register allocation after Poletto and Sarkar. An architecture's selection
//! describes each instruction as a [`Step`] and gets back where every virtual register lives.
//!
//! An interval is one range of positions from the first to the last point where its register is
//! live. Block liveness reaches a fixed point first, so a register that is live around a loop
//! covers the whole body. Whatever is live across a call lives in a callee-saved register or in
//! the frame. When registers run out, the value used least goes to the frame, where a use in a
//! loop counts ten times as much for each loop around it.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use crate::build::lir::{BlockId, VReg};
use crate::build::prog::Reg;

/// What one instruction, or a block's terminator, does to the virtual registers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// Read before `def` is written, so `def` may share a register with any of them.
    pub reads: Vec<VReg>,
    pub def: Option<VReg>,
    /// Clobbers every caller-saved register between the reads and the definition.
    pub call: bool,
}

/// A basic block: its instructions, the terminator last, and where that goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Steps {
    pub steps: Vec<Step>,
    pub targets: Vec<BlockId>,
}

/// Where a virtual register lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
    Reg(Reg),
    /// Word `n` of the frame.
    Slot(u32),
    /// A parameter that stays in the slot its caller passed it in.
    Param,
}

/// What an architecture has to give out.
#[derive(Clone, Copy, Debug)]
pub struct Registers<'a> {
    /// Taken in order, before any of `callee_saved`.
    pub caller_saved: &'a [Reg],
    /// What a callee must save before it uses them. A call leaves them as they were.
    pub callee_saved: &'a [Reg],
    /// How many parameters arrive in registers. The rest come in slots of their own.
    pub params: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Allocation {
    /// `None` for a register no step mentions.
    pub homes: Vec<Option<Home>>,
    /// The frame words that [`Home::Slot`] uses.
    pub slots: u32,
    /// The parameters that must be moved to their homes on entry.
    pub entry: Vec<VReg>,
}

// The positions where a virtual register is live, both ends included. Step `i` reads at `2i`
// and writes at `2i + 1`.
#[derive(Clone, Copy, Debug)]
struct Interval {
    v: VReg,
    start: usize,
    end: usize,
}

type Bits = Vec<u64>;

fn set(bits: &mut Bits, v: VReg) {
    bits[v as usize / 64] |= 1 << (v % 64);
}

fn clear(bits: &mut Bits, v: VReg) {
    bits[v as usize / 64] &= !(1 << (v % 64));
}

fn members(bits: &[u64]) -> impl Iterator<Item = VReg> + '_ {
    (0u32..).zip(bits).flat_map(|(word, &bits)| {
        (0..64)
            .filter(move |bit| bits >> bit & 1 == 1)
            .map(move |bit| 64 * word + bit)
    })
}

fn live_out(block: &Steps, live_in: &[Bits], empty: &Bits) -> Bits {
    let mut out = empty.clone();
    for target in &block.targets {
        for (word, bits) in out.iter_mut().zip(&live_in[*target as usize]) {
            *word |= bits;
        }
    }
    out
}

// One step backward over `live`
fn step_back(live: &mut Bits, step: &Step) {
    if let Some(v) = step.def {
        clear(live, v);
    }
    for v in &step.reads {
        set(live, *v);
    }
}

// The registers live at the start of each block
fn live_in(blocks: &[Steps], empty: &Bits) -> Vec<Bits> {
    let mut live_in = vec![empty.clone(); blocks.len()];
    loop {
        let mut changed = false;
        for (id, block) in blocks.iter().enumerate().rev() {
            let mut live = live_out(block, &live_in, empty);
            for step in block.steps.iter().rev() {
                step_back(&mut live, step);
            }
            if live != live_in[id] {
                live_in[id] = live;
                changed = true;
            }
        }
        if !changed {
            return live_in;
        }
    }
}

// How many loops each block is in. A loop is what reaches an edge back to its head without
// passing the head, and a back edge is one to a block still on the depth-first path.
fn loop_depths(blocks: &[Steps]) -> Vec<u32> {
    let mut from: Vec<Vec<usize>> = vec![Vec::new(); blocks.len()];
    for (id, block) in blocks.iter().enumerate() {
        for target in &block.targets {
            from[*target as usize].push(id);
        }
    }
    // Each head, and the blocks that jump back to it
    let mut loops: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut visited = vec![false; blocks.len()];
    let mut on_path = vec![false; blocks.len()];
    let mut path: Vec<(usize, usize)> = Vec::new();
    if !blocks.is_empty() {
        path.push((0, 0));
        (visited[0], on_path[0]) = (true, true);
    }
    while let Some((id, next)) = path.last_mut() {
        let id = *id;
        let Some(target) = blocks[id].targets.get(*next) else {
            on_path[id] = false;
            path.pop();
            continue;
        };
        *next += 1;
        let to = *target as usize;
        if on_path[to] {
            loops.entry(to).or_default().push(id);
        } else if !visited[to] {
            (visited[to], on_path[to]) = (true, true);
            path.push((to, 0));
        }
    }
    let mut depths = vec![0; blocks.len()];
    for (head, mut work) in loops {
        let mut inside = vec![false; blocks.len()];
        inside[head] = true;
        while let Some(id) = work.pop() {
            if !std::mem::replace(&mut inside[id], true) {
                work.extend(&from[id]);
            }
        }
        for (depth, inside) in depths.iter_mut().zip(inside) {
            *depth += u32::from(inside);
        }
    }
    depths
}

/// Finds a home for each of the `vregs` virtual registers in `blocks`, the first `params` of
/// which are defined on entry to block 0. `wants` names the register each would rather have.
#[must_use]
pub fn allocate(
    blocks: &[Steps],
    params: u32,
    vregs: u32,
    registers: &Registers,
    wants: &[Option<Reg>],
) -> Allocation {
    let count = vregs as usize;
    let empty: Bits = vec![0; count.div_ceil(64)];
    let live_in = live_in(blocks, &empty);

    let mut ranges: Vec<Option<(usize, usize)>> = vec![None; count];
    let mut extend = |v: VReg, at: usize| {
        let (start, end) = ranges[v as usize].unwrap_or((at, at));
        ranges[v as usize] = Some((start.min(at), end.max(at)));
    };
    let mut values = Values {
        crosses_call: vec![false; count],
        weights: vec![0; count],
        wants,
        hints: vec![None; count],
    };
    let depths = loop_depths(blocks);
    let mut first = 0;
    for (id, block) in blocks.iter().enumerate() {
        let mut live = live_out(block, &live_in, &empty);
        for v in members(&live_in[id]) {
            extend(v, 2 * first);
        }
        for v in members(&live) {
            extend(v, 2 * (first + block.steps.len()) - 1);
        }
        let weight = 10u64.pow(depths[id].min(6));
        for (i, step) in block.steps.iter().enumerate().rev() {
            for v in step.reads.iter().chain(&step.def) {
                values.weights[*v as usize] += weight;
            }
            let at = 2 * (first + i);
            if let Some(v) = step.def {
                extend(v, at + 1);
                clear(&mut live, v);
                if values.hints[v as usize].is_none() {
                    values.hints[v as usize] = step.reads.first().copied();
                }
            }
            if step.call {
                for v in members(&live) {
                    values.crosses_call[v as usize] = true;
                }
            }
            for v in &step.reads {
                extend(*v, at);
            }
            step_back(&mut live, step);
        }
        first += block.steps.len();
    }
    let mut intervals: Vec<Interval> = (0u32..)
        .zip(&ranges)
        .filter_map(|(v, range)| range.map(|(start, end)| Interval { v, start, end }))
        .collect();
    intervals.sort_by_key(|interval| (interval.start, interval.v));

    let mut homes = vec![None; count];
    scan(&intervals, registers, &values, &mut homes);
    let in_slots = registers.params.min(params)..params;
    let slots = assign_slots(&intervals, &in_slots, &mut homes);
    let entry = blocks.first().map_or_else(Vec::new, |_| {
        members(&live_in[0])
            .filter(|v| *v < params && homes[*v as usize] != Some(Home::Param))
            .collect()
    });
    Allocation {
        homes,
        slots,
        entry,
    }
}

// What the scan needs to know of each virtual register, besides when it is live
struct Values<'a> {
    crosses_call: Vec<bool>,
    /// Its reads and definitions, ten times as many for each loop around them.
    weights: Vec<u64>,
    wants: &'a [Option<Reg>],
    /// The register each one is first computed from, whose register it takes when it can.
    hints: Vec<Option<VReg>>,
}

// Poletto and Sarkar's scan, except that the interval used least is spilled, and among equals
// the one that ends last. An interval that gets no register is left as `Home::Param` for
// `assign_slots`.
fn scan(
    intervals: &[Interval],
    registers: &Registers,
    values: &Values,
    homes: &mut [Option<Home>],
) {
    let order = [registers.caller_saved, registers.callee_saved].concat();
    let allowed = |v: VReg, reg: Reg| {
        !values.crosses_call[v as usize] || registers.callee_saved.contains(&reg)
    };
    let cost = |interval: &Interval| (values.weights[interval.v as usize], Reverse(interval.end));
    let mut free: Vec<Reg> = order.clone();
    let mut active: Vec<(Interval, Reg)> = Vec::new();
    for interval in intervals {
        let v = interval.v;
        active.retain(|(other, reg)| {
            let live = other.end >= interval.start;
            if !live {
                free.push(*reg);
            }
            live
        });
        free.sort_by_key(|reg| order.iter().position(|r| r == reg));
        let hinted = values.hints[v as usize]
            .and_then(|hint| homes[hint as usize])
            .and_then(|home| match home {
                Home::Reg(reg) => Some(reg),
                _ => None,
            });
        let reg = [values.wants[v as usize], hinted]
            .into_iter()
            .flatten()
            .chain(free.iter().copied())
            .find(|reg| free.contains(reg) && allowed(v, *reg));
        let reg = if let Some(reg) = reg {
            free.retain(|other| *other != reg);
            Some(reg)
        } else {
            let least = (0..active.len())
                .filter(|&i| allowed(v, active[i].1))
                .min_by_key(|&i| cost(&active[i].0))
                .filter(|&i| cost(&active[i].0) < cost(interval));
            least.map(|i| {
                let (spilled, reg) = active.swap_remove(i);
                homes[spilled.v as usize] = Some(Home::Param);
                reg
            })
        };
        homes[v as usize] = Some(reg.map_or(Home::Param, Home::Reg));
        active.extend(reg.map(|reg| (*interval, reg)));
    }
}

// Gives each spilled register that is not in `in_slots`, the parameters that already have one, a
// frame word, which intervals that do not
// overlap share. Returns how many words that takes.
fn assign_slots(intervals: &[Interval], in_slots: &Range<VReg>, homes: &mut [Option<Home>]) -> u32 {
    let mut slots = 0;
    let mut free: BTreeSet<Reverse<u32>> = BTreeSet::new();
    let mut active: BTreeSet<(usize, u32)> = BTreeSet::new();
    for interval in intervals {
        let home = &mut homes[interval.v as usize];
        if in_slots.contains(&interval.v) || *home != Some(Home::Param) {
            continue;
        }
        while let Some(&(end, slot)) = active.first()
            && end < interval.start
        {
            active.pop_first();
            free.insert(Reverse(slot));
        }
        let slot = free.pop_last().map_or_else(
            || {
                slots += 1;
                slots - 1
            },
            |Reverse(slot)| slot,
        );
        active.insert((interval.end, slot));
        *home = Some(Home::Slot(slot));
    }
    slots
}

#[cfg(test)]
#[path = "regalloc_tests.rs"]
mod tests;

//! Linear-scan register allocation after Poletto and Sarkar. An architecture's selection
//! describes each instruction as a [`Step`] and gets back where every virtual register lives.
//!
//! An interval is one range of positions from the first to the last point where its register is
//! live. Block liveness reaches a fixed point first, so a register that is live around a loop
//! covers the whole body. Every register is caller-saved, so whatever is live across a call
//! lives in the frame.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use crate::build::lir::{BlockId, VReg};
use crate::build::prog::Reg;

/// What one instruction, or a block's terminator, does to the virtual registers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// Read before `def` is written, so `def` may share a register with any of them.
    pub reads: Vec<VReg>,
    pub def: Option<VReg>,
    /// Clobbers every register between the reads and the definition.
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

#[derive(Debug, PartialEq, Eq)]
pub struct Allocation {
    /// `None` for a register no step mentions.
    pub homes: Vec<Option<Home>>,
    /// The frame words that [`Home::Slot`] uses.
    pub slots: u32,
    /// The parameters that must be in their registers on entry.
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

/// Finds a home for each of the `vregs` virtual registers in `blocks`, the first `params` of
/// which are defined on entry to block 0. It takes registers from `registers`, in order.
#[must_use]
pub fn allocate(blocks: &[Steps], params: u32, vregs: u32, registers: &[Reg]) -> Allocation {
    let count = vregs as usize;
    let empty: Bits = vec![0; count.div_ceil(64)];
    let live_in = live_in(blocks, &empty);

    let mut ranges: Vec<Option<(usize, usize)>> = vec![None; count];
    let mut extend = |v: VReg, at: usize| {
        let (start, end) = ranges[v as usize].unwrap_or((at, at));
        ranges[v as usize] = Some((start.min(at), end.max(at)));
    };
    let mut crosses_call = vec![false; count];
    // The register each one is first computed from, whose register it takes when it can
    let mut hints: Vec<Option<VReg>> = vec![None; count];
    let mut first = 0;
    for (id, block) in blocks.iter().enumerate() {
        let mut live = live_out(block, &live_in, &empty);
        for v in members(&live_in[id]) {
            extend(v, 2 * first);
        }
        for v in members(&live) {
            extend(v, 2 * (first + block.steps.len()) - 1);
        }
        for (i, step) in block.steps.iter().enumerate().rev() {
            let at = 2 * (first + i);
            if let Some(v) = step.def {
                extend(v, at + 1);
                clear(&mut live, v);
                if hints[v as usize].is_none() {
                    hints[v as usize] = step.reads.first().copied();
                }
            }
            if step.call {
                for v in members(&live) {
                    crosses_call[v as usize] = true;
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

    let (in_frame, in_registers): (Vec<Interval>, Vec<Interval>) = intervals
        .iter()
        .partition(|interval| crosses_call[interval.v as usize]);
    let mut homes = vec![None; count];
    for interval in in_frame {
        homes[interval.v as usize] = Some(Home::Param);
    }
    scan(&in_registers, registers, &hints, &mut homes);
    let slots = assign_slots(&intervals, params, &mut homes);
    let entry = blocks.first().map_or_else(Vec::new, |_| {
        members(&live_in[0])
            .filter(|v| *v < params && matches!(homes[*v as usize], Some(Home::Reg(_))))
            .collect()
    });
    Allocation {
        homes,
        slots,
        entry,
    }
}

// Poletto and Sarkar's scan. An interval that gets no register is left as `Home::Param` for
// `assign_slots`.
// ponytail: spills whatever ends last, however hot it is; weigh by loop depth if a benchmark
// shows an inner loop paying for it.
fn scan(
    intervals: &[Interval],
    registers: &[Reg],
    hints: &[Option<VReg>],
    homes: &mut [Option<Home>],
) {
    let mut free: Vec<Reg> = registers.to_vec();
    // By where they end, then register
    let mut active: BTreeSet<(usize, VReg, Reg)> = BTreeSet::new();
    for interval in intervals {
        while let Some(&(end, _, reg)) = active.first()
            && end < interval.start
        {
            active.pop_first();
            free.push(reg);
        }
        free.sort_by_key(|reg| registers.iter().position(|r| r == reg));
        let hinted = hints[interval.v as usize]
            .and_then(|hint| homes[hint as usize])
            .and_then(|home| free.iter().position(|reg| home == Home::Reg(*reg)));
        let reg = if free.is_empty() {
            match active.last().copied() {
                Some(last) if last.0 > interval.end => {
                    active.pop_last();
                    homes[last.1 as usize] = Some(Home::Param);
                    Some(last.2)
                }
                _ => None,
            }
        } else {
            Some(free.remove(hinted.unwrap_or(0)))
        };
        homes[interval.v as usize] = Some(reg.map_or(Home::Param, Home::Reg));
        if let Some(reg) = reg {
            active.insert((interval.end, interval.v, reg));
        }
    }
}

// Gives each spilled register that is not a parameter a frame word, which intervals that do not
// overlap share. Returns how many words that takes.
fn assign_slots(intervals: &[Interval], params: u32, homes: &mut [Option<Home>]) -> u32 {
    let mut slots = 0;
    let mut free: BTreeSet<Reverse<u32>> = BTreeSet::new();
    let mut active: BTreeSet<(usize, u32)> = BTreeSet::new();
    for interval in intervals {
        let home = &mut homes[interval.v as usize];
        if interval.v < params || *home != Some(Home::Param) {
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

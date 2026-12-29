//! Interval analysis over LIR, and the overflow and division checks it makes redundant.
//!
//! A forward abstract interpretation gives every register an inclusive range at every point.
//! Facts come from constants, parameter types (`LirFn.param_ranges`), the operand ranges of
//! checked arithmetic (`Site.operands`), the ops themselves, and the comparison a branch
//! tests. A block the analysis finds unreachable is left as it is.

use std::collections::HashMap;
use std::mem;

use super::div;
use crate::build::lir::{BinOp, BlockId, ChkOp, CmpOp, Division, Inst, LirFn, Site, Term, VReg};

/// How often a loop header's ranges may grow before a bound that still moves is given up.
const GROWTH: u32 = 2;
/// The most ranges (blocks times registers) to keep.
// ponytail: a function past this keeps its checks; a sparse state is the upgrade.
const MAX_RANGES: usize = 1 << 20;

/// `lo..=hi`, never empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval {
    pub lo: i64,
    pub hi: i64,
}

impl Interval {
    pub const TOP: Interval = Interval::new(i64::MIN, i64::MAX);

    pub const fn new(lo: i64, hi: i64) -> Interval {
        Interval { lo, hi }
    }

    pub fn constant(self) -> Option<i64> {
        (self.lo == self.hi).then_some(self.lo)
    }

    pub fn contains(self, n: i64) -> bool {
        self.lo <= n && n <= self.hi
    }

    fn join(self, other: Interval) -> Interval {
        Interval::new(self.lo.min(other.lo), self.hi.max(other.hi))
    }

    // `None` when they have nothing in common
    fn meet(self, other: Interval) -> Option<Interval> {
        let (lo, hi) = (self.lo.max(other.lo), self.hi.min(other.hi));
        (lo <= hi).then_some(Interval::new(lo, hi))
    }

    // `self`, except that a bound which moved in `next` goes to its extreme
    fn widen(self, next: Interval) -> Interval {
        let lo = if next.lo < self.lo { i64::MIN } else { self.lo };
        let hi = if next.hi > self.hi { i64::MAX } else { self.hi };
        Interval::new(lo, hi)
    }

    // Without `n`, if it is a bound
    fn without(self, n: i64) -> Option<Interval> {
        match (self.lo == n, self.hi == n) {
            (true, true) => None,
            (true, false) => Some(Interval::new(n + 1, self.hi)),
            (false, true) => Some(Interval::new(self.lo, n - 1)),
            (false, false) => Some(self),
        }
    }

    // The part below `n`
    fn below(self, n: i64) -> Option<Interval> {
        self.meet(Interval::new(i64::MIN, n.checked_sub(1)?))
    }

    // The part above `n`
    fn above(self, n: i64) -> Option<Interval> {
        self.meet(Interval::new(n.checked_add(1)?, i64::MAX))
    }

    // The exact results `(lo, hi)`, if none leaves `i64`
    fn exact((lo, hi): (i128, i128)) -> Option<Interval> {
        Some(Interval::new(lo.try_into().ok()?, hi.try_into().ok()?))
    }

    // The exact results `(lo, hi)` that survive an overflow check
    fn checked((lo, hi): (i128, i128)) -> Interval {
        let clamp = |n: i128| i64::try_from(n).unwrap_or(if n < 0 { i64::MIN } else { i64::MAX });
        Interval::new(clamp(lo), clamp(hi))
    }
}

// The least and greatest of `op` on the bounds of `a` and `b`: the range of an op monotone in
// each operand
fn corners(a: Interval, b: Interval, op: fn(i128, i128) -> i128) -> (i128, i128) {
    let at = |x: i64, y: i64| op(x.into(), y.into());
    let all = [
        at(a.lo, b.lo),
        at(a.lo, b.hi),
        at(a.hi, b.lo),
        at(a.hi, b.hi),
    ];
    all.iter()
        .fold((all[0], all[0]), |(lo, hi), &n| (lo.min(n), hi.max(n)))
}

// The exact results of `+`, `-`, or `*`
fn exact(op: ChkOp, a: Interval, b: Interval) -> (i128, i128) {
    corners(
        a,
        b,
        match op {
            ChkOp::Add => |x, y| x + y,
            ChkOp::Sub => |x, y| x - y,
            _ => |x, y| x * y,
        },
    )
}

// Truncating division is monotone in each operand while the divisor keeps its sign
fn quotient(a: Interval, b: Interval) -> Interval {
    [b.below(0), b.above(0)]
        .into_iter()
        .flatten()
        .map(|b| Interval::checked(corners(a, b, |x, y| x / y)))
        .reduce(Interval::join)
        .unwrap_or(Interval::TOP)
}

// The sign of the dividend, and smaller than both operands
fn remainder(a: Interval, b: Interval) -> Interval {
    let most = i128::from(b.lo).abs().max(i128::from(b.hi).abs()) - 1;
    let most = i64::try_from(most.max(0)).unwrap_or(i64::MAX);
    Interval::new(
        if a.lo >= 0 { 0 } else { a.lo.max(-most) },
        if a.hi <= 0 { 0 } else { a.hi.min(most) },
    )
}

fn divide(division: Division, a: Interval, b: Interval) -> Interval {
    if division.rem {
        remainder(a, b)
    } else {
        quotient(a, b)
    }
}

fn unchecked(op: BinOp, a: Interval, b: Interval) -> Interval {
    let natural = a.lo >= 0 && b.lo >= 0;
    let wrapping = |op| Interval::exact(exact(op, a, b));
    let shift = b.constant().map(|k| k & 63);
    let result = match op {
        BinOp::Add => wrapping(ChkOp::Add),
        BinOp::Sub => wrapping(ChkOp::Sub),
        BinOp::Mul => wrapping(ChkOp::Mul),
        BinOp::And => match (a.lo >= 0, b.lo >= 0) {
            (true, true) => Some(Interval::new(0, a.hi.min(b.hi))),
            (true, false) => Some(Interval::new(0, a.hi)),
            (false, true) => Some(Interval::new(0, b.hi)),
            (false, false) => None,
        },
        BinOp::Shr => match shift {
            Some(k) if a.lo >= 0 => Some(Interval::new(a.lo >> k, a.hi >> k)),
            Some(k) if k > 0 => Some(Interval::new(0, (u64::MAX >> k).cast_signed())),
            _ => (a.lo >= 0).then_some(Interval::new(0, a.hi)),
        },
        BinOp::Sar => Some(match shift {
            Some(k) => Interval::new(a.lo >> k, a.hi >> k),
            None => Interval::new(a.lo.min(0), a.hi.max(-1)),
        }),
        BinOp::SDiv => Some(quotient(a, b)),
        BinOp::SRem => Some(remainder(a, b)),
        BinOp::UDiv => natural.then(|| quotient(a, b)),
        BinOp::URem => natural.then(|| remainder(a, b)),
        BinOp::SMulH => Interval::exact(corners(a, b, |x, y| (x * y) >> 64)),
        BinOp::Or | BinOp::Shl => None,
    };
    result.unwrap_or(Interval::TOP)
}

type State = Vec<Interval>;

// The state at one point of a block
struct Walk<'a> {
    sites: &'a [Site],
    values: State,
    /// The comparisons made so far whose registers all still hold what they held.
    tests: HashMap<VReg, (CmpOp, VReg, VReg)>,
}

impl<'a> Walk<'a> {
    fn new(sites: &'a [Site], values: State) -> Walk<'a> {
        Walk {
            sites,
            values,
            tests: HashMap::new(),
        }
    }

    fn get(&self, v: VReg) -> Interval {
        self.values[v as usize]
    }

    // Operand `index` of the arithmetic at `site`, which its type also bounds
    fn operand(&self, v: VReg, site: u32, index: usize) -> Interval {
        let known = self.get(v);
        self.sites
            .get(site as usize)
            .and_then(|site| site.operands.get(index))
            .and_then(|&(lo, hi)| known.meet(Interval::new(lo, hi)))
            .unwrap_or(known)
    }

    // The operands of arithmetic; anything else has none
    fn operands(&self, inst: &Inst) -> (Interval, Interval) {
        match *inst {
            Inst::Bin(_, _, a, b) => (self.get(a), self.get(b)),
            Inst::Chk(_, _, a, b, site) => (self.operand(a, site, 0), self.operand(b, site, 1)),
            Inst::Neg(_, a, site) => (self.operand(a, site, 0), Interval::TOP),
            _ => (Interval::TOP, Interval::TOP),
        }
    }

    fn step(&mut self, inst: &Inst) {
        let (a, b) = self.operands(inst);
        let (v, value) = match *inst {
            Inst::Const(v, n) => (v, Interval::new(n, n)),
            Inst::Move(v, from) => (v, self.get(from)),
            Inst::Load8(v, ..) => (v, Interval::new(0, 255)),
            Inst::Cmp(_, v, ..) => (v, Interval::new(0, 1)),
            Inst::Bin(op, v, ..) => (v, unchecked(op, a, b)),
            Inst::Chk(op, v, ..) => match op.division() {
                Some(division) => (v, divide(division, a, b)),
                None => (v, Interval::checked(exact(op, a, b))),
            },
            Inst::Neg(v, ..) => (v, Interval::checked((-i128::from(a.hi), -i128::from(a.lo)))),
            Inst::Addr(v, _) | Inst::Load(v, ..) | Inst::Call(Some(v), ..) => (v, Interval::TOP),
            Inst::Store(..) | Inst::Store8(..) | Inst::Call(None, ..) => return,
        };
        self.tests
            .retain(|test, (_, a, b)| ![*test, *a, *b].contains(&v));
        if let Inst::Cmp(op, _, a, b) = *inst
            && v != a
            && v != b
        {
            self.tests.insert(v, (op, a, b));
        }
        self.values[v as usize] = value;
    }

    // The blocks `term` can go to, each with the state it starts in
    fn edges(self, term: &Term) -> Vec<(BlockId, State)> {
        match *term {
            Term::Jump(to) => vec![(to, self.values)],
            Term::Branch(test, then, otherwise) => [(then, true), (otherwise, false)]
                .into_iter()
                .filter_map(|(to, taken)| Some((to, self.assuming(test, taken)?)))
                .collect(),
            Term::Ret(_) | Term::Raise(..) | Term::TailCall(..) => vec![],
        }
    }

    // The state where `test` came out as `taken`; `None` if it cannot
    fn assuming(&self, test: VReg, taken: bool) -> Option<State> {
        let mut values = self.values.clone();
        if let Some(&(op, a, b)) = self.tests.get(&test) {
            let op = if taken { Some(op) } else { negated(op) };
            if let Some(op) = op {
                let (x, y) = compared(op, self.get(a), self.get(b))?;
                values[a as usize] = x;
                values[b as usize] = y;
            }
        }
        Some(values)
    }
}

// The comparison that holds when `op` does not. There is no unsigned `>=`.
fn negated(op: CmpOp) -> Option<CmpOp> {
    Some(match op {
        CmpOp::Eq => CmpOp::Ne,
        CmpOp::Ne => CmpOp::Eq,
        CmpOp::Lt => CmpOp::Ge,
        CmpOp::Le => CmpOp::Gt,
        CmpOp::Gt => CmpOp::Le,
        CmpOp::Ge => CmpOp::Lt,
        CmpOp::ULt => return None,
    })
}

// `a` and `b` where `a op b` holds; `None` where it cannot
fn compared(op: CmpOp, a: Interval, b: Interval) -> Option<(Interval, Interval)> {
    let without = |x: Interval, y: Interval| match y.constant() {
        Some(n) => x.without(n),
        None => Some(x),
    };
    let swapped = |(b, a)| (a, b);
    match op {
        CmpOp::Eq => a.meet(b).map(|both| (both, both)),
        CmpOp::Ne => Some((without(a, b)?, without(b, a)?)),
        CmpOp::Lt => Some((a.below(b.hi)?, b.above(a.lo)?)),
        CmpOp::Le => Some((
            a.meet(Interval::new(i64::MIN, b.hi))?,
            b.meet(Interval::new(a.lo, i64::MAX))?,
        )),
        CmpOp::Gt => compared(CmpOp::Lt, b, a).map(swapped),
        CmpOp::Ge => compared(CmpOp::Le, b, a).map(swapped),
        // Below a bound with no sign bit, `a` has none either
        CmpOp::ULt if b.lo >= 0 => Some((a.meet(Interval::new(0, b.hi))?.below(b.hi)?, b)),
        CmpOp::ULt => Some((a, b)),
    }
}

// The reachable blocks, each before its successors unless the edge goes back
fn reverse_postorder(function: &mut LirFn) -> Vec<BlockId> {
    let targets: Vec<Vec<BlockId>> = function
        .blocks
        .iter_mut()
        .map(|block| block.term.targets_mut().into_iter().map(|to| *to).collect())
        .collect();
    let mut seen = vec![false; targets.len()];
    seen[0] = true;
    let mut order = Vec::new();
    let mut path = vec![(0, 0)];
    while let Some((id, next)) = path.last_mut() {
        if let Some(&to) = targets[*id as usize].get(*next) {
            *next += 1;
            if !mem::replace(&mut seen[to as usize], true) {
                path.push((to, 0));
            }
        } else {
            order.push(*id);
            path.pop();
        }
    }
    order.reverse();
    order
}

// The state each block starts in; `None` for a block no path reaches
fn analyze(function: &mut LirFn, sites: &[Site]) -> Vec<Option<State>> {
    let order = reverse_postorder(function);
    let mut position = vec![0; function.blocks.len()];
    for (at, id) in order.iter().enumerate() {
        position[*id as usize] = at;
    }
    // Every cycle has an edge that does not go forward in `order`
    let mut header = vec![false; function.blocks.len()];
    for id in &order {
        for to in function.blocks[*id as usize].term.targets_mut() {
            header[*to as usize] |= position[*to as usize] <= position[*id as usize];
        }
    }
    // A jump to the entry block is a self tail call, whose arguments have the parameters' types
    let params: Vec<(usize, Interval)> = function
        .param_ranges
        .iter()
        .enumerate()
        .filter_map(|(v, range)| range.map(|(lo, hi)| (v, Interval::new(lo, hi))))
        .collect();
    let enter = |state: &mut State| {
        for &(v, range) in &params {
            state[v] = state[v].meet(range).unwrap_or(range);
        }
    };

    let mut starts: Vec<Option<State>> = vec![None; function.blocks.len()];
    let mut entry = vec![Interval::TOP; function.vregs as usize];
    enter(&mut entry);
    starts[0] = Some(entry);
    let mut pending = vec![false; function.blocks.len()];
    pending[0] = true;
    let mut growth = vec![0; function.blocks.len()];
    while pending.contains(&true) {
        for &id in &order {
            if !mem::take(&mut pending[id as usize]) {
                continue;
            }
            let Some(start) = starts[id as usize].clone() else {
                continue;
            };
            let block = &function.blocks[id as usize];
            let mut walk = Walk::new(sites, start);
            block.insts.iter().for_each(|inst| walk.step(inst));
            for (to, state) in walk.edges(&block.term) {
                let to = to as usize;
                let Some(old) = &starts[to] else {
                    starts[to] = Some(state);
                    pending[to] = true;
                    continue;
                };
                let widen = header[to] && growth[to] >= GROWTH;
                let mut new: State = old
                    .iter()
                    .zip(state)
                    .map(|(old, next)| {
                        let joined = old.join(next);
                        if widen { old.widen(joined) } else { joined }
                    })
                    .collect();
                if to == 0 {
                    enter(&mut new);
                }
                if new != *old {
                    growth[to] += 1;
                    pending[to] = true;
                    starts[to] = Some(new);
                }
            }
        }
    }
    starts
}

/// The instructions a rule puts in place of one. It may define registers of its own.
pub struct Emit {
    insts: Vec<Inst>,
    vregs: u32,
}

impl Emit {
    pub fn push(&mut self, inst: Inst) {
        self.insts.push(inst);
    }

    fn fresh(&mut self) -> VReg {
        self.vregs += 1;
        self.vregs - 1
    }

    pub fn konst(&mut self, n: i64) -> VReg {
        let v = self.fresh();
        self.push(Inst::Const(v, n));
        v
    }

    pub fn bin(&mut self, op: BinOp, a: VReg, b: VReg) -> VReg {
        let v = self.fresh();
        self.push(Inst::Bin(op, v, a, b));
        v
    }

    /// `a op n` against a constant.
    pub fn bin_imm(&mut self, op: BinOp, a: VReg, n: i64) -> VReg {
        let k = self.konst(n);
        self.bin(op, a, k)
    }
}

/// Given an instruction and its operands' ranges, emits what replaces it, or emits nothing and
/// returns false to keep it.
pub type Rule = fn(&Inst, Interval, Interval, &mut Emit) -> bool;

/// Applies `rule` to every instruction a path reaches.
pub fn rewrite(function: &mut LirFn, sites: &[Site], rule: Rule) {
    if function.blocks.len() * function.vregs as usize > MAX_RANGES {
        return;
    }
    let starts = analyze(function, sites);
    let mut emit = Emit {
        insts: Vec::new(),
        vregs: function.vregs,
    };
    for (block, start) in function.blocks.iter_mut().zip(starts) {
        let Some(start) = start else { continue };
        let mut walk = Walk::new(sites, start);
        for inst in mem::take(&mut block.insts) {
            let (a, b) = walk.operands(&inst);
            walk.step(&inst);
            if !rule(&inst, a, b, &mut emit) {
                emit.push(inst);
            }
        }
        block.insts = mem::take(&mut emit.insts);
    }
    function.vregs = emit.vregs;
}

/// Drops the checks that cannot fail.
pub fn run(function: &mut LirFn, sites: &[Site]) {
    rewrite(function, sites, drop_checks);
}

#[allow(clippy::many_single_char_names)]
fn drop_checks(inst: &Inst, x: Interval, y: Interval, emit: &mut Emit) -> bool {
    match *inst {
        Inst::Neg(v, a, _) if x.lo > i64::MIN => {
            let zero = emit.konst(0);
            emit.push(Inst::Bin(BinOp::Sub, v, zero, a));
        }
        Inst::Chk(op, v, a, b, site) => {
            let Some(checks) = op.division() else {
                if Interval::exact(exact(op, x, y)).is_none() {
                    return false;
                }
                let op = match op {
                    ChkOp::Add => BinOp::Add,
                    ChkOp::Sub => BinOp::Sub,
                    _ => BinOp::Mul,
                };
                emit.push(Inst::Bin(op, v, a, b));
                return true;
            };
            let left = Division {
                zero: checks.zero && y.contains(0),
                overflow: checks.overflow && x.contains(i64::MIN) && y.contains(-1),
                ..checks
            };
            if let Some(op) = left.op() {
                emit.push(Inst::Chk(op, v, a, b, site));
            } else if !div::by_natural_power(left.rem, v, a, (x, y), emit) {
                // Reduced here, before inlining loses the range of a parameter
                let op = if left.rem { BinOp::SRem } else { BinOp::SDiv };
                emit.push(Inst::Bin(op, v, a, b));
            }
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
#[path = "range_tests.rs"]
mod tests;

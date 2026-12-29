//! Reference counting (docs/build.md, Memory): every heap register owns one reference while it
//! is live, and none once it is dead. A last use hands the reference on or drops it, and any
//! earlier use that needs one of its own counts it first. So nothing is counted for a value
//! that is only passed along, and `join` sees one owner for a list nothing else reads.
//!
//! The pass runs on LIR as lowering leaves it. Besides the facts in `opt`, it relies on:
//! `LirFn.heap` names every register that holds a heap pointer; an address inside a list is
//! computed by `Add` just before the `Load` that reads it; and the moves into its arguments
//! in a block that ends in `TailCall` hand them to the callee.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::mem;

use super::constprop::single_definitions;
use crate::build::lir::{
    BinOp, Block, BlockId, Children, CmpOp, FnBuilder, Inst, LirFn, LirProgram, Shape, ShapeId,
    Term, VReg,
};
use crate::build::runtime::{self, COUNT, SIZE};

/// Counts references in every function with a `heap`, and adds the drop functions they call.
pub fn run(program: &mut LirProgram) {
    let drops = Drops::new(&program.shapes);
    let mut called = BTreeSet::new();
    for function in &mut program.functions {
        if !function.heap.is_empty() {
            count(function, &drops, &mut called);
        }
    }
    program.functions.extend(drops.functions(called));
}

// The function that drops each shape
struct Drops<'a> {
    shapes: &'a [Shape],
    /// The shapes that can contain each other, by the first of them. A lone shape that cannot
    /// contain itself is not here.
    cycles: BTreeMap<ShapeId, Vec<ShapeId>>,
    /// The first shape of each shape's cycle.
    first: HashMap<ShapeId, ShapeId>,
}

impl Shape {
    fn child_shapes(&self) -> Vec<ShapeId> {
        match &self.children {
            Children::Fields(fields) => fields.iter().map(|&(_, shape)| shape).collect(),
            Children::Elems(shape) => vec![*shape],
            Children::Payload(variants) => variants.iter().map(|&(_, shape)| shape).collect(),
        }
    }
}

impl<'a> Drops<'a> {
    fn new(shapes: &'a [Shape]) -> Drops<'a> {
        let reach: Vec<HashSet<ShapeId>> = shapes
            .iter()
            .map(|shape| {
                let mut seen = HashSet::new();
                let mut work = shape.child_shapes();
                while let Some(id) = work.pop() {
                    if seen.insert(id) {
                        work.extend(shapes[id as usize].child_shapes());
                    }
                }
                seen
            })
            .collect();
        let mut cycles: BTreeMap<ShapeId, Vec<ShapeId>> = BTreeMap::new();
        let mut first = HashMap::new();
        for (id, reached) in (0..).zip(&reach) {
            if reached.contains(&id) {
                let head = *reached
                    .iter()
                    .filter(|&&other| reach[other as usize].contains(&id))
                    .min()
                    .unwrap_or(&id);
                cycles.entry(head).or_default().push(id);
                first.insert(id, head);
            }
        }
        Drops {
            shapes,
            cycles,
            first,
        }
    }

    // A shape's place in its cycle
    fn tag(&self, shape: ShapeId) -> Option<(ShapeId, i64)> {
        let head = *self.first.get(&shape)?;
        let place = self.cycles[&head].iter().position(|&id| id == shape)?;
        Some((head, i64::try_from(place).ok()?))
    }

    // The call that drops `v`, and the constant to define first when it takes a tag.
    // `called` collects the functions to write.
    fn call(
        &self,
        v: VReg,
        shape: ShapeId,
        fresh: impl FnOnce() -> VReg,
        called: &mut BTreeSet<ShapeId>,
    ) -> Vec<Inst> {
        let call = |name: String, args| Inst::Call(None, name, args);
        if self.shapes[shape as usize].child_shapes().is_empty() {
            return vec![call("rt.drop".to_owned(), vec![v])];
        }
        let (head, tag) = self.tag(shape).map_or((shape, None), |(h, t)| (h, Some(t)));
        called.insert(head);
        let name = format!("rt.drop.{}", self.shapes[head as usize].name);
        match tag {
            None => vec![call(name, vec![v])],
            Some(tag) => {
                let k = fresh();
                vec![Inst::Const(k, tag), call(name, vec![v, k])]
            }
        }
    }

    // The drop functions in `called`, and the ones those call
    fn functions(&self, mut called: BTreeSet<ShapeId>) -> Vec<LirFn> {
        let mut written = BTreeMap::new();
        while let Some(shape) = called.pop_first() {
            if written.contains_key(&shape) {
                continue;
            }
            let function = match self.cycles.get(&shape) {
                Some(cycle) => self.cycle(shape, cycle, &mut called),
                None => self.single(shape, &mut called),
            };
            written.insert(shape, function);
        }
        written.into_values().collect()
    }

    // rt.drop.<type>(ptr)
    // ponytail: a call per level of nesting, on the nosplit reserve; a program needs types
    // nested hundreds deep, none recursive, to exhaust it.
    fn single(&self, shape: ShapeId, called: &mut BTreeSet<ShapeId>) -> LirFn {
        let of = &self.shapes[shape as usize];
        let mut b = FnBuilder::new(&format!("rt.drop.{}", of.name), 1, None);
        runtime::dec(&mut b, 0, |b| {
            each_child(b, 0, of, |b, child, shape| {
                self.drop_child(b, child, shape, called);
            });
            b.call_void("rt.free", &[0]);
        });
        b.ret(None);
        b.finish()
    }

    // rt.drop.<first type>(ptr, tag) for types that contain each other. A value can be as deep
    // as the heap allows, so dead blocks wait on a list instead of the stack: the link is in
    // the count's word, and the tag is above the size, which is under 2^48.
    fn cycle(&self, head: ShapeId, cycle: &[ShapeId], called: &mut BTreeSet<ShapeId>) -> LirFn {
        let name = format!("rt.drop.{}", self.shapes[head as usize].name);
        let mut b = FnBuilder::new(&name, 2, None);
        let zero = b.konst(0);
        let shift = b.konst(48);
        let dead = runtime::var(&mut b, zero);
        let release = |b: &mut FnBuilder, ptr: VReg, tag: VReg| {
            runtime::dec(b, ptr, |b| {
                let size = b.load(ptr, SIZE);
                let high = b.bin(BinOp::Shl, tag, shift);
                let word = b.bin(BinOp::Or, size, high);
                b.store(ptr, SIZE, word);
                b.store(ptr, COUNT, dead);
                b.mov(dead, ptr);
            });
        };
        release(&mut b, 0, 1);
        b.while_(
            |b| b.cmp(CmpOp::Ne, dead, zero),
            |b| {
                let ptr = runtime::var(b, dead);
                let next = b.load(ptr, COUNT);
                b.mov(dead, next);
                let word = b.load(ptr, SIZE);
                let tag = b.bin(BinOp::Shr, word, shift);
                let high = b.bin(BinOp::Shl, tag, shift);
                let size = b.bin(BinOp::Sub, word, high);
                b.store(ptr, SIZE, size);
                for (i, &shape) in (0..).zip(cycle) {
                    let this = b.cmp_imm(CmpOp::Eq, tag, i);
                    b.if_(this, |b| {
                        each_child(b, ptr, &self.shapes[shape as usize], |b, child, shape| {
                            match self.tag(shape) {
                                Some((other, tag)) if other == head => {
                                    let tag = b.konst(tag);
                                    release(b, child, tag);
                                }
                                _ => self.drop_child(b, child, shape, called),
                            }
                        });
                    });
                }
                b.call_void("rt.free", &[ptr]);
            },
        );
        b.ret(None);
        b.finish()
    }

    fn drop_child(
        &self,
        b: &mut FnBuilder,
        child: VReg,
        shape: ShapeId,
        called: &mut BTreeSet<ShapeId>,
    ) {
        let tag = b.fresh();
        for inst in self.call(child, shape, || tag, called) {
            b.push(inst);
        }
    }
}

// Runs `body` on each pointer in the block at `ptr`
fn each_child(
    b: &mut FnBuilder,
    ptr: VReg,
    shape: &Shape,
    mut body: impl FnMut(&mut FnBuilder, VReg, ShapeId),
) {
    match &shape.children {
        Children::Fields(fields) => {
            for &(off, shape) in fields {
                let child = b.load(ptr, off);
                body(b, child, shape);
            }
        }
        Children::Elems(shape) => {
            let len = b.load(ptr, 0);
            runtime::for_each(b, len, |b, i| {
                let at = runtime::elem_addr(b, ptr, i);
                let child = b.load(at, 0);
                body(b, child, *shape);
            });
        }
        Children::Payload(variants) => {
            let actual = b.load(ptr, 0);
            for &(tag, shape) in variants {
                let this = b.cmp_imm(CmpOp::Eq, actual, tag.into());
                b.if_(this, |b| {
                    let child = b.load(ptr, 8);
                    body(b, child, shape);
                });
            }
        }
    }
}

// What an instruction does with references. Registers here are owners: a borrower is
// replaced by the register whose reference keeps its block alive.
#[derive(Default)]
struct Effect {
    /// Takes over a reference of each, one per mention.
    consumes: Vec<VReg>,
    /// Reads through each.
    borrows: Vec<VReg>,
    /// Comes to own a reference.
    owns: Option<VReg>,
}

// The registers of one function
struct Registers {
    /// The ones that own what they hold while live.
    owners: BTreeMap<VReg, ShapeId>,
    /// A register that holds a pointer into, or loaded from, another's block and owns nothing:
    /// reading it reads that register.
    borrowed: HashMap<VReg, VReg>,
}

impl Registers {
    // The register whose reference `v` relies on
    fn root(&self, v: VReg) -> VReg {
        let mut at = v;
        while let Some(&from) = self.borrowed.get(&at) {
            at = from;
        }
        at
    }

    fn owner(&self, v: VReg) -> Option<VReg> {
        let root = self.root(v);
        self.owners.contains_key(&root).then_some(root)
    }

    fn effect(&self, inst: &mut Inst, passed: u32) -> Effect {
        let owns = |v: VReg| (self.owners.contains_key(&v)).then_some(v);
        let mut effect = Effect::default();
        match inst {
            Inst::Move(d, a) if *d < passed => effect.consumes.extend(self.owner(*a)),
            Inst::Move(d, a) if self.owners.contains_key(d) => {
                effect.consumes.extend(self.owner(*a));
                effect.owns = Some(*d);
            }
            Inst::Store(p, _, v) => {
                effect.borrows.extend(self.owner(*p));
                effect.consumes.extend(self.owner(*v));
            }
            Inst::Call(d, name, args) => {
                effect.owns = d.and_then(owns);
                for (i, arg) in args.iter().enumerate() {
                    let list = if takes(name, i) {
                        &mut effect.consumes
                    } else {
                        &mut effect.borrows
                    };
                    list.extend(self.owner(*arg));
                }
            }
            _ => {
                let (defined, read) = inst.operands_mut();
                effect.owns = defined.and_then(|d| owns(*d));
                effect
                    .borrows
                    .extend(read.into_iter().filter_map(|v| self.owner(*v)));
            }
        }
        effect
    }
}

// Whether a function takes over its argument `i`: every user function does, a host stub does not,
// and `runtime` says which of its routines do
fn takes(name: &str, i: usize) -> bool {
    let routine = name.strip_suffix(".heap").unwrap_or(name);
    // `host.<module>.<resource>.<operation>`; a module may be named `host` too
    let stub = name.starts_with("host.") && name.matches('.').count() == 3;
    !name.starts_with("rt.") && !stub
        || matches!(
            (routine, i),
            ("rt.join" | "rt.append" | "rt.own", 0) | ("rt.swap", 2)
        )
}

// Whether a runtime routine whose first argument is a `first` returns something that shares
// counted elements with its arguments, so that it has to count them
fn shares(name: &str, first: &Shape) -> bool {
    match name {
        "rt.join" | "rt.list_index" | "rt.slice" | "rt.reverse" | "rt.append" | "rt.put"
        | "rt.own" => matches!(first.children, Children::Elems(_)),
        // Its first argument is an element, not a list
        "rt.repeat" => true,
        _ => false,
    }
}

fn count(function: &mut LirFn, drops: &Drops, called: &mut BTreeSet<ShapeId>) {
    let types = mem::take(&mut function.heap);
    for block in &mut function.blocks {
        block
            .insts
            .retain(|inst| !matches!(inst, Inst::Move(d, a) if d == a));
    }
    let registers = registers(function, &types);
    for inst in function.blocks.iter_mut().flat_map(|b| &mut b.insts) {
        if let Inst::Call(_, name, args) = inst
            && let Some(shape) = args.first().and_then(|first| types.get(first))
            && shares(name, &drops.shapes[*shape as usize])
        {
            name.push_str(".heap");
        }
    }
    let live_in = liveness(function, &registers);
    let mut fresh = function.vregs;
    let mut drop_all = |dead: &mut dyn Iterator<Item = VReg>, out: &mut Vec<Inst>| {
        for v in dead {
            let next = || {
                fresh += 1;
                fresh - 1
            };
            out.extend(drops.call(v, registers.owners[&v], next, called));
        }
    };
    let mut edges: Vec<Block> = Vec::new();
    let first_edge = function.blocks.len();
    let raises: Vec<bool> = function
        .blocks
        .iter()
        .map(|block| matches!(block.term, Term::Raise(..)))
        .collect();
    for block in &mut function.blocks {
        let live_out = live_out(&mut block.term, &live_in);
        // An owner that is live into one side of a branch only is dropped on the way to the
        // other, unless the process stops there
        for target in block.term.targets_mut() {
            let to = *target as usize;
            let mut dead = live_out.difference(&live_in[to]).copied().peekable();
            if !raises[to] && dead.peek().is_some() {
                let mut insts = Vec::new();
                drop_all(&mut dead, &mut insts);
                edges.push(Block {
                    insts,
                    term: Term::Jump(*target),
                });
                *target = block_id(first_edge + edges.len() - 1);
            }
        }
        let passed = block.term.passed();
        let mut live = live_out;
        // A returned register's reference goes to the caller
        if let Term::Ret(Some(v)) = block.term {
            live.extend(registers.owner(v));
        }
        let mut reversed: Vec<Vec<Inst>> = Vec::new();
        for mut inst in mem::take(&mut block.insts).into_iter().rev() {
            let Effect {
                mut consumes,
                mut borrows,
                owns,
            } = registers.effect(&mut inst, passed);
            let used = owns.is_none_or(|d| live.remove(&d));
            if !used && matches!(inst, Inst::Move(..)) {
                borrows.append(&mut consumes);
            }
            let (mut before, mut after) = (Vec::new(), Vec::new());
            let consumed: BTreeSet<VReg> = consumes.iter().copied().collect();
            let borrowed: BTreeSet<VReg> = borrows.iter().copied().collect();
            for &v in &consumed {
                let mut needed = consumes.iter().filter(|&&other| other == v).count();
                needed += usize::from(live.contains(&v) || borrowed.contains(&v));
                before.extend(vec![increment(v); needed - 1]);
            }
            match (&inst, owns) {
                // What a load reads belongs to the block it is in
                (Inst::Load(..), Some(d)) if used => after.push(increment(d)),
                (Inst::Call(..), Some(d)) if !used => {
                    drop_all(&mut std::iter::once(d), &mut after);
                }
                _ => {}
            }
            drop_all(&mut borrowed.difference(&live).copied(), &mut after);
            live.extend(consumed);
            live.extend(borrowed);
            before.push(inst);
            before.append(&mut after);
            reversed.push(before);
        }
        block.insts = reversed.into_iter().rev().flatten().collect();
    }
    function.blocks.append(&mut edges);
    let mut unread = (0..function.params)
        .filter(|v| registers.owners.contains_key(v) && !live_in[0].contains(v))
        .peekable();
    if unread.peek().is_some() {
        let mut insts = Vec::new();
        drop_all(&mut unread, &mut insts);
        prepend(function, insts);
    }
    function.vregs = fresh;
}

// Runs `insts` once on entry: a self tail call jumps to the old entry block
fn prepend(function: &mut LirFn, insts: Vec<Inst>) {
    for target in function
        .blocks
        .iter_mut()
        .flat_map(|block| block.term.targets_mut())
    {
        *target += 1;
    }
    let term = Term::Jump(1);
    function.blocks.insert(0, Block { insts, term });
}

fn increment(v: VReg) -> Inst {
    Inst::Call(None, "rt.inc".to_owned(), vec![v])
}

fn block_id(index: usize) -> BlockId {
    BlockId::try_from(index).unwrap_or(BlockId::MAX)
}

fn live_out(term: &mut Term, live_in: &[BTreeSet<VReg>]) -> BTreeSet<VReg> {
    term.targets_mut()
        .into_iter()
        .flat_map(|to| &live_in[*to as usize])
        .copied()
        .collect()
}

// The owners live into each block
fn liveness(function: &mut LirFn, registers: &Registers) -> Vec<BTreeSet<VReg>> {
    // Each block's reads that no definition in it precedes, and its definitions
    let summaries: Vec<(BTreeSet<VReg>, BTreeSet<VReg>)> = function
        .blocks
        .iter_mut()
        .map(|block| {
            let passed = block.term.passed();
            let (mut reads, mut owned) = (BTreeSet::new(), BTreeSet::new());
            for inst in &mut block.insts {
                let effect = registers.effect(inst, passed);
                let read = effect.consumes.into_iter().chain(effect.borrows);
                reads.extend(read.filter(|v| !owned.contains(v)));
                owned.extend(effect.owns);
            }
            let last = block.term.operand_mut().and_then(|v| registers.owner(*v));
            reads.extend(last.filter(|v| !owned.contains(v)));
            (reads, owned)
        })
        .collect();
    let mut live_in: Vec<BTreeSet<VReg>> = vec![BTreeSet::new(); function.blocks.len()];
    let mut changed = true;
    while changed {
        changed = false;
        for id in (0..function.blocks.len()).rev() {
            let (reads, owned) = &summaries[id];
            let mut live = live_out(&mut function.blocks[id].term, &live_in);
            live.retain(|v| !owned.contains(v));
            live.extend(reads);
            if live.len() != live_in[id].len() {
                live_in[id] = live;
                changed = true;
            }
        }
    }
    debug_assert!(live_in[0].iter().all(|v| *v < function.params));
    live_in
}

// Sorts the heap registers into owners and borrowers. One that only ever holds a rodata
// address is neither.
fn registers(function: &mut LirFn, types: &BTreeMap<VReg, ShapeId>) -> Registers {
    let single = single_definitions(function);
    let mut owners = types.clone();
    let immortal = immortal(function, types);
    owners.retain(|v, _| !immortal.contains(v));

    let mut borrowed = HashMap::new();
    let mut addresses = HashSet::new();
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        match *inst {
            Inst::Bin(BinOp::Add, at, list, _) if types.contains_key(&list) => {
                borrowed.insert(at, list);
                addresses.insert(at);
            }
            Inst::Load(d, a, _) | Inst::Move(d, a)
                if owners.contains_key(&d) && single[d as usize] =>
            {
                borrowed.insert(d, a);
            }
            _ => {}
        }
    }
    let mut registers = Registers { owners, borrowed };
    // Every candidate borrows until one is found that cannot; that may cost others their turn
    loop {
        let mut keep: HashSet<VReg> = registers.borrowed.keys().copied().collect();
        for block in &mut function.blocks {
            restrict(block, &registers, &single, &mut keep);
        }
        keep.extend(&addresses);
        if keep.len() == registers.borrowed.len() {
            break;
        }
        registers.borrowed.retain(|v, _| keep.contains(v));
    }
    let Registers { owners, borrowed } = &mut registers;
    owners.retain(|v, _| !borrowed.contains_key(v));
    registers
}

// Takes from `keep` each borrower that this block shows must own: one that is handed on, or
// that may be read after the register it relies on changes. A register with one definition
// never does: that definition dominates every read. For any other, all the reads must follow
// the borrower's definition in its own block, before the next change.
fn restrict(block: &mut Block, registers: &Registers, single: &[bool], keep: &mut HashSet<VReg>) {
    let passed = block.term.passed();
    // The borrowers defined in this block whose roots have not changed since
    let mut valid: HashSet<VReg> = HashSet::new();
    let mut read = |v: VReg, valid: &HashSet<VReg>| {
        if registers.borrowed.contains_key(&v)
            && !single[registers.root(v) as usize]
            && !valid.contains(&v)
        {
            keep.remove(&v);
        }
    };
    let mut handed_on = Vec::new();
    for inst in &mut block.insts {
        match inst {
            Inst::Store(_, _, v) => handed_on.push(*v),
            Inst::Call(_, name, args) => handed_on.extend(
                args.iter()
                    .enumerate()
                    .filter_map(|(i, v)| takes(name, i).then_some(*v)),
            ),
            Inst::Move(d, a)
                if *d < passed
                    || (registers.owners.contains_key(d)
                        && !registers.borrowed.contains_key(d)) =>
            {
                handed_on.push(*a);
            }
            _ => {}
        }
        let (defined, operands) = inst.operands_mut();
        for v in operands {
            read(*v, &valid);
        }
        if let Some(d) = defined {
            valid.retain(|v| registers.root(*v) != *d);
            if registers.borrowed.contains_key(d) {
                valid.insert(*d);
            }
        }
    }
    if let Some(v) = block.term.operand_mut() {
        handed_on.push(*v);
    }
    for v in handed_on {
        keep.remove(&v);
    }
}

// The registers whose every definition is a rodata address, or a copy of such a register
fn immortal(function: &LirFn, types: &BTreeMap<VReg, ShapeId>) -> HashSet<VReg> {
    let mut immortal: HashSet<VReg> = types
        .keys()
        .copied()
        .filter(|v| *v >= function.params)
        .collect();
    loop {
        let before = immortal.len();
        for block in &function.blocks {
            for inst in &block.insts {
                let kept = match inst {
                    Inst::Addr(..) => true,
                    Inst::Move(_, a) => immortal.contains(a),
                    _ => false,
                };
                if let (false, Some(d)) = (kept, inst.clone().operands_mut().0) {
                    immortal.remove(d);
                }
            }
        }
        if immortal.len() == before {
            return immortal;
        }
    }
}

#[cfg(test)]
#[path = "rc_tests.rs"]
mod tests;

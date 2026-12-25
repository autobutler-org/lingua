//! Scalar replacement of variant blocks: a register that only ever points at a two-word
//! block nothing else sees becomes two registers, the tag and the payload.
//!
//! Registers joined by `Move` form a group, which is replaced or kept as a whole. Every
//! definition in a replaced group is a constant two-word block in rodata, a fresh `rt.alloc(16)` whose two
//! words are stored in the same block before anything else touches it, or a move within the
//! group; every other use is a load of one of the two words, or a count of `rc`'s. The block is then never written
//! again and its address is never seen, so copying the words behaves as copying the pointer.
//! That holds for any 16-byte block, so a two-field product is replaced too.
//!
//! The counts go with the block. `rt.drop` is for blocks that hold no pointers, so nothing in
//! the block needs dropping; an `rt.drop.<type>` keeps its group.

use std::collections::HashMap;

use crate::build::lir::{Inst, LirFn, RoData, VReg};
use crate::build::prog::SymName;
use crate::build::runtime;

/// The words of each two-word constant block.
pub type Words = HashMap<SymName, [i64; 2]>;

/// The variant singletons and promoted compounds of `rodata` and of the runtime that are two
/// words long.
pub fn words(rodata: &[RoData]) -> Words {
    rodata
        .iter()
        .chain(&runtime::rodata())
        .filter(|block| block.name.starts_with("var.") || block.name.starts_with("const."))
        .filter_map(|block| match block.bytes.as_chunks().0 {
            [tag, payload] => Some((block.name.clone(), [*tag, *payload].map(i64::from_le_bytes))),
            _ => None,
        })
        .collect()
}

pub fn run(function: &mut LirFn, words: &Words) {
    let payloads = payloads(function, words);
    if payloads.is_empty() {
        return;
    }
    // A replaced register keeps its tag; its payload goes to `payloads[v]`
    for block in &mut function.blocks {
        block.insts = std::mem::take(&mut block.insts)
            .into_iter()
            .flat_map(|inst| {
                let payload = |v: VReg| payloads.get(&v).copied();
                let (first, second) = match inst {
                    Inst::Addr(v, ref sym) if let Some(p) = payload(v) => {
                        let [tag, constant] = words[sym];
                        (Some(Inst::Const(v, tag)), Some(Inst::Const(p, constant)))
                    }
                    Inst::Call(Some(v), ..) if payload(v).is_some() => (None, None),
                    Inst::Call(None, _, ref args) if args.iter().any(|v| payload(*v).is_some()) => {
                        (None, None)
                    }
                    Inst::Move(v, a) if let (Some(p), Some(from)) = (payload(v), payload(a)) => {
                        (Some(inst), Some(Inst::Move(p, from)))
                    }
                    Inst::Store(a, off, b) if let Some(p) = payload(a) => {
                        (Some(Inst::Move(if off == 0 { a } else { p }, b)), None)
                    }
                    Inst::Load(d, a, off) if let Some(p) = payload(a) => {
                        (Some(Inst::Move(d, if off == 0 { a } else { p })), None)
                    }
                    _ => (Some(inst), None),
                };
                first.into_iter().chain(second)
            })
            .collect();
    }
}

// The new payload register of each register to replace
fn payloads(function: &mut LirFn, words: &Words) -> HashMap<VReg, VReg> {
    let sixteen = always_sixteen(function);
    let mut groups = Groups((0..function.vregs).collect());
    // Registers holding one of the known blocks, and ones that rule their group out. Entry
    // defines the parameters, and a `TailCall` reads them.
    let mut sources: Vec<VReg> = Vec::new();
    let mut escaped: Vec<VReg> = (0..function.fixed()).collect();
    for block in &mut function.blocks {
        // Fresh blocks still missing a word: whether each of the two is stored
        let mut unfilled: HashMap<VReg, [bool; 2]> = HashMap::new();
        for inst in &mut block.insts {
            if let Inst::Store(a, off @ (0 | 8), b) = *inst
                && let Some(stored) = unfilled.get_mut(&a)
                && a != b
                && !stored[usize::from(off == 8)]
            {
                stored[usize::from(off == 8)] = true;
                if *stored == [true; 2] {
                    unfilled.remove(&a);
                }
                escaped.push(b);
                continue;
            }
            let touched: Vec<VReg> = {
                let (defined, read) = inst.operands_mut();
                defined.into_iter().chain(read).map(|v| *v).collect()
            };
            escaped.extend(touched.iter().filter(|&v| unfilled.contains_key(v)));
            match inst {
                Inst::Addr(v, sym) if words.contains_key(sym) => sources.push(*v),
                Inst::Call(Some(v), callee, args)
                    if callee == "rt.alloc" && sixteen[args[0] as usize] =>
                {
                    sources.push(*v);
                    unfilled.insert(*v, [false; 2]);
                }
                Inst::Call(None, callee, _) if matches!(callee.as_str(), "rt.inc" | "rt.drop") => {}
                Inst::Move(v, a) => groups.join(*v, *a),
                Inst::Load(d, _, 0 | 8) => escaped.push(*d),
                _ => escaped.extend(touched),
            }
        }
        escaped.extend(unfilled.into_keys());
        escaped.extend(block.term.operand_mut().map(|v| *v));
    }
    let mut replaced = vec![false; function.vregs as usize];
    for v in sources {
        replaced[groups.root(v) as usize] = true;
    }
    for v in escaped {
        replaced[groups.root(v) as usize] = false;
    }
    let mut payloads = HashMap::new();
    for v in 0..function.vregs {
        if replaced[groups.root(v) as usize] {
            payloads.insert(v, function.vregs);
            function.vregs += 1;
        }
    }
    payloads
}

// Whether every definition of each register is `const 16`
fn always_sixteen(function: &mut LirFn) -> Vec<bool> {
    let mut always: Vec<bool> = (0..function.vregs).map(|v| v >= function.params).collect();
    for inst in function.blocks.iter_mut().flat_map(|b| &mut b.insts) {
        let sixteen = matches!(inst, Inst::Const(_, 16));
        if let Some(v) = inst.operands_mut().0 {
            always[*v as usize] &= sixteen;
        }
    }
    always
}

// Union-find over registers: each entry is a parent, a root its own
struct Groups(Vec<VReg>);

impl Groups {
    fn root(&mut self, mut v: VReg) -> VReg {
        while self.0[v as usize] != v {
            let parent = self.0[v as usize];
            self.0[v as usize] = self.0[parent as usize];
            v = parent;
        }
        v
    }

    fn join(&mut self, a: VReg, b: VReg) {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a as usize] = b;
    }
}

#[cfg(test)]
#[path = "sroa_tests.rs"]
mod tests;

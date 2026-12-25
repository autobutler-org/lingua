//! Inlines calls of small functions that never call themselves. Inlined checks keep their
//! sites, so a fault reports the callee's span as before.

use std::collections::{HashMap, HashSet};
use std::mem;

use crate::build::lir::{Block, BlockId, Inst, LirFn, Term};
use crate::build::{Profile, runtime};

const MAX_INSTS: usize = 25;
const MAX_BLOCKS: usize = 4;
/// A caller this big takes no more, which bounds growth through chains of small functions.
const MAX_CALLER_INSTS: usize = 2000;
/// The runtime functions worth a copy at each call. The rest are nosplit loops or wrappers of
/// the system-call shims and stay calls.
const RUNTIME: [&str; 3] = ["rt.ok", "rt.err", "rt.inc"];

type Callees = HashMap<String, LirFn>;

/// Whether any call was replaced.
pub fn run(functions: &mut [LirFn]) -> bool {
    let callees: Callees = candidates(functions)
        .into_iter()
        .map(|function| (function.name.clone(), function))
        .collect();
    let mut changed = false;
    for function in functions {
        changed |= inline_calls(function, &callees);
    }
    changed
}

fn candidates(functions: &[LirFn]) -> Vec<LirFn> {
    let calls: HashMap<&str, Vec<&str>> = functions
        .iter()
        .map(|function| (function.name.as_str(), called(function)))
        .collect();
    functions
        .iter()
        .filter(|function| is_small(function) && !is_recursive(&function.name, &calls))
        .cloned()
        .chain(
            runtime::functions(Profile::Release)
                .into_iter()
                .filter(|function| RUNTIME.contains(&function.name.as_str())),
        )
        .collect()
}

fn size(function: &LirFn) -> usize {
    function.blocks.iter().map(|block| block.insts.len()).sum()
}

fn is_small(function: &LirFn) -> bool {
    size(function) <= MAX_INSTS
        && function.blocks.len() <= MAX_BLOCKS
        // A tail call leaves the frame it would now share
        && !function
            .blocks
            .iter()
            .any(|block| matches!(block.term, Term::TailCall(..)))
}

fn called(function: &LirFn) -> Vec<&str> {
    let calls = function.blocks.iter().flat_map(|block| &block.insts);
    let tails = function
        .blocks
        .iter()
        .filter_map(|block| match &block.term {
            Term::TailCall(callee, _) => Some(callee.as_str()),
            _ => None,
        });
    calls
        .filter_map(|inst| match inst {
            Inst::Call(_, callee, _) => Some(callee.as_str()),
            _ => None,
        })
        .chain(tails)
        .collect()
}

fn is_recursive(name: &str, calls: &HashMap<&str, Vec<&str>>) -> bool {
    let mut seen = HashSet::new();
    let mut work = vec![name];
    while let Some(at) = work.pop() {
        for &callee in calls.get(at).into_iter().flatten() {
            if callee == name {
                return true;
            }
            if seen.insert(callee) {
                work.push(callee);
            }
        }
    }
    false
}

fn inline_calls(function: &mut LirFn, callees: &Callees) -> bool {
    let mut insts = size(function);
    let mut changed = false;
    for id in 0..function.blocks.len() {
        let mut current = id;
        for inst in mem::take(&mut function.blocks[id].insts) {
            if let Inst::Call(result, name, args) = &inst
                && let Some(callee) = callees.get(name)
                && insts < MAX_CALLER_INSTS
            {
                insts += size(callee);
                changed = true;
                current = splice(function, current, callee, *result, args);
            } else {
                function.blocks[current].insts.push(inst);
            }
        }
    }
    changed
}

// Ends block `at` in a copy of `callee`, whose returns go on to a new block: its id. That
// block takes over `at`'s terminator.
fn splice(
    function: &mut LirFn,
    at: usize,
    callee: &LirFn,
    result: Option<u32>,
    args: &[u32],
) -> usize {
    let vreg = function.vregs;
    function.vregs += callee.vregs;
    let first = block_id(function.blocks.len());
    let next = first + block_id(callee.blocks.len());
    let block = &mut function.blocks[at];
    block.insts.extend(
        (vreg..)
            .zip(args)
            .map(|(param, arg)| Inst::Move(param, *arg)),
    );
    let term = mem::replace(&mut block.term, Term::Jump(first));
    for block in &callee.blocks {
        let mut block = block.clone();
        for inst in &mut block.insts {
            let (defined, read) = inst.operands_mut();
            for v in defined.into_iter().chain(read) {
                *v += vreg;
            }
        }
        if let Some(v) = block.term.operand_mut() {
            *v += vreg;
        }
        for target in block.term.targets_mut() {
            *target += first;
        }
        if let Term::Ret(value) = block.term {
            block.insts.extend(result.map(|result| match value {
                Some(value) => Inst::Move(result, value),
                None => Inst::Const(result, 0),
            }));
            block.term = Term::Jump(next);
        }
        function.blocks.push(block);
    }
    function.blocks.push(Block {
        insts: Vec::new(),
        term,
    });
    next as usize
}

fn block_id(index: usize) -> BlockId {
    BlockId::try_from(index).unwrap_or(BlockId::MAX)
}

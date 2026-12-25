//! Control-flow cleanup: folds branches to one target, threads jumps through empty blocks,
//! merges straight-line blocks, and drops unreachable ones.

use std::mem;

use crate::build::lir::{Block, BlockId, LirFn, Term};

pub fn run(function: &mut LirFn) {
    let blocks = &mut function.blocks;
    let threaded: Vec<BlockId> = (0..)
        .take(blocks.len())
        .map(|id| destination(blocks, id))
        .collect();
    for block in blocks.iter_mut() {
        for target in block.term.targets_mut() {
            *target = threaded[*target as usize];
        }
        if let Term::Branch(_, then, otherwise) = block.term
            && then == otherwise
        {
            block.term = Term::Jump(then);
        }
    }
    prune(blocks);
    merge(blocks);
    prune(blocks);
}

// Where a jump to `id` ends up after empty blocks. A cycle of empty blocks never leaves, so
// any block on it will do.
fn destination(blocks: &[Block], id: BlockId) -> BlockId {
    let mut at = id;
    for _ in 0..blocks.len() {
        match &blocks[at as usize] {
            Block {
                insts,
                term: Term::Jump(to),
            } if insts.is_empty() => at = *to,
            _ => break,
        }
    }
    at
}

// Appends each block to its only predecessor when that one jumps to it. The emptied block is
// left unreachable.
fn merge(blocks: &mut [Block]) {
    let mut predecessors = vec![0; blocks.len()];
    predecessors[0] = 1; // the function's entry
    for block in blocks.iter_mut() {
        for target in block.term.targets_mut() {
            predecessors[*target as usize] += 1;
        }
    }
    for id in 0..blocks.len() {
        while let Term::Jump(to) = blocks[id].term {
            let to = to as usize;
            if to == 0 || to == id || predecessors[to] != 1 {
                break;
            }
            let mut insts = mem::take(&mut blocks[to].insts);
            let term = mem::replace(&mut blocks[to].term, Term::Ret(None));
            blocks[id].insts.append(&mut insts);
            blocks[id].term = term;
        }
    }
}

// Keeps the blocks reachable from the entry, renumbered in order
fn prune(blocks: &mut Vec<Block>) {
    let mut reachable = vec![false; blocks.len()];
    let mut work = vec![0];
    while let Some(id) = work.pop() {
        if !mem::replace(&mut reachable[id], true) {
            work.extend(
                blocks[id]
                    .term
                    .targets_mut()
                    .into_iter()
                    .map(|to| *to as usize),
            );
        }
    }
    let mut next = 0;
    let renumbered: Vec<BlockId> = reachable
        .iter()
        .map(|&keep| {
            next += u32::from(keep);
            next.wrapping_sub(1)
        })
        .collect();
    let mut keep = reachable.iter();
    blocks.retain(|_| keep.next() == Some(&true));
    for block in blocks {
        for target in block.term.targets_mut() {
            *target = renumbered[*target as usize];
        }
    }
}

//! Heap watermarks (docs/build.md, Memory): a function that returns an unboxed scalar gives
//! back the heap it bumped. Lingua values are immutable and there are no mutable globals, so
//! nothing such a call allocates is reachable once it returns.
// ponytail: a call that maps a chunk keeps what it took, so one that needs a new chunk every
// time still grows the heap; a chunk list to rewind through is the upgrade.

use std::collections::HashSet;

use crate::build::lir::{Block, BlockId, CmpOp, Inst, LirFn, LirProgram, Term};
use crate::build::runtime;

pub fn run(program: &mut LirProgram) {
    let allocates = allocating(&program.functions);
    for function in &mut program.functions {
        // A tail call leaves this frame without a return to reset at, and its arguments may
        // point into what this call allocated
        let leaves = function
            .blocks
            .iter()
            .any(|block| matches!(block.term, Term::TailCall(_)));
        if function.returns_scalar
            && function.stack_site.is_some()
            && !leaves
            && allocates.contains(&function.name)
        {
            watermark(function);
        }
    }
}

// The functions, runtime included, that can reach `rt.alloc`
// ponytail: rescans every function per round, so a call chain listed callers first is
// quadratic; a worklist over callers is the upgrade.
fn allocating(user: &[LirFn]) -> HashSet<String> {
    let runtime = runtime::functions();
    let mut found = HashSet::from(["rt.alloc".to_owned()]);
    loop {
        let before = found.len();
        for function in user.iter().chain(&runtime) {
            if !found.contains(&function.name) && callees(function).any(|f| found.contains(f)) {
                found.insert(function.name.clone());
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

fn callees(function: &LirFn) -> impl Iterator<Item = &str> {
    function.blocks.iter().flat_map(|block| {
        let tail = match &block.term {
            Term::TailCall(callee) => Some(callee.as_str()),
            _ => None,
        };
        let calls = block.insts.iter().filter_map(|inst| match inst {
            Inst::Call(_, callee, _) => Some(callee.as_str()),
            _ => None,
        });
        calls.chain(tail)
    })
}

// Saves `rt.heap_ptr` and `rt.heap_end` in a new entry block, which a self tail call (a jump
// to the old entry) does not run again, and sends every return through one epilogue. The
// epilogue restores the pointer only when the end is unchanged: after a new chunk was mapped,
// the saved pointer is into the old one.
fn watermark(function: &mut LirFn) {
    let first = function.vregs;
    let [ptr_sym, end_sym, saved_ptr, saved_end, result, end, same] =
        [0, 1, 2, 3, 4, 5, 6].map(|i| first + i);
    function.vregs += 7;

    let entry = Block {
        insts: vec![
            Inst::Addr(ptr_sym, "rt.heap_ptr".to_owned()),
            Inst::Addr(end_sym, "rt.heap_end".to_owned()),
            Inst::Load(saved_ptr, ptr_sym, 0),
            Inst::Load(saved_end, end_sym, 0),
        ],
        term: Term::Jump(1),
    };
    function.blocks.insert(0, entry);
    let epilogue = BlockId::try_from(function.blocks.len()).unwrap_or(BlockId::MAX);
    let (reset, done) = (epilogue + 1, epilogue + 2);
    for block in &mut function.blocks[1..] {
        match &mut block.term {
            Term::Jump(to) => *to += 1,
            Term::Branch(_, then, otherwise) => {
                *then += 1;
                *otherwise += 1;
            }
            Term::Ret(value) => {
                // `None` only closes dead blocks: every live return has a value
                if let Some(value) = value {
                    block.insts.push(Inst::Move(result, *value));
                }
                block.term = Term::Jump(epilogue);
            }
            Term::Raise(_) | Term::TailCall(_) => {}
        }
    }
    function.blocks.extend([
        Block {
            insts: vec![
                Inst::Load(end, end_sym, 0),
                Inst::Cmp(CmpOp::Eq, same, end, saved_end),
            ],
            term: Term::Branch(same, reset, done),
        },
        Block {
            insts: vec![Inst::Store(ptr_sym, 0, saved_ptr)],
            term: Term::Jump(done),
        },
        Block {
            insts: Vec::new(),
            term: Term::Ret(Some(result)),
        },
    ]);
}

#[cfg(test)]
#[path = "arena_tests.rs"]
mod tests;

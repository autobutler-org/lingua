//! Dead code elimination: defines a result where it is moved to, drops pure instructions
//! nothing live reads, then renumbers the registers left so the frame shrinks.

use std::mem;

use crate::build::lir::{Inst, LirFn, Term, VReg};

pub fn run(function: &mut LirFn) {
    coalesce(function);
    let live = live(function);
    let mut used = vec![false; function.vregs as usize];
    used[..function.params as usize].fill(true);
    for block in &mut function.blocks {
        block.insts.retain_mut(|inst| {
            if let Inst::Call(result, ..) = inst
                && result.is_some_and(|v| !live[v as usize])
            {
                *result = None;
            }
            let keep = match *inst {
                Inst::Move(v, a) if v == a => false,
                _ => !is_pure(inst) || inst.operands_mut().0.is_some_and(|v| live[*v as usize]),
            };
            if keep {
                let (defined, read) = inst.operands_mut();
                for v in defined.into_iter().chain(read) {
                    used[*v as usize] = true;
                }
            }
            keep
        });
        if let Some(v) = block.term.operand_mut() {
            used[*v as usize] = true;
        }
    }
    let mut next = 0;
    let renumbered: Vec<VReg> = used
        .iter()
        .map(|&used| {
            next += u32::from(used);
            next.wrapping_sub(1)
        })
        .collect();
    for block in &mut function.blocks {
        for inst in &mut block.insts {
            let (defined, read) = inst.operands_mut();
            for v in defined.into_iter().chain(read) {
                *v = renumbered[*v as usize];
            }
        }
        if let Some(v) = block.term.operand_mut() {
            *v = renumbered[*v as usize];
        }
    }
    function.vregs = next;
}

// `t = op; d = move t` is `d = op` when nothing else defines or reads `t`
fn coalesce(function: &mut LirFn) {
    // Entry defines the parameters
    let mut defined: Vec<u32> = (0..function.vregs)
        .map(|v| u32::from(v < function.params))
        .collect();
    let mut read = vec![0u32; function.vregs as usize];
    for block in &mut function.blocks {
        for inst in &mut block.insts {
            let (result, operands) = inst.operands_mut();
            if let Some(v) = result {
                defined[*v as usize] += 1;
            }
            for v in operands {
                read[*v as usize] += 1;
            }
        }
        if let Some(v) = block.term.operand_mut() {
            read[*v as usize] += 1;
        }
    }
    for block in &mut function.blocks {
        let mut out: Vec<Inst> = Vec::with_capacity(block.insts.len());
        for inst in mem::take(&mut block.insts) {
            if let Inst::Move(to, from) = inst
                && (defined[from as usize], read[from as usize]) == (1, 1)
                && let Some(result) = out.last_mut().and_then(|last| last.operands_mut().0)
                && *result == from
            {
                *result = to;
            } else {
                out.push(inst);
            }
        }
        block.insts = out;
    }
}

// `Chk` and `Neg` may fault, so they stay even when nothing reads the result
fn is_pure(inst: &Inst) -> bool {
    match inst {
        Inst::Const(..)
        | Inst::Addr(..)
        | Inst::Move(..)
        | Inst::Load(..)
        | Inst::Load8(..)
        | Inst::Bin(..)
        | Inst::Cmp(..) => true,
        Inst::Store(..) | Inst::Store8(..) | Inst::Chk(..) | Inst::Neg(..) | Inst::Call(..) => {
            false
        }
    }
}

// The registers an effect or terminator reads, directly or through pure instructions. A
// counter that only feeds itself is not one.
fn live(function: &mut LirFn) -> Vec<bool> {
    let count = function.vregs as usize;
    let mut sources: Vec<Vec<VReg>> = vec![Vec::new(); count];
    let mut work: Vec<VReg> = Vec::new();
    for block in &mut function.blocks {
        for inst in &mut block.insts {
            let pure = is_pure(inst);
            let (defined, read) = inst.operands_mut();
            match defined {
                Some(v) if pure => sources[*v as usize].extend(read.into_iter().map(|r| *r)),
                _ => work.extend(read.into_iter().map(|r| *r)),
            }
        }
        work.extend(block.term.operand_mut().map(|v| *v));
        if matches!(block.term, Term::TailCall(_)) {
            work.extend(0..function.params);
        }
    }
    let mut live = vec![false; count];
    while let Some(v) = work.pop() {
        if !mem::replace(&mut live[v as usize], true) {
            work.append(&mut sources[v as usize]);
        }
    }
    live
}

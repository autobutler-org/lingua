//! Copy and constant propagation, constant folding, and algebraic identities.
//!
//! A register with one definition holds one value wherever it is read, since that definition
//! dominates every read. So `v = const k`, and `v = move a` when `a` also has one definition,
//! hold in the whole function. Any other fact holds to the end of its block or until one of
//! its registers is redefined.

use std::collections::HashMap;
use std::mem;

use crate::build::lir::{BinOp, ChkOp, CmpOp, Inst, LirFn, SiteId, Term, VReg};

#[derive(Clone, Copy, PartialEq)]
enum Value {
    Const(i64),
    Copy(VReg),
}

// What an instruction folds to
enum Folded {
    Inst(Inst),
    /// It always faults, with this report.
    Raise(SiteId, usize),
}

struct Facts {
    whole: HashMap<VReg, Value>,
    block: HashMap<VReg, Value>,
    /// A register that holds each constant already defined in this block.
    holders: HashMap<i64, VReg>,
    /// As `holders`, for constants defined once, in the entry block, which dominates the rest.
    entry: HashMap<i64, VReg>,
}

impl Facts {
    fn get(&self, v: VReg) -> Option<Value> {
        self.block.get(&v).or_else(|| self.whole.get(&v)).copied()
    }

    fn constant(&self, v: VReg) -> Option<i64> {
        match self.get(v) {
            Some(Value::Const(n)) => Some(n),
            _ => None,
        }
    }

    // The register to read instead of `v`
    fn resolve(&self, v: VReg) -> VReg {
        let source = match self.get(v) {
            Some(Value::Copy(a)) => a,
            _ => v,
        };
        self.constant(source)
            .and_then(|n| self.entry.get(&n).or_else(|| self.holders.get(&n)))
            .copied()
            .unwrap_or(source)
    }

    fn forget(&mut self, v: VReg) {
        self.block.remove(&v);
        self.block.retain(|_, value| *value != Value::Copy(v));
        self.holders.retain(|_, holder| *holder != v);
    }

    fn learn(&mut self, inst: &Inst) {
        match *inst {
            Inst::Const(v, n) => {
                self.block.insert(v, Value::Const(n));
                self.holders.entry(n).or_insert(v);
            }
            Inst::Move(v, a) if v != a => {
                self.block.insert(v, Value::Copy(a));
            }
            _ => {}
        }
    }
}

pub fn run(function: &mut LirFn) {
    let single = single_definitions(function);
    let is_single = |v: VReg| single[v as usize];
    let whole = function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .filter_map(|inst| match *inst {
            Inst::Const(v, n) if is_single(v) => Some((v, Value::Const(n))),
            Inst::Move(v, a) if is_single(v) && is_single(a) => Some((v, Value::Copy(a))),
            _ => None,
        })
        .collect();
    let mut facts = Facts {
        whole,
        block: HashMap::new(),
        holders: HashMap::new(),
        entry: HashMap::new(),
    };
    for (id, block) in function.blocks.iter_mut().enumerate() {
        if id == 1 {
            facts.entry = mem::take(&mut facts.holders);
            facts.entry.retain(|_, holder| is_single(*holder));
        }
        facts.block.clear();
        facts.holders.clear();
        let mut raise = None;
        for mut inst in mem::take(&mut block.insts) {
            for read in inst.operands_mut().1 {
                *read = facts.resolve(*read);
            }
            match fold(&inst, &facts) {
                Some(Folded::Inst(folded)) => inst = folded,
                Some(Folded::Raise(site, index)) => {
                    raise = Some(Term::Raise(site, index));
                    break;
                }
                None => {}
            }
            // A fact about a register defined once cannot precede its definition
            if let Some(&mut v) = inst.operands_mut().0
                && !is_single(v)
            {
                facts.forget(v);
            }
            facts.learn(&inst);
            block.insts.push(inst);
        }
        if let Some(raise) = raise {
            block.term = raise;
            continue;
        }
        if let Some(read) = block.term.operand_mut() {
            *read = facts.resolve(*read);
        }
        if let Term::Branch(v, then, otherwise) = block.term
            && let Some(n) = facts.constant(v)
        {
            block.term = Term::Jump(if n == 0 { otherwise } else { then });
        }
    }
}

// Whether each register has exactly one definition; entry defines the parameters
pub fn single_definitions(function: &mut LirFn) -> Vec<bool> {
    let mut count: Vec<u32> = (0..function.vregs)
        .map(|v| u32::from(v < function.params))
        .collect();
    for inst in function.blocks.iter_mut().flat_map(|b| &mut b.insts) {
        if let Some(v) = inst.operands_mut().0 {
            count[*v as usize] += 1;
        }
    }
    count.into_iter().map(|n| n == 1).collect()
}

#[allow(clippy::many_single_char_names)]
fn fold(inst: &Inst, facts: &Facts) -> Option<Folded> {
    let constant = |v| facts.constant(v);
    Some(Folded::Inst(match *inst {
        Inst::Move(v, a) => Inst::Const(v, constant(a)?),
        Inst::Bin(op, v, a, b) => match (constant(a), constant(b)) {
            (Some(x), Some(y)) => Inst::Const(v, bin(op, x, y)?),
            constants => {
                let op = match op {
                    BinOp::Add => ChkOp::Add,
                    BinOp::Sub => ChkOp::Sub,
                    BinOp::Mul => ChkOp::Mul,
                    BinOp::UDiv | BinOp::SDiv => ChkOp::Div,
                    _ => return None,
                };
                identity(op, v, (a, b), constants)?
            }
        },
        Inst::Chk(op, v, a, b, site) => {
            let divides = op.division().is_some();
            match (constant(a), constant(b)) {
                // Report 0 of a division is `L076`, report 1 `L040`
                (_, Some(0)) if divides => return Some(Folded::Raise(site, 0)),
                (Some(x), Some(y)) => match chk(op, x, y) {
                    Some(n) => Inst::Const(v, n),
                    None => return Some(Folded::Raise(site, usize::from(divides))),
                },
                constants => identity(op, v, (a, b), constants)?,
            }
        }
        Inst::Neg(v, a, site) => match constant(a)?.checked_neg() {
            Some(n) => Inst::Const(v, n),
            None => return Some(Folded::Raise(site, 0)),
        },
        Inst::Cmp(op, v, a, b) => Inst::Const(v, cmp(op, constant(a)?, constant(b)?).into()),
        _ => return None,
    }))
}

// `v = a op b` with one constant operand, when it cannot fault and needs no arithmetic
fn identity(
    op: ChkOp,
    v: VReg,
    (a, b): (VReg, VReg),
    constants: (Option<i64>, Option<i64>),
) -> Option<Inst> {
    Some(match (op, constants) {
        (ChkOp::Add | ChkOp::Sub, (_, Some(0))) | (ChkOp::Mul | ChkOp::Div, (_, Some(1))) => {
            Inst::Move(v, a)
        }
        (ChkOp::Add, (Some(0), _)) | (ChkOp::Mul, (Some(1), _)) => Inst::Move(v, b),
        (ChkOp::Mul, (Some(0), _) | (_, Some(0))) => Inst::Const(v, 0),
        _ => return None,
    })
}

fn chk(op: ChkOp, a: i64, b: i64) -> Option<i64> {
    match op {
        ChkOp::Add => a.checked_add(b),
        ChkOp::Sub => a.checked_sub(b),
        ChkOp::Mul => a.checked_mul(b),
        ChkOp::Div | ChkOp::DivZero | ChkOp::DivOver => a.checked_div(b),
        ChkOp::Rem | ChkOp::RemZero | ChkOp::RemOver => a.checked_rem(b),
    }
}

// `None` for a division with no result, which stays as it is
fn bin(op: BinOp, a: i64, b: i64) -> Option<i64> {
    let (x, y) = (a.cast_unsigned(), b.cast_unsigned());
    Some(match op {
        BinOp::Add => a.wrapping_add(b),
        BinOp::Sub => a.wrapping_sub(b),
        BinOp::Mul => a.wrapping_mul(b),
        BinOp::And => a & b,
        BinOp::Or => a | b,
        BinOp::Shl => a << (b & 63),
        BinOp::Shr => (x >> (y & 63)).cast_signed(),
        BinOp::UDiv => x.checked_div(y)?.cast_signed(),
        BinOp::URem => x.checked_rem(y)?.cast_signed(),
        BinOp::SDiv => a.checked_div(b)?,
        BinOp::SRem => a.checked_rem(b)?,
        BinOp::SMulH => i64::try_from((i128::from(a) * i128::from(b)) >> 64).ok()?,
        BinOp::Sar => a >> (b & 63),
    })
}

fn cmp(op: CmpOp, a: i64, b: i64) -> bool {
    match op {
        CmpOp::Eq => a == b,
        CmpOp::Ne => a != b,
        CmpOp::Lt => a < b,
        CmpOp::Le => a <= b,
        CmpOp::Gt => a > b,
        CmpOp::Ge => a >= b,
        CmpOp::ULt => a.cast_unsigned() < b.cast_unsigned(),
    }
}

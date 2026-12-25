//! Scalar replacement: which variant blocks become two registers, and which stay.

use super::{run, words};
use crate::build::lir::{BinOp, CmpOp, FnBuilder, LirFn, RoData, VReg, dump, singleton_block};
use crate::build::lir_eval::Machine;
use crate::build::{Profile, runtime};

fn after(b: FnBuilder) -> (LirFn, String) {
    let mut function = b.finish();
    run(&mut function, &words(&[singleton_block("var.m.T.Done", 1)]));
    let text = dump(&[function.clone()], &[]);
    (function, text)
}

// `{0, payload}` in a fresh block, as lowering builds it
fn boxed(b: &mut FnBuilder, payload: VReg) -> VReg {
    let size = b.konst(16);
    let block = b.call("rt.alloc", &[size]);
    let tag = b.konst(0);
    b.store(block, 0, tag);
    b.store(block, 8, payload);
    block
}

// f(n): `var state = Step(n); while state is Step(x) { if x == 0 Done else Step(x - 1) }`,
// counting iterations, with `extra` run on the state at the end of the body
fn countdown(extra: impl FnOnce(&mut FnBuilder, VReg)) -> FnBuilder {
    let mut b = FnBuilder::new("m.f", 1, None);
    let first = boxed(&mut b, 0);
    let (state, count) = (b.fresh(), b.konst(0));
    b.mov(state, first);
    b.while_(
        |b| {
            let tag = b.load(state, 0);
            b.cmp_imm(CmpOp::Eq, tag, 0)
        },
        |b| {
            let x = b.load(state, 8);
            b.add_imm(count, 1);
            let last = b.cmp_imm(CmpOp::Eq, x, 0);
            b.if_else(
                last,
                |b| {
                    let done = b.addr("var.m.T.Done");
                    b.mov(state, done);
                },
                |b| {
                    let one = b.konst(1);
                    let less = b.bin(BinOp::Sub, x, one);
                    let next = boxed(b, less);
                    b.mov(state, next);
                },
            );
            extra(b, state);
        },
    );
    b.ret(Some(count));
    b
}

fn eval(function: LirFn, arg: u64) -> (u64, usize) {
    let functions: Vec<LirFn> = [function]
        .into_iter()
        .chain(runtime::functions(Profile::Release))
        .collect();
    let mut machine = Machine::new(
        &functions,
        &[singleton_block("var.m.T.Done", 1)],
        Profile::Release,
    );
    let result = machine.call("m.f", &[arg]).unwrap();
    (result, machine.allocs)
}

#[test]
fn a_loop_state_becomes_two_registers() {
    assert_eq!(eval(countdown(|_, _| {}).finish(), 9), (10, 10));
    let (function, text) = after(countdown(|_, _| {}));
    for gone in ["rt.alloc", "load", "store", "addr"] {
        assert!(!text.contains(gone), "{gone}: {text}");
    }
    assert_eq!(eval(function, 9), (10, 0));
}

#[test]
fn counts_of_a_replaced_block_go_with_it() {
    let count = |b: &mut FnBuilder, v| {
        b.call_void("rt.inc", &[v]);
        b.call_void("rt.drop", &[v]);
    };
    let (function, text) = after(countdown(count));
    assert!(!text.contains("rt."), "{text}");
    assert_eq!(eval(function, 9), (10, 0));
}

#[test]
fn an_escape_of_any_alias_keeps_the_whole_group() {
    type Use = fn(&mut FnBuilder, VReg);
    let uses: [(&str, Use); 10] = [
        ("a drop that reads the payload", |b, v| {
            b.call_void("rt.drop.m.T", &[v]);
        }),
        ("a call", |b, v| b.call_void("rt.log", &[v])),
        ("a copy passed to a call", |b, v| {
            let copy = b.fresh();
            b.mov(copy, v);
            b.call_void("rt.log", &[copy]);
        }),
        ("a stored value", |b, v| b.store(0, 0, v)),
        ("a store after the block is built", |b, v| b.store(v, 8, 0)),
        ("another offset", |b, v| {
            b.load(v, 16);
        }),
        ("a byte load", |b, v| {
            b.load8(v, 0);
        }),
        ("arithmetic", |b, v| {
            b.bin(BinOp::Add, v, 0);
        }),
        ("a return", |b, v| b.if_(0, |b| b.ret(Some(v)))),
        ("an unknown definition", |b, v| {
            let other = b.call("m.g", &[]);
            b.mov(v, other);
        }),
    ];
    for (what, extra) in uses {
        let before = countdown(extra).finish();
        let (function, text) = after(countdown(extra));
        assert_eq!(function, before, "{what}: {text}");
    }
}

#[test]
fn a_parameter_an_unknown_symbol_and_a_partial_block_stay() {
    // The self tail call moves the block into a parameter
    let mut b = FnBuilder::new("m.f", 1, None);
    let next = boxed(&mut b, 0);
    b.mov(0, next);
    b.jump(0);
    let before = b.finish();
    let mut function = before.clone();
    run(&mut function, &words(&[]));
    assert_eq!(function, before);

    // `rt.heap_ptr` is memory, not a variant
    let mut b = FnBuilder::new("m.f", 0, None);
    let word = b.addr("rt.heap_ptr");
    let value = b.load(word, 0);
    b.ret(Some(value));
    assert!(after(b).1.contains("addr rt.heap_ptr"));

    // Read before its payload is written; written in another block; and a larger block
    for (size, read_early, split) in [(16, true, false), (16, false, true), (24, false, false)] {
        let mut b = FnBuilder::new("m.f", 1, None);
        let size = b.konst(size);
        let block = b.call("rt.alloc", &[size]);
        b.store(block, 0, 0);
        if read_early {
            b.load(block, 0);
        }
        if split {
            b.if_(0, |_| {});
        }
        b.store(block, 8, 0);
        let value = b.load(block, 8);
        b.ret(Some(value));
        assert!(after(b).1.contains("rt.alloc"));
    }
}

#[test]
fn a_variant_inside_a_scalarized_variant_follows_on_the_next_run() {
    // Err(Done) matched by its payload's tag
    let mut b = FnBuilder::new("m.f", 1, None);
    let done = b.addr("var.m.T.Done");
    let outer = boxed(&mut b, done);
    let inner = b.load(outer, 8);
    let tag = b.load(inner, 0);
    b.ret(Some(tag));
    let mut function = b.finish();
    let words = words(&[singleton_block("var.m.T.Done", 1)]);
    run(&mut function, &words);
    assert!(!dump(&[function.clone()], &[]).contains("rt.alloc"));
    run(&mut function, &words);
    assert!(!dump(&[function.clone()], &[]).contains("load"));
    assert_eq!(eval(function, 0), (1, 0));
}

#[test]
fn only_a_two_word_constant_is_replaced() {
    for (constant, replaced) in [(&[4, 7][..], true), (&[4, 7, 9], false), (&[4], false)] {
        let block = RoData {
            name: "const.0".to_owned(),
            bytes: constant
                .iter()
                .flat_map(|w: &i64| w.to_le_bytes())
                .collect(),
        };
        let mut b = FnBuilder::new("m.f", 1, None);
        let at = b.addr("const.0");
        let (tag, payload) = (b.load(at, 0), b.load(at, 8));
        let sum = b.bin(BinOp::Add, tag, payload);
        b.ret(Some(sum));
        let mut function = b.finish();
        run(&mut function, &words(&[block]));
        let text = dump(&[function.clone()], &[]);
        assert_eq!(!text.contains("addr const.0"), replaced, "{text}");
        if replaced {
            assert_eq!(eval(function, 0), (11, 0));
        }
    }
}

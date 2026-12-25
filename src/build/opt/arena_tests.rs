//! The watermark pass: which functions it rewrites, and what `rt.heap_ptr` does under them.

use std::path::Path;

use crate::build::lir::{FnBuilder, LirFn, LirProgram, Term, dump};
use crate::build::lir_eval::Machine;
use crate::build::{Profile, check, lower_with, runtime};
use crate::check::Options;

// `tests/e2e/arena.lf`, lowered as `profile`
fn lowered(profile: Profile) -> LirProgram {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e/arena.lf");
    let program = check(&[source], &Options::default()).unwrap();
    lower_with(&program, profile).unwrap()
}

fn with_machine(program: &LirProgram, test: impl FnOnce(&mut Machine)) {
    let functions: Vec<LirFn> = program
        .functions
        .iter()
        .cloned()
        .chain(runtime::functions())
        .collect();
    test(&mut Machine::new(&functions, &program.rodata));
}

fn heap_ptr(m: &Machine) -> u64 {
    m.load(m.symbol("rt.heap_ptr"))
}

fn heap_end(m: &Machine) -> u64 {
    m.load(m.symbol("rt.heap_end"))
}

// How far 10,000 calls of `name` move the heap pointer, in bytes, after one that maps a chunk
fn growth(profile: Profile, name: &str, args: &[&[u8]], ints: &[u64]) -> u64 {
    let mut grown = 0;
    with_machine(&lowered(profile), |m| {
        let texts = args.iter().map(|arg| m.text(arg)).collect::<Vec<_>>();
        let args = [&texts, ints].concat();
        m.call(name, &args).unwrap();
        let (start, end) = (heap_ptr(m), heap_end(m));
        for _ in 0..10_000 {
            m.call(name, &args).unwrap();
            // Every call gives back what it took, not just the last
            if profile == Profile::Release {
                assert_eq!((heap_ptr(m), heap_end(m)), (start, end), "{name}");
            }
        }
        grown = heap_ptr(m) - start;
    });
    grown
}

#[test]
fn ten_thousand_scalar_calls_leave_the_heap_flat() {
    let none: &[&[u8]] = &[];
    let cases = [
        // Text, with a self tail call; Text; a Result; Text and `Nothing`
        ("arena.digits_from", none, &[1234, 0][..]),
        ("arena.same", &[b"HeLLo", b"hEllO"], &[]),
        ("arena.price", none, &[7]),
        ("arena.report", none, &[7]),
    ];
    for (name, texts, ints) in cases {
        assert!(growth(Profile::Debug, name, texts, ints) > 0, "{name}");
        assert_eq!(growth(Profile::Release, name, texts, ints), 0, "{name}");
    }
}

#[test]
fn a_call_that_maps_a_chunk_does_not_reset() {
    with_machine(&lowered(Profile::Release), |m| {
        m.call("arena.price", &[7]).unwrap();
        let end = heap_end(m);
        // Eight bytes left: `price` needs sixteen, so it maps a second chunk
        m.store(m.symbol("rt.heap_ptr"), end - 8);
        assert_eq!(m.call("arena.price", &[7]), Ok(7));
        let second = (heap_ptr(m), heap_end(m));
        assert_ne!(second.1, end);
        assert_eq!(second.0, second.1 - (4 << 20) + 16);
        assert_eq!(m.call("arena.price", &[7]), Ok(7));
        assert_eq!((heap_ptr(m), heap_end(m)), second);
    });
}

#[test]
fn only_scalar_functions_that_allocate_and_return_are_rewritten() {
    let (debug, mut after) = (lowered(Profile::Debug), lowered(Profile::Debug));
    super::run(&mut after);
    let rewritten: Vec<&str> = debug
        .functions
        .iter()
        .zip(&after.functions)
        .filter(|(before, after)| before != after)
        .map(|(before, _)| before.name.as_str())
        .collect();
    // `label` and `pair` return heap values, and `digits` tail calls `digits_from`
    assert_eq!(
        rewritten,
        [
            "arena.digits_from",
            "arena.same",
            "arena.price",
            "arena.report",
            "arena.main"
        ]
    );
    assert_eq!(debug.entry, after.entry);
}

// A scalar function that is inlined into a loop of a function returning a heap value, which has
// no watermark of its own, still resets on every iteration
#[test]
fn an_inlined_function_keeps_its_reset() {
    let release = lowered(Profile::Release);
    let find = |name: &str| release.functions.iter().find(|f| f.name == name).unwrap();
    let text = dump(&[find("arena.priced").clone()], &[]);
    assert!(!text.contains("arena.same("), "{text}");
    assert!(text.contains("rt.heap_ptr"), "{text}");
    let used = |n| {
        let mut used = 0;
        with_machine(&release, |m| {
            m.call("arena.priced", &[n]).unwrap();
            let start = heap_ptr(m);
            m.call("arena.priced", &[n]).unwrap();
            used = heap_ptr(m) - start;
        });
        used
    };
    // Both sums have as many digits
    assert_eq!(used(100), used(140));
}

// A program of one function `m.f(n)` built by `body`, after the pass
fn optimized(returns_scalar: bool, body: impl FnOnce(&mut FnBuilder)) -> LirFn {
    let mut b = FnBuilder::new("m.f", 1, Some(0));
    body(&mut b);
    let mut program = LirProgram {
        functions: vec![LirFn {
            returns_scalar,
            ..b.finish()
        }],
        entry: FnBuilder::new("rt.entry", 0, None).finish(),
        rodata: Vec::new(),
        sites: Vec::new(),
    };
    super::run(&mut program);
    program.functions.remove(0)
}

#[test]
fn a_self_tail_call_skips_the_save_and_every_return_shares_the_reset() {
    let function = optimized(true, |b| {
        b.call("rt.int_to_text", &[0]);
        b.if_(0, |b| b.jump(0));
        b.ret(Some(0));
    });
    assert_eq!(
        dump(&[function], &[]),
        "fn m.f params=1 vregs=9 stack=site.0
b0:
  v2 = addr rt.heap_ptr
  v3 = addr rt.heap_end
  v4 = load v2, 0
  v5 = load v3, 0
  jump b1
b1:
  v1 = call rt.int_to_text(v0)
  branch v0, b2, b3
b2:
  jump b1
b3:
  jump b4
b4:
  v6 = move v0
  jump b5
b5:
  v7 = load v3, 0
  v8 = eq v7, v5
  branch v8, b6, b7
b6:
  store v2, 0, v4
  jump b7
b7:
  ret v6
"
    );
}

#[test]
fn a_function_that_cannot_allocate_or_returns_a_pointer_is_unchanged() {
    let blocks = |scalar, callee: &str| {
        optimized(scalar, |b| {
            let v = b.call(callee, &[0]);
            b.ret(Some(v));
        })
        .blocks
        .len()
    };
    assert_eq!(blocks(true, "rt.log"), 1);
    assert_eq!(blocks(false, "rt.trim"), 1);
    assert_eq!(blocks(true, "rt.trim"), 5);
    let tail = optimized(true, |b| {
        b.call("rt.trim", &[0]);
        b.tail_call("m.g");
    });
    assert_eq!(tail.blocks.len(), 1);
    assert_eq!(tail.blocks[0].term, Term::TailCall("m.g".to_owned()));
}

//! Lowering: dumps of small functions, and every shared case run through the LIR evaluator.

use super::Error;
use super::*;
use crate::build::Profile;
use crate::build::lir::dump;
use crate::build::lir_eval::{run_full, run_program};
use crate::tir::{TirKind, Type};

#[path = "../../tests/support/mod.rs"]
mod support;

use support::tir::*;

#[test]
fn line_subtotal_lowers_as_in_the_worked_example() {
    let mut p = Program::default();
    p.module("order", "");
    let line = p.param("line", Type::Nominal(0));
    let f = p.declare("line_subtotal", Type::Int);
    let field_of = |i| field(local(line, Type::Nominal(0)), i, Type::Int);
    p.define(
        f,
        14,
        vec![line],
        TirBody::Stmts(vec![ret(at(mul(field_of(1), field_of(2)), 21, 10, 1))]),
    );
    let lowered = lower(&p.finish(f), Profile::Debug, Abi::Stack).unwrap();
    assert_eq!(
        dump(&lowered.functions, &lowered.sites),
        "fn order.line_subtotal params=1 vregs=4 stack=site.0
b0:
  v1 = load v0, 8
  v2 = load v0, 16
  v3 = mul.chk v1, v2 @site.1
  ret v3

site.0 fault L077 order.lf:14:1
site.1 fault L040 order.lf:21:10
"
    );
    let report = |name: &str| {
        lowered
            .rodata
            .iter()
            .find(|block| block.name == name)
            .map(|block| block.bytes.clone())
    };
    assert_eq!(
        report("site.1"),
        Some(
            text_block(
                "site.1",
                "fault L040: arithmetic overflow\n  --> order.lf:21:10\n   |\n21 | \n   |          ^\n"
            )
            .bytes
        )
    );
}

#[test]
fn a_returned_self_call_jumps_to_the_entry_and_any_other_call_stays_a_call() {
    let mut p = Program::default();
    p.module("m", "");
    let swap = p.declare("swap", Type::Int);
    let (a, b) = (p.param("a", Type::Int), p.param("b", Type::Int));
    p.define(
        swap,
        1,
        vec![a, b],
        TirBody::Stmts(vec![ret(call(
            swap,
            vec![local(b, Type::Int), local(a, Type::Int)],
            Type::Int,
        ))]),
    );
    let count = p.declare("count", Type::Int);
    let n = p.param("n", Type::Int);
    p.define(
        count,
        5,
        vec![n],
        TirBody::Stmts(vec![ret(add(
            int(1),
            call(count, vec![local(n, Type::Int)], Type::Int),
        ))]),
    );
    let lowered = lower(&p.finish(count), Profile::Debug, Abi::Stack).unwrap();
    assert_eq!(
        dump(&lowered.functions, &lowered.sites),
        "fn m.swap params=2 vregs=4 stack=site.0
b0:
  v2 = move v1
  v3 = move v0
  v0 = move v2
  v1 = move v3
  jump b0

fn m.count params=1 vregs=4 stack=site.1
b0:
  v1 = const 1
  v2 = call m.count(v0)
  v3 = add.chk v1, v2 @site.2
  ret v3

site.0 fault L077 m.lf:1:1
site.1 fault L077 m.lf:5:1
site.2 fault L040 m.lf:1:1
"
    );
}

#[test]
fn a_returned_call_of_another_function_tail_calls_and_its_group_shares_one_width() {
    let mut p = Program::default();
    p.module("m", "");
    let (wide, narrow) = (p.declare("wide", Type::Int), p.declare("narrow", Type::Int));
    let n = p.param("n", Type::Int);
    p.define(
        narrow,
        1,
        vec![n],
        TirBody::Stmts(vec![ret(call(
            wide,
            vec![local(n, Type::Int), local(n, Type::Int)],
            Type::Int,
        ))]),
    );
    let (first, second) = (p.param("a", Type::Int), p.param("b", Type::Int));
    p.define(
        wide,
        5,
        vec![first, second],
        TirBody::Stmts(vec![ret(call(
            narrow,
            vec![local(second, Type::Int)],
            Type::Int,
        ))]),
    );
    let outer = p.declare("outer", Type::Int);
    let value = p.param("x", Type::Int);
    p.define(
        outer,
        9,
        vec![value],
        TirBody::Stmts(vec![ret(add(
            int(1),
            call(narrow, vec![local(value, Type::Int)], Type::Int),
        ))]),
    );
    let lowered = lower(&p.finish(outer), Profile::Debug, Abi::Stack).unwrap();
    assert_eq!(
        dump(&lowered.functions, &lowered.sites),
        "fn m.narrow params=2 vregs=4 stack=site.0
b0:
  v2 = move v0
  v3 = move v0
  v0 = move v2
  v1 = move v3
  tailcall m.wide

fn m.wide params=2 vregs=3 stack=site.1
b0:
  v2 = move v1
  v0 = move v2
  tailcall m.narrow

fn m.outer params=1 vregs=5 stack=site.2
b0:
  v1 = const 1
  v2 = const 0
  v3 = call m.narrow(v0, v2)
  v4 = add.chk v1, v3 @site.3
  ret v4

site.0 fault L077 m.lf:1:1
site.1 fault L077 m.lf:5:1
site.2 fault L077 m.lf:9:1
site.3 fault L040 m.lf:1:1
"
    );
}

#[test]
fn entry_exits_with_the_integer_main_returns() {
    let program = |ret, body| {
        let mut p = Program::default();
        p.module("m", "");
        let main = p.declare("main", ret);
        p.define(main, 1, vec![], TirBody::Stmts(body));
        p.finish(main)
    };
    let code = Type::Bound { lo: 0, hi: 255 };
    let source = program(code, vec![TirStmt::Return(int(255))]);
    for profile in [Profile::Debug, Profile::Release] {
        let lowered = lower(&source, profile, Abi::Stack).unwrap();
        assert_eq!(run_program(&lowered, &[b"./lingua-out"]).0, 255);
    }
}

#[test]
fn entry_builds_process_only_when_main_takes_it() {
    let lowered = lower(&main_program("", vec![]), Profile::Debug, Abi::Stack).unwrap();
    assert_eq!(
        dump(&[lowered.entry], &[]),
        "fn rt.entry params=0 vregs=1\nb0:\n  call m.main()\n  v0 = const 0\n  call rt.sys_exit(v0)\n  ret\n"
    );
}

#[test]
fn every_case_runs_in_the_lir_evaluator() {
    let mut failures = Vec::new();
    let cases = support::cases::all();
    for (case, profile) in cases
        .iter()
        .flat_map(|case| [Profile::Debug, Profile::Release].map(|profile| (case, profile)))
    {
        let lowered = lower(&case.program, profile, Abi::Stack).unwrap();
        let argv: Vec<&[u8]> = std::iter::once(&b"./lingua-out"[..])
            .chain(case.args.iter().map(Vec::as_slice))
            .collect();
        let (exit, stderr) = run_program(&lowered, &argv);
        if (exit, stderr.as_str()) != (case.exit, case.stderr.as_str()) {
            failures.push(format!(
                "{} ({profile:?}): expected exit {} and {:?}\n  got exit {exit} and {stderr:?}",
                case.name, case.exit, case.stderr
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn comptime_and_resource_nodes_are_internal_errors() {
    let read = expr(Type::Nothing, TirKind::FsRead(Box::new(text("x"))));
    let err = lower(
        &main_program("", vec![TirStmt::Expr(read)]),
        Profile::Debug,
        Abi::Stack,
    )
    .unwrap_err();
    assert!(
        matches!(&err, Error::Internal(text) if text.starts_with("internal error: ")),
        "{err:?}"
    );
}

#[test]
fn only_money_percent_may_be_primitive() {
    let mut p = Program::default();
    p.module("m", "");
    let main = p.declare("main", Type::Nothing);
    p.define(main, 1, vec![], TirBody::Primitive);
    assert_eq!(
        lower(&p.finish(main), Profile::Debug, Abi::Stack).unwrap_err(),
        Error::Internal("internal error: `m.main` is not an allowed primitive".to_owned())
    );
}

// `{word, ...}` as rodata bytes
fn block(words: &[i64]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

// The symbols and bytes of the promoted blocks
fn consts(lowered: &LirProgram) -> Vec<(&str, &[u8])> {
    lowered
        .rodata
        .iter()
        .filter(|data| data.name.starts_with("const."))
        .map(|data| (data.name.as_str(), data.bytes.as_slice()))
        .collect()
}

fn compounds() -> TirProgram {
    let mut p = Program::default();
    p.module("m", "");
    let row = p.symbol("Row", SymbolKind::Type(TypeKind::Sum), Type::Nothing);
    let boxed = p.sum("Boxed", &[("Empty", None), ("Full", Some(Type::Int))]);
    let main = p.declare("main", Type::Nothing);
    let record = |fields| expr(Type::Nominal(row), TirKind::Record(row, fields));
    let digits = || list(Type::Int, vec![int(3), int(-1)]);
    let full = |payload| variant(boxed[1], Some(payload), Type::Nothing);
    let values = vec![
        digits(),
        record(vec![int(7), boolean(true), nothing()]),
        full(int(9)),
        full(nothing()),
        list(Type::Int, vec![]),
        digits(),
        // A pointer or a computed word keeps a block on the heap, but not the blocks in it
        list(Type::Text, vec![text("a")]),
        list(Type::List(Box::new(Type::Int)), vec![digits()]),
        list(Type::Int, vec![add(int(1), int(2))]),
        variant(boxed[0], None, Type::Nothing),
    ];
    p.define(
        main,
        1,
        vec![],
        stmts(values.into_iter().map(TirStmt::Expr).collect()),
    );
    p.finish(main)
}

#[test]
fn release_puts_compounds_of_immediates_in_rodata_once_each() {
    let program = compounds();
    let lowered = lower(&program, Profile::Release, Abi::Stack).unwrap();
    assert_eq!(
        consts(&lowered),
        [
            ("const.0", block(&[2, 3, -1]).as_slice()),
            ("const.1", block(&[7, 1, 0]).as_slice()),
            ("const.2", block(&[1, 9]).as_slice()),
            ("const.3", block(&[1, 0]).as_slice()),
            ("const.4", block(&[0]).as_slice()),
        ]
    );
    assert_eq!(
        dump(&lowered.functions, &[]),
        "fn m.main params=0 vregs=22 stack=site.0
b0:
  v0 = addr const.0
  v1 = addr const.1
  v2 = addr const.2
  v3 = addr const.3
  v4 = addr const.4
  v5 = addr const.0
  v6 = addr str.0
  v7 = const 16
  v8 = call rt.alloc(v7)
  v9 = const 1
  store v8, 0, v9
  store v8, 8, v6
  v10 = addr const.0
  v11 = const 16
  v12 = call rt.alloc(v11)
  v13 = const 1
  store v12, 0, v13
  store v12, 8, v10
  v14 = const 1
  v15 = const 2
  v16 = add v14, v15
  v17 = const 16
  v18 = call rt.alloc(v17)
  v19 = const 1
  store v18, 0, v19
  store v18, 8, v16
  v20 = addr var.m.Boxed.Empty
  v21 = const 0
  ret v21
"
    );
}

#[test]
fn debug_puts_no_compound_in_rodata() {
    let lowered = lower(&compounds(), Profile::Debug, Abi::Stack).unwrap();
    assert_eq!(consts(&lowered), []);
}

// `main` logs, for each index, what `match xs[i]` picks from arms that split both payloads
fn index_program(indices: &[i64]) -> TirProgram {
    let mut p = Program::default();
    p.module("m", "");
    let shape = p.sum("Shape", &[("Dot", None), ("Side", Some(Type::Int))]);
    let shape_ty = p.symbols[shape[0] as usize].ty.clone();
    let main = p.declare("main", Type::Nothing);
    let xs = p.local("xs", Type::List(Box::new(shape_ty.clone())));
    let mut body = vec![let_(
        xs,
        list(
            shape_ty.clone(),
            vec![
                variant(shape[0], None, shape_ty.clone()),
                variant(shape[1], Some(int(4)), shape_ty.clone()),
                variant(shape[1], Some(int(9)), shape_ty.clone()),
            ],
        ),
    )];
    for i in indices {
        let n = p.local("n", Type::Int);
        let (ok, err) = (prelude::OK, prelude::ERR);
        let side = |inner| pvariant(ok, Some(pvariant(shape[1], Some(inner))));
        body.push(log(match_(
            index(
                local(xs, Type::List(Box::new(shape_ty.clone()))),
                int(*i),
                true,
                bounds_result(shape_ty.clone()),
            ),
            vec![
                arm(
                    pvariant(err, Some(pvariant(prelude::NOT_AN_INTEGER, None))),
                    text("no"),
                ),
                arm(side(TirPat::LitInt(4)), text("four")),
                arm(pvariant(err, Some(TirPat::Wild)), text("out")),
                arm(
                    side(TirPat::Bind(n)),
                    concat(vec![local(n, Type::Int), text("!")]),
                ),
                arm(pvariant(ok, Some(TirPat::Wild)), text("dot")),
            ],
            Type::Text,
        )));
    }
    p.define(main, 1, vec![], stmts(body));
    p.finish(main)
}

#[test]
fn a_matched_checked_index_is_fused_in_release_only() {
    let program = index_program(&[0, 1, 2, 3, -1, i64::MIN, i64::MAX]);
    for (profile, fused) in [(Profile::Debug, false), (Profile::Release, true)] {
        let lowered = lower(&program, profile, Abi::Stack).unwrap();
        let text = dump(&lowered.functions, &lowered.sites);
        assert_eq!(text.contains("rt.list_index"), !fused, "{text}");
        assert_eq!(text.contains(" = ult "), fused, "{text}");
        assert_eq!(text.contains("rt.text_concat2("), fused, "{text}");
        let (exit, stderr) = run_program(&lowered, &[b"./lingua-out"]);
        assert_eq!(
            (exit, stderr.as_str()),
            (0, "dot\nfour\n9!\nout\nout\nout\nout\n")
        );
    }
}

// `_` or a binding of the whole `Result` needs the value, so it is still built
#[test]
fn an_index_matched_by_a_catch_all_is_not_fused() {
    for pat in [TirPat::Wild, TirPat::Bind(0)] {
        let program = main_program(
            "",
            vec![TirStmt::Match(
                index(
                    list(Type::Int, vec![]),
                    int(0),
                    true,
                    bounds_result(Type::Int),
                ),
                vec![stmt_arm(pat, vec![log(text("any"))])],
            )],
        );
        let lowered = lower(&program, Profile::Release, Abi::Stack).unwrap();
        assert!(dump(&lowered.functions, &[]).contains("rt.list_index"));
        assert_eq!(run_program(&lowered, &[b"./lingua-out"]).1, "any\n");
    }
}

#[test]
fn only_two_and_three_part_texts_skip_the_list() {
    for (parts, routine) in [
        (1, "rt.text_concat("),
        (2, "rt.text_concat2("),
        (3, "rt.text_concat3("),
        (4, "rt.text_concat("),
    ] {
        let body = vec![log(concat(vec![text("ab"); parts]))];
        let lowered = lower(&main_program("", body), Profile::Release, Abi::Stack).unwrap();
        let text = dump(&lowered.functions, &[]);
        assert!(text.contains(routine), "{text}");
        let want = format!("{}\n", "ab".repeat(parts));
        assert_eq!(run_program(&lowered, &[b"./lingua-out"]).1, want);
    }
}

// `main` returns `first`, which tail calls `second`, and it `first`: `first` takes `narrow`
// parameters and `second` `wide`
fn uneven_group(narrow: usize, wide: usize) -> tir::TirProgram {
    let mut p = Program::default();
    p.module("m", "");
    let (first, second) = (
        p.declare("first", Type::Int),
        p.declare("second", Type::Int),
    );
    for (id, takes, callee, passes) in
        [(first, narrow, second, wide), (second, wide, first, narrow)]
    {
        let params: Vec<_> = (0..takes).map(|_| p.param("p", Type::Int)).collect();
        let args = vec![local(params[0], Type::Int); passes];
        let body = TirBody::Stmts(vec![ret(call(callee, args, Type::Int))]);
        p.define(id, 1, params, body);
    }
    let main = p.declare("main", Type::Nothing);
    let args = vec![int(7); narrow];
    p.define(
        main,
        1,
        vec![],
        stmts(vec![log_int(call(first, args, Type::Int))]),
    );
    p.finish(main)
}

#[test]
fn a_group_is_padded_only_when_it_has_arguments_on_the_stack() {
    let params = |narrow, wide, abi| {
        let lowered = lower(&uneven_group(narrow, wide), Profile::Release, abi).unwrap();
        let text = dump(&lowered.functions, &[]);
        assert!(text.contains("tailcall m.second") && text.contains("tailcall m.first"));
        [lowered.functions[0].params, lowered.functions[1].params]
    };
    assert_eq!(params(2, 6, Abi::Stack), [6, 6]);
    assert_eq!(params(2, 6, Abi::Register), [2, 6]);
    assert_eq!(params(2, 7, Abi::Register), [7, 7]);
}

#[test]
fn five_variants_or_integers_are_searched_in_release_only() {
    // The arms are out of order, and `V1` has two
    let build = |variants: usize| {
        let mut p = Program::default();
        p.module("m", "");
        let names = ["V0", "V1", "V2", "V3", "V4", "V5"];
        let payload = |i| (i == 1).then_some(Type::Int);
        let of: Vec<_> = (0..variants).map(|i| (names[i], payload(i))).collect();
        let ids = p.sum("Sum", &of);
        let ty = p.symbols[ids[0] as usize].ty.clone();
        let main = p.declare("main", Type::Nothing);
        let mut arms = vec![arm(pvariant(ids[1], Some(TirPat::LitInt(4))), text("four"))];
        arms.extend((0..variants).rev().map(|i| {
            arm(
                pvariant(ids[i], (i == 1).then_some(TirPat::Wild)),
                text(names[i]),
            )
        }));
        let mut values: Vec<_> = (0..variants)
            .map(|i| variant(ids[i], (i == 1).then(|| int(5)), ty.clone()))
            .collect();
        values.push(variant(ids[1], Some(int(4)), ty));
        let shown = values
            .into_iter()
            .map(|value| log(match_(value, arms.clone(), Type::Text)));
        p.define(main, 1, vec![], stmts(shown.collect()));
        (p.finish(main), names[..variants].join("\n") + "\nfour\n")
    };
    for (variants, profile, searched) in [
        (4, Profile::Release, false),
        (5, Profile::Release, true),
        (6, Profile::Release, true),
        (6, Profile::Debug, false),
    ] {
        let (program, want) = build(variants);
        let lowered = lower(&program, profile, Abi::Stack).unwrap();
        let text = dump(&lowered.functions, &[]);
        assert_eq!(text.contains(" = lt "), searched, "{text}");
        assert_eq!(run_program(&lowered, &[b"./lingua-out"]), (0, want));
    }
}

#[test]
fn an_overflow_check_the_ranges_disprove_is_not_emitted() {
    // The dump of an `f` that computes `op`
    let body = |op: &str| {
        let source = format!(
            "fn f(a: Int in 1 through 10, n: Int) -> Int\n  pure\n  example \"one\"\n    a: 1\n    n: 1\n    -> 0\n  end\n\n  let x = {op}\n  return 0\nend fn f\n\nfn main() -> Nothing\n  pure\n\n  return nothing\nend fn main\n"
        );
        let program = crate::check::link_source("m", &source).unwrap();
        let lowered = lower(&program, Profile::Debug, Abi::Stack).unwrap();
        dump(&lowered.functions[..1], &lowered.sites)
    };
    for op in ["a + a", "a - 11", "a * a", "a * 922337203685477580"] {
        let text = body(op);
        assert!(!text.contains("chk"), "{op}\n{text}");
        assert!(!text.contains("L040"), "{op}\n{text}");
    }
    // One value past the limit is enough, and `/`, `%`, and `-n` keep their checks
    for op in [
        "a + 9223372036854775798",
        "a * 922337203685477581",
        "n + a",
        "a - n",
        "a / 2",
        "a % 2",
        "-a",
    ] {
        let text = body(op);
        assert_eq!(text.matches(".chk").count(), 1, "{op}\n{text}");
    }
    // `abs` compares only if its operand may be negative, and faults only on `INT_MIN`
    for (op, compares, faults) in [
        ("abs(a)", false, false),
        ("abs(a - 5)", true, false),
        ("abs(n)", true, true),
    ] {
        let text = body(op);
        assert_eq!(text.contains(" = ge "), compares, "{op}\n{text}");
        assert_eq!(text.contains("L040"), faults, "{op}\n{text}");
    }
}

fn main_of(body: &str) -> LirProgram {
    let source = format!("fn main() -> Nothing\n  pure\n\n{body}  return nothing\nend fn main\n");
    let program = crate::check::link_source("m", &source).unwrap();
    lower(&program, Profile::Debug, Abi::Stack).unwrap()
}

// The debug heap never frees, so what is mapped is all that was ever allocated, and the rest of
// the last 4 MiB chunk
#[test]
fn self_updates_allocate_at_most_four_times_the_list() {
    let appended = main_of(
        "  var xs: List<Int> = []
  for i in 0 until 600000
    set xs = append(xs, i)
  end
  log(\"{length(xs)}\")
",
    );
    let run = run_full(&appended, Profile::Debug, &[b"m"], 1000);
    assert_eq!(run.output.1, b"600000\n");
    let most = 4 * 8 * 600_000 + (4 << 20);
    assert!(run.peak <= most, "{} bytes", run.peak);

    let put = main_of(
        "  var xs = repeat(item: false, count: 100000)
  for i in 0 until 100000
    let before = xs[i] or fail \"inside\"
    if before == false
      set xs = put(xs, index: i, item: true) or fail \"inside\"
    end
  end
  let last = xs[99999] or fail \"inside\"
  assert last, \"every element is set\"
",
    );
    let run = run_full(&put, Profile::Debug, &[b"m"], 1000);
    assert_eq!(run.output.2, 0);
    // Two lists, and a `Result` for each index
    assert!(run.peak <= 4 << 20, "{} bytes", run.peak);
}

#[test]
fn only_a_read_of_the_whole_list_makes_the_next_update_copy() {
    // The list is larger than a chunk, so each copy is a mapping
    let maps = |read: &str| {
        let body = format!(
            "  var xs = repeat(item: 1, count: 600000)
  set xs = put(xs, index: 0, item: 2) or fail \"inside\"
{read}  set xs = put(xs, index: 1, item: 3) or fail \"inside\"
  assert length(xs) == 600000, \"no element is lost\"
"
        );
        let run = run_full(&main_of(&body), Profile::Debug, &[b"m"], 1000);
        assert_eq!(run.output.2, 0, "{read}");
        run.maps
    };
    let base = maps("");
    for read in [
        "  log(\"{length(xs)}\")\n",
        "  let x = xs[0] or fail \"inside\"\n  log(\"{x}\")\n",
        "  set xs = put(xs, index: length(xs) - 1, item: 4) or fail \"inside\"\n",
        "  if length(xs) == 0\n    let ys = xs\n    log(\"{length(ys)}\")\n  end\n",
    ] {
        assert_eq!(maps(read), base, "{read}");
    }
    for read in [
        "  let ys = xs\n  log(\"{length(ys)}\")\n",
        "  for x in xs\n    assert x > 0, \"a count\"\n  end\n",
        "  log(\"{length([xs])}\")\n",
        "  set xs = xs\n",
    ] {
        assert_eq!(maps(read), base + 1, "{read}");
    }
}

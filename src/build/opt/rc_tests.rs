//! Reference counting: what the pass writes, and what the heap does under it. The evaluator
//! holds every block to one `rt.free` and spoils what is freed; `opt::tests` runs each
//! `tests/e2e` case that way and requires a clean exit to leave nothing live.

use std::fmt::Write as _;

use crate::build::lir::{Abi, LirProgram, dump};
use crate::build::lir_eval::{Machine, Run, run_full, run_with_stdin};
use crate::build::runtime::{self, COUNT, SIZE};
use crate::build::{Profile, lower_with};
use crate::check::link_source;

const MIB: usize = 1 << 20;

fn lowered(source: &str) -> LirProgram {
    lower_with(
        &link_source("m", source).unwrap(),
        Profile::Release,
        Abi::Stack,
    )
    .unwrap()
}

// `types`, then a `main` of `body`, which logs `want` and leaves nothing on the heap
fn run(types: &str, body: &str, want: &str) -> Run {
    let source =
        format!("{types}fn main() -> Nothing\n  pure\n\n{body}  return nothing\nend fn main\n");
    let run = run_full(&lowered(&source), Profile::Release, &[b"m"], 1000);
    let (_, stderr, exit) = &run.output;
    assert_eq!((String::from_utf8_lossy(stderr).as_ref(), *exit), (want, 0));
    assert_eq!(run.live, 0, "leaked blocks");
    run
}

#[test]
fn building_a_list_by_joins_is_linear_and_bounded() {
    let run = run(
        "",
        "  var xs: List<Int> = []
  for i in 0 until 50000
    set xs = join(left: xs, right: [i])
  end
  log(\"{length(xs)}\")
",
        "50000\n",
    );
    // A mapping per doubling past the slab's largest class, where copying would map every time
    assert!(run.maps <= 6, "{} mappings", run.maps);
    assert!(run.peak < 8 * MIB, "{} bytes", run.peak);
}

#[test]
fn a_million_allocating_iterations_stay_under_eight_mebibytes() {
    let run = run(
        "type Pair\n  left: Text\n  right: List<Text>\nend type Pair\n\n",
        "  var kept: Pair = Pair(left: \"\", right: [])
  for i in 0 until 1000000
    set kept = Pair(left: \"{i}\", right: [kept.left])
  end
  log(kept.left)
",
        "999999\n",
    );
    assert_eq!(run.maps, 1);
    assert!(run.peak < 8 * MIB, "{} bytes", run.peak);
}

// Dropping recursively would need a frame per link. The evaluator recurses on this thread's
// stack too, so a deep drop would overflow it
#[test]
fn a_deep_value_is_dropped_without_recursion() {
    run(
        "type Chain\n  Link(Node)\n  End\nend type Chain\n
type Node\n  label: Text\n  next: Chain\nend type Node\n\n",
        "  var chain: Chain = End
  for i in 0 until 100000
    set chain = Link(Node(label: \"{i}\", next: chain))
  end
  log(\"built\")
",
        "built\n",
    );
}

#[test]
fn a_value_passed_along_is_not_counted() {
    let program = lowered(
        "fn grow(xs: List<Text>, n: Int) -> List<Text>
  pure
  example \"none\"
    xs: []
    n: 0
    -> []
  end

  if n == 0
    return xs
  end
  return grow(xs: join(left: xs, right: [\"{n}\"]), n: n - 1)
end fn grow

fn both(xs: List<Text>) -> List<Text>
  pure
  example \"none\"
    xs: []
    -> []
  end

  return join(left: xs, right: xs)
end fn both

fn main() -> Nothing
  pure

  log(\"{length(both(grow(xs: [], n: 3)))}\")
  return nothing
end fn main
",
    );
    let find = |name: &str| {
        let function = program.functions.iter().find(|f| f.name == name).unwrap();
        dump(std::slice::from_ref(function), &[])
    };
    let grow = find("m.grow");
    assert!(!grow.contains("rt.inc"), "{grow}");
    assert!(grow.contains("call rt.join.heap(v0,"), "{grow}");
    // The parts of the text and the one-element list are dropped, and never `xs`
    assert_eq!(grow.matches("rt.drop.List<Text>").count(), 2, "{grow}");
    assert!(!grow.contains("rt.drop.List<Text>(v0)"), "{grow}");
    // A list joined to itself has a second owner, so `join` cannot write to what it reads.
    // The count is inlined
    let both = find("m.both");
    assert!(both.contains("load v0, -8"), "{both}");
    assert!(both.contains("store v0, -8"), "{both}");
}

#[test]
fn a_type_that_contains_itself_shares_one_drop_function() {
    let mut types = String::from("type Tree\n  Leaf(Text)\n  Fork(List<Tree>)\nend type Tree\n\n");
    let _ = write!(
        types,
        "type Row\n  tree: Tree\n  name: Text\nend type Row\n\n"
    );
    let body = "  let tree = Fork([Leaf(\"{1}\"), Leaf(\"{2}\")])
  let row = Row(tree: Fork([tree, tree]), name: \"{3}\")
  log(row.name)
";
    run(&types, body, "3\n");
    let program = lowered(&format!(
        "{types}fn main() -> Nothing\n  pure\n\n{body}  return nothing\nend fn main\n"
    ));
    let drops: Vec<(&str, u32)> = program
        .functions
        .iter()
        .filter(|f| f.name.starts_with("rt.drop."))
        .map(|f| (f.name.as_str(), f.params))
        .collect();
    let recursive = drops.iter().filter(|(_, params)| *params == 2).count();
    assert_eq!(recursive, 1, "{drops:?}");
    assert!(drops.contains(&("rt.drop.m.Row", 1)), "{drops:?}");
}

fn with_machine(test: impl FnOnce(&mut Machine)) {
    let functions = runtime::functions(Profile::Release);
    test(&mut Machine::new(&functions, &[], Profile::Release));
}

fn count(m: &Machine, ptr: u64) -> i64 {
    m.load(ptr.wrapping_add_signed(COUNT.into())).cast_signed()
}

#[test]
fn a_freed_block_is_the_next_of_its_size() {
    with_machine(|m| {
        for (bytes, size) in [
            (0, 32),
            (16, 32),
            (17, 64),
            (4080, 4096),
            (4081, 64 << 10),
            ((64 << 10) - 15, 128 << 10),
        ] {
            let mut alloc = || m.call("rt.alloc", &[bytes]).unwrap();
            let (a, b) = (alloc(), alloc());
            assert_eq!(m.load(a.wrapping_add_signed(SIZE.into())), size, "{bytes}");
            assert_eq!(count(m, a), 1);
            m.call("rt.inc", &[a]).unwrap();
            m.call("rt.drop", &[a]).unwrap();
            assert!(m.live.contains(&a));
            m.call("rt.drop", &[a]).unwrap();
            assert!(!m.live.contains(&a));
            assert_eq!(m.call("rt.alloc", &[bytes]), Ok(a), "{bytes}");
            for block in [a, b] {
                m.call("rt.drop", &[block]).unwrap();
            }
        }
        assert_eq!(m.mapped, 4 * MIB, "large blocks are unmapped");
    });
}

#[test]
fn an_immortal_block_is_never_counted_or_freed() {
    with_machine(|m| {
        let text = m.text(b"abc");
        for name in ["rt.inc", "rt.drop", "rt.drop"] {
            m.call(name, &[text]).unwrap();
            assert_eq!(count(m, text), runtime::IMMORTAL);
        }
        assert_eq!(count(m, m.symbol(runtime::OUT_OF_RANGE)), runtime::IMMORTAL);
        // Nor grown in place, even with nothing to add
        let (list, none) = (m.list(&[1, 2]), m.list(&[]));
        let joined = m.call("rt.join", &[list, none]).unwrap();
        assert_ne!(joined, list);
        assert_eq!(m.read_list(joined), [1, 2]);
    });
}

#[test]
fn join_grows_a_sole_owner_in_place_and_copies_a_shared_one() {
    with_machine(|m| {
        let (three, one, none) = (m.list(&[1, 2, 3]), m.list(&[4]), m.list(&[]));
        // 32 bytes of data in a block with room for 48
        let list = m.call("rt.join", &[three, none]).unwrap();
        let grown = m.call("rt.join", &[list, one]).unwrap();
        assert_eq!(grown, list);
        assert_eq!(m.read_list(grown), [1, 2, 3, 4]);

        m.call("rt.inc", &[grown]).unwrap();
        let copy = m.call("rt.join", &[grown, one]).unwrap();
        assert_ne!(copy, grown);
        assert_eq!(count(m, grown), 1);
        assert_eq!(m.read_list(grown), [1, 2, 3, 4]);
        assert_eq!(m.read_list(copy), [1, 2, 3, 4, 4]);

        // Full, so it moves, and the old block is freed
        let moved = m.call("rt.join", &[copy, three]).unwrap();
        assert_eq!(m.read_list(moved), [1, 2, 3, 4, 4, 1, 2, 3]);
        assert!(!m.live.contains(&copy));
    });
}

#[test]
fn the_list_functions_count_the_elements_they_share() {
    with_machine(|m| {
        let [a, b, c] = [1, 2, 3].map(|n| m.call("rt.int_to_text", &[n]).unwrap());
        let list = m.list(&[a, b]);
        let mut expect = |name: &str, args: &[u64], elems: &[u64], counts: [i64; 3]| {
            let mut out = m.call(name, args).unwrap();
            if matches!(name, "rt.slice.heap" | "rt.put.heap") {
                out = m.load(out + 8);
            }
            assert_eq!(m.read_list(out), elems, "{name}");
            assert_eq!([a, b, c].map(|v| count(m, v)), counts, "{name}");
        };
        // Each result keeps its elements, so the counts add up
        expect("rt.slice.heap", &[list, 1, 2], &[b], [1, 2, 1]);
        expect("rt.reverse.heap", &[list], &[b, a], [2, 3, 1]);
        expect("rt.append.heap", &[list, c], &[a, b, c], [3, 4, 2]);
        expect("rt.put.heap", &[list, 0, c], &[c, b], [3, 5, 3]);
        expect("rt.repeat.heap", &[c, 3], &[c, c, c], [3, 5, 6]);
        expect("rt.repeat.heap", &[c, 0], &[], [3, 5, 6]);
    });
}

#[test]
fn join_counts_the_elements_it_shares_and_moves_the_ones_it_need_not() {
    with_machine(|m| {
        let text = |m: &mut Machine| m.call("rt.int_to_text", &[7]).unwrap();
        let (a, b) = (text(m), text(m));
        let (left, right) = (m.list(&[a]), m.list(&[b]));
        // `left` keeps its elements, being immortal, as `right` always does
        let list = m.call("rt.join.heap", &[left, right]).unwrap();
        assert_eq!((count(m, a), count(m, b)), (2, 2));
        let four = m.list(&[b, b, b, b]);
        let moved = m.call("rt.join.heap", &[list, four]).unwrap();
        assert_ne!(moved, list);
        assert_eq!((count(m, a), count(m, b)), (2, 6));
        assert!(!m.live.contains(&list));

        let ok = m.call("rt.list_index.heap", &[moved, 0]).unwrap();
        assert_eq!(m.load(ok + 8), a);
        assert_eq!(count(m, a), 3);
    });
}

#[test]
fn what_stdio_reads_and_writes_is_freed() {
    let source = include_str!("../../../tests/e2e/stdio_sum.lf");
    for (stdin, stdout, exit) in [("1\n2\n\n", "", 2), ("1\n2\n30", "33\n", 0), ("", "0\n", 0)] {
        let run = run_with_stdin(
            &lowered(source),
            Profile::Release,
            &[b"m"],
            1000,
            stdin.as_bytes(),
        );
        assert_eq!(run.output.0, stdout.as_bytes(), "{stdin:?}");
        assert_eq!(run.output.2, exit, "{stdin:?}");
        assert_eq!(run.live, 0, "{stdin:?}");
    }
}

#[test]
fn self_updates_reuse_the_buffer() {
    let program = run(
        "",
        "  var xs: List<Text> = []
  for i in 0 until 50000
    set xs = append(xs, \"{i}\")
  end
  for i in 0 until 50000
    set xs = put(xs, index: i, item: \"{length(xs)}\") or fail \"inside\"
  end
  let last = xs[49999] or fail \"inside\"
  log(last)
",
        "50000\n",
    );
    // A copy per update would map a block for each
    assert!(program.maps <= 8, "{} mappings", program.maps);
    assert!(program.peak < 12 * MIB, "{} bytes", program.peak);
}

#[test]
fn an_update_writes_to_a_sole_owner_and_copies_a_shared_list() {
    with_machine(|m| {
        let [a, b] = [1, 2].map(|n| m.call("rt.int_to_text", &[n]).unwrap());
        let rodata = m.list(&[a]);
        let list = m.call("rt.append.heap", &[rodata, b]).unwrap();
        assert_ne!(list, rodata);
        assert_eq!((count(m, a), count(m, b)), (2, 2));
        // 24 bytes of data in a block with room for 48
        assert_eq!(m.call("rt.append.heap", &[list, b]), Ok(list));
        assert_eq!(m.read_list(list), [a, b, b]);
        assert_eq!((count(m, a), count(m, b)), (2, 3));

        assert_eq!(m.call("rt.own.heap", &[list]), Ok(list));
        m.call("rt.inc", &[list]).unwrap();
        let copy = m.call("rt.own.heap", &[list]).unwrap();
        assert_ne!(copy, list);
        assert_eq!((count(m, list), count(m, copy)), (1, 1));
        assert_eq!((count(m, a), count(m, b)), (3, 5));

        // The references move: the new element's in, the old one's out
        assert_eq!(m.call("rt.swap", &[copy, 1, a]), Ok(b));
        assert_eq!(m.read_list(copy), [a, a, b]);
        assert_eq!(m.read_list(list), [a, b, b]);
        assert_eq!((count(m, a), count(m, b)), (3, 5));
    });
}

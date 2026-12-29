//! The differential oracle for the optimizer: every `tests/e2e/*.lf` case runs as `Debug` and
//! as `Release` LIR in the evaluator. `Debug` must match the case's expected stdout, stderr,
//! and exit code; `Release` must match `Debug` byte for byte. On linux/amd64 both native
//! images of every case and of the Euler entrypoint also run and must agree.

use std::path::{Path, PathBuf};

use crate::build::lir::{
    Abi, BinOp, Block, ChkOp, CmpOp, FnBuilder, Inst, LirFn, LirProgram, Report, ReportKind, Site,
    Term, dump, site_symbol, text_block,
};
use crate::build::lir_eval::{Machine, run_full, run_with_stdin};
use crate::build::{Profile, check, lower_with, runtime};
use crate::check::Options;

// Deep enough for `deep_recursion`'s `depth(1000)`; its `depth(100000000)` still overflows
const MAX_DEPTH: usize = 20_000;

// stdout, stderr, and exit code
type Run = (Vec<u8>, Vec<u8>, i64);

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn cases() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(root().join("tests/e2e"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "lf"))
        .collect();
    found.sort();
    assert!(!found.is_empty(), "no .lf cases under tests/e2e");
    found
}

fn expected(source: &Path) -> Run {
    let read = |ext| std::fs::read(source.with_extension(ext)).unwrap_or_default();
    let exit = String::from_utf8_lossy(&read("exit"))
        .trim()
        .parse()
        .unwrap_or(0);
    (read("stdout"), read("stderr"), exit)
}

// Each run gets its own thread: the evaluator recurses on the host stack, and the cases with
// a hundred million tail calls take seconds, so they run beside the rest
const STACK: usize = 64 << 20;

fn spawn<'scope, T: Send + 'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    f: impl FnOnce() -> T + Send + 'scope,
) -> std::thread::ScopedJoinHandle<'scope, T> {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn_scoped(scope, f)
        .unwrap()
}

// The `Debug` run of `source` in the evaluator, and the `Release` run for each ABI, which
// differ in their tail calls
fn eval(source: &Path) -> Result<(Run, [Run; 2]), String> {
    let program = check(&[source.to_path_buf()], &Options::default())
        .map_err(|err| format!("check: {err:?}"))?;
    let lower = |profile, abi| {
        lower_with(&program, profile, abi)
            .map(|lowered| (lowered, profile))
            .map_err(|err| format!("{profile:?} {abi:?} lower: {err:?}"))
    };
    let lowered = [
        lower(Profile::Debug, Abi::Stack)?,
        lower(Profile::Release, Abi::Stack)?,
        lower(Profile::Release, Abi::Register)?,
    ];
    let stdin = &std::fs::read(source.with_extension("stdin")).unwrap_or_default();
    std::thread::scope(|scope| {
        let runs = lowered.each_ref().map(|(lowered, profile)| {
            spawn(scope, move || {
                run_with_stdin(lowered, *profile, &[b"./lingua-out"], MAX_DEPTH, stdin)
            })
        });
        let [debug, stack, register] = runs.map(|run| run.join().unwrap());
        // Only a fault or an exception leaves references behind
        for release in [&stack, &register] {
            if release.output.2 == 0 && release.live > 0 {
                return Err(format!("release leaks {} blocks", release.live));
            }
        }
        Ok((debug.output, [stack.output, register.output]))
    })
}

fn show((stdout, stderr, exit): &Run) -> String {
    format!(
        "exit {exit}, stdout {:?}, stderr {:?}",
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr)
    )
}

#[test]
fn release_lir_behaves_as_debug_lir_on_every_case() {
    let cases = cases();
    let runs: Vec<Result<(Run, [Run; 2]), String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .iter()
            .map(|source| spawn(scope, move || eval(source)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let failures: Vec<String> = cases
        .iter()
        .zip(runs)
        .filter_map(|(source, runs)| {
            let name = source.file_name().unwrap().to_string_lossy().into_owned();
            let want = expected(source);
            match runs {
                Err(err) => Some(format!("{name}: {err}")),
                Ok((debug, _)) if debug != want => Some(format!(
                    "{name}: debug LIR\n    expected {}\n    got      {}",
                    show(&want),
                    show(&debug)
                )),
                Ok((debug, release)) if release.iter().any(|run| *run != debug) => Some(format!(
                    "{name}: release LIR differs from debug\n    debug    {}\n    stack    {}\n    register {}",
                    show(&debug),
                    show(&release[0]),
                    show(&release[1])
                )),
                Ok(_) => None,
            }
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn native(source: &Path, profile: Profile, dir: &Path) -> Result<Run, String> {
    let program = check(&[source.to_path_buf()], &Options::default())
        .map_err(|err| format!("check: {err:?}"))?;
    let image = crate::build::build_tir(&program, crate::build::Link::Static, profile)
        .map_err(|err| format!("{err:?}"))?;
    // One file name for both, since `process.program` prints it
    let out = dir.join(format!("{profile:?}")).join("lingua-out");
    crate::build::write_image(&out, &image).map_err(|err| err.to_string())?;
    let output = std::process::Command::new(&out)
        .current_dir(out.parent().unwrap())
        .output()
        .map_err(|err| format!("run {}: {err}", out.display()))?;
    Ok((
        output.stdout,
        output.stderr,
        output.status.code().map_or(-1, i64::from),
    ))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn release_binaries_behave_as_debug_binaries() {
    // The Euler entrypoint is too slow for the evaluator and asserts its own answers
    let mut sources = cases();
    sources.push(root().join("euler/euler.lf"));
    let failures: Vec<String> = sources
        .iter()
        .filter_map(|source| {
            let name = source.strip_prefix(root()).unwrap().display().to_string();
            let dir = root()
                .join("target/tmp/opt_parity")
                .join(name.replace('/', "_"));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let runs = native(source, Profile::Debug, &dir)
                .and_then(|debug| Ok((debug, native(source, Profile::Release, &dir)?)));
            match runs {
                Ok((debug, release)) if debug == release => None,
                Ok((debug, release)) => Some(format!(
                    "{name}: release binary differs from debug\n    debug   {}\n    release {}",
                    show(&debug),
                    show(&release)
                )),
                Err(err) => Some(format!("{name}: {err}")),
            }
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// The dump of `function` after `simplify`
fn simplified(mut function: LirFn) -> String {
    super::simplify(&mut function, &super::sroa::words(&[]));
    dump(&[function], &[])
}

#[test]
fn cfg_threads_merges_and_prunes_but_keeps_loops() {
    let block = |insts: Vec<Inst>, term| Block { insts, term };
    let mut function = LirFn {
        name: "f".to_owned(),
        params: 1,
        vregs: 1,
        blocks: vec![
            block(vec![], Term::Jump(1)),
            block(vec![], Term::Branch(0, 2, 5)),
            block(vec![], Term::Jump(3)),
            block(vec![Inst::Store(0, 0, 0)], Term::Jump(4)),
            block(vec![], Term::Jump(1)),
            // a cycle of empty blocks, then an unreachable block
            block(vec![], Term::Jump(6)),
            block(vec![], Term::Jump(5)),
            block(vec![], Term::Ret(None)),
        ],
        stack_site: None,
        heap: std::collections::BTreeMap::new(),
        param_ranges: vec![],
        lines: crate::build::lir::Lines::default(),
    };
    super::cfg::run(&mut function);
    let [entry, head, body, stuck] = function.blocks.as_slice() else {
        panic!("{}", dump(&[function], &[]));
    };
    assert_eq!(*entry, block(vec![], Term::Jump(1)));
    assert_eq!(*head, block(vec![], Term::Branch(0, 2, 3)));
    assert_eq!(*body, block(vec![Inst::Store(0, 0, 0)], Term::Jump(1)));
    assert_eq!(stuck.term, Term::Jump(3));

    // Both arms are empty, so the branch is a jump and everything is one block
    let mut b = FnBuilder::new("f", 1, None);
    b.if_(0, |_| {});
    b.ret(Some(0));
    assert_eq!(
        simplified(b.finish()),
        "fn f params=1 vregs=1\nb0:\n  ret v0\n"
    );
}

#[test]
fn an_entry_constant_serves_later_blocks_unless_reassigned() {
    let mut b = FnBuilder::new("f", 1, None);
    let one = b.konst(1);
    b.store(0, 0, one);
    let two = b.konst(2);
    let x = b.fresh();
    b.mov(x, two);
    b.if_(0, |b| {
        let one = b.konst(1);
        b.store(0, 8, one);
        b.mov(x, one);
    });
    let two = b.konst(2);
    b.store(0, 16, two);
    b.ret(Some(x));
    assert_eq!(
        simplified(b.finish()),
        "fn f params=1 vregs=4
b0:
  v1 = const 1
  store v0, 0, v1
  v2 = const 2
  v3 = const 2
  branch v0, b1, b2
b1:
  store v0, 8, v1
  v3 = const 1
  jump b2
b2:
  store v0, 16, v2
  ret v3
"
    );
}

#[test]
fn a_self_tail_call_still_enters_at_b0() {
    let mut b = FnBuilder::new("f", 1, None);
    let one = b.konst(1);
    let next = b.bin(BinOp::Sub, 0, one);
    b.mov(0, next);
    b.if_(0, |b| b.jump(0));
    b.ret(Some(0));
    assert_eq!(
        simplified(b.finish()),
        "fn f params=1 vregs=3
b0:
  v1 = const 1
  v2 = sub v0, v1
  v0 = move v2
  branch v2, b0, b1
b1:
  ret v0
"
    );
}

#[test]
fn a_copy_of_a_reassigned_register_stays_in_its_block() {
    // old = x; x = x + y; use(old), and in the next block old again
    let mut b = FnBuilder::new("f", 2, None);
    let old = b.fresh();
    b.mov(old, 0);
    b.store(1, 0, old);
    b.bin_into(0, BinOp::Add, 0, 1);
    b.store(1, 8, old);
    b.if_(0, |b| b.store(1, 16, old));
    b.ret(Some(old));
    assert_eq!(
        simplified(b.finish()),
        "fn f params=2 vregs=3
b0:
  v2 = move v0
  store v1, 0, v0
  v0 = add v0, v1
  store v1, 8, v2
  branch v0, b1, b2
b1:
  store v1, 16, v2
  jump b2
b2:
  ret v2
"
    );
}

#[test]
fn identities_drop_the_arithmetic_and_the_check() {
    let cases = [
        (ChkOp::Add, 0, true, "ret v0"),
        (ChkOp::Add, 0, false, "ret v0"),
        (ChkOp::Sub, 0, true, "ret v0"),
        (ChkOp::Mul, 1, true, "ret v0"),
        (ChkOp::Mul, 1, false, "ret v0"),
        (ChkOp::Div, 1, true, "ret v0"),
        (ChkOp::Mul, 0, true, "v1 = const 0\n  ret v1"),
        (ChkOp::Mul, 0, false, "v1 = const 0\n  ret v1"),
        // 0 - x may overflow and 1 / x may divide by zero
        (
            ChkOp::Sub,
            0,
            false,
            "v1 = const 0\n  v2 = sub.chk v1, v0 @site.7\n  ret v2",
        ),
        (
            ChkOp::Div,
            1,
            false,
            "v1 = const 1\n  v2 = div.chk v1, v0 @site.7\n  ret v2",
        ),
        (ChkOp::Div, 0, true, "raise site.7"),
        (ChkOp::Rem, 0, true, "raise site.7"),
    ];
    for (op, n, on_right, want) in cases {
        let mut b = FnBuilder::new("f", 1, None);
        let k = b.konst(n);
        let v = if on_right {
            b.chk(op, 0, k, 7)
        } else {
            b.chk(op, k, 0, 7)
        };
        b.ret(Some(v));
        let got = simplified(b.finish());
        assert!(
            got.ends_with(&format!("b0:\n  {want}\n")),
            "{op:?} {n}: {got}"
        );
    }
}

// Every op on constants, boundary values included, against the evaluator
#[allow(clippy::too_many_lines)]
#[test]
fn folding_agrees_with_the_evaluator() {
    let values = [i64::MIN, i64::MIN + 1, -64, -1, 0, 1, 2, 63, 64, i64::MAX];
    let mut functions = Vec::new();
    let mut add = |build: &dyn Fn(&mut FnBuilder) -> u32| {
        let mut b = FnBuilder::new("rt.entry", 0, None);
        let v = build(&mut b);
        // Print the whole word, so every bit counts
        let text = b.call("rt.int_to_text", &[v]);
        b.call_void("rt.log", &[text]);
        let zero = b.konst(0);
        b.call_void("rt.sys_exit", &[zero]);
        b.ret(None);
        functions.push(b.finish());
    };
    for x in values {
        add(&|b| {
            let a = b.konst(x);
            b.neg(a, 0)
        });
        for y in values {
            for op in [ChkOp::Add, ChkOp::Sub, ChkOp::Mul, ChkOp::Div, ChkOp::Rem] {
                add(&|b| {
                    let (x, y) = (b.konst(x), b.konst(y));
                    b.chk(op, x, y, 0)
                });
            }
            for op in [
                CmpOp::Eq,
                CmpOp::Ne,
                CmpOp::Lt,
                CmpOp::Le,
                CmpOp::Gt,
                CmpOp::Ge,
                CmpOp::ULt,
            ] {
                add(&|b| {
                    let (x, y) = (b.konst(x), b.konst(y));
                    b.cmp(op, x, y)
                });
            }
            for op in [
                BinOp::Add,
                BinOp::Sub,
                BinOp::Mul,
                BinOp::And,
                BinOp::Or,
                BinOp::Shl,
                BinOp::Shr,
                BinOp::UDiv,
                BinOp::URem,
                BinOp::SDiv,
                BinOp::SRem,
                BinOp::SMulH,
                BinOp::Sar,
            ] {
                let divides = matches!(op, BinOp::UDiv | BinOp::URem | BinOp::SDiv | BinOp::SRem);
                let signed = matches!(op, BinOp::SDiv | BinOp::SRem);
                if !(divides && y == 0 || signed && (x, y) == (i64::MIN, -1)) {
                    add(&|b| {
                        let (x, y) = (b.konst(x), b.konst(y));
                        b.bin(op, x, y)
                    });
                }
            }
        }
    }
    for entry in functions {
        let reports = ["first\n", "second\n"];
        let mut program = LirProgram {
            functions: vec![],
            entry,
            host: None,
            rodata: (0..)
                .zip(reports)
                .map(|(index, text)| text_block(&site_symbol(0, index), text))
                .collect(),
            sites: vec![Site {
                at: String::new(),
                reports: reports
                    .map(|text| Report {
                        kind: ReportKind::Internal,
                        text: text.to_owned(),
                    })
                    .into(),
                operands: vec![],
            }],
            shapes: vec![],
        };
        let before = dump(std::slice::from_ref(&program.entry), &[]);
        let want = run_full(&program, Profile::Debug, &[], 10).output;
        super::optimize(&mut program);
        let got = run_full(&program, Profile::Release, &[], 10).output;
        assert_eq!(got, want, "{before}");
        assert!(
            !program
                .entry
                .blocks
                .iter()
                .flat_map(|b| &b.insts)
                .any(|inst| matches!(
                    inst,
                    Inst::Chk(..) | Inst::Neg(..) | Inst::Bin(..) | Inst::Cmp(..)
                )),
            "not folded: {before}"
        );
    }
}

#[test]
fn dce_keeps_checks_and_drops_a_counter_that_only_feeds_itself() {
    let mut b = FnBuilder::new("f", 2, None);
    let zero = b.konst(0);
    let i = b.fresh();
    b.mov(i, zero);
    b.while_(
        |b| b.load(0, 0),
        |b| {
            b.add_imm(i, 1);
            b.chk(ChkOp::Add, 0, 1, 3);
            b.neg(1, 4);
            b.call("g", &[1]);
        },
    );
    b.ret(None);
    assert_eq!(
        simplified(b.finish()),
        "fn f params=2 vregs=5
b0:
  jump b1
b1:
  v2 = load v0, 0
  branch v2, b2, b3
b2:
  v3 = add.chk v0, v1 @site.3
  v4 = neg.chk v1 @site.4
  call g(v1)
  jump b1
b3:
  ret
"
    );
}

#[test]
fn a_result_only_moved_on_is_defined_where_it_goes() {
    let mut b = FnBuilder::new("f", 1, None);
    let total = b.fresh();
    b.mov(total, 0);
    b.while_(
        |b| b.load(0, 0),
        |b| {
            let sum = b.chk(ChkOp::Add, total, 0, 1);
            b.mov(total, sum);
        },
    );
    b.ret(Some(total));
    assert_eq!(
        simplified(b.finish()),
        "fn f params=1 vregs=3
b0:
  v1 = move v0
  jump b1
b1:
  v2 = load v0, 0
  branch v2, b2, b3
b2:
  v1 = add.chk v1, v0 @site.1
  jump b1
b3:
  ret v1
"
    );
}

#[test]
fn a_tail_call_reads_its_parameters() {
    let mut b = FnBuilder::new("f", 1, None);
    let one = b.konst(1);
    b.mov(0, one);
    b.tail_call("g", 1);
    assert_eq!(
        simplified(b.finish()),
        "fn f params=1 vregs=1\nb0:\n  v0 = const 1\n  tailcall g\n"
    );
}

#[test]
fn the_arguments_of_a_wider_tail_call_keep_their_registers() {
    let mut b = FnBuilder::new("f", 1, None);
    b.reserve(6);
    let one = b.konst(1);
    let sum = b.bin(BinOp::Add, 0, one);
    b.mov(1, sum);
    b.mov(2, one);
    b.tail_call("g", 3);
    let text = simplified(b.finish());
    assert!(text.starts_with("fn f params=1 vregs=4\n"), "{text}");
    assert!(text.contains("  v1 = add v0, v"), "{text}");
    assert!(text.contains("  v2 = const 1\n"), "{text}");
    assert!(text.ends_with("  tailcall g args=3\n"), "{text}");
}

#[test]
fn inlining_keeps_sites_and_skips_recursion_and_tail_calls() {
    // half(x): 0 when x == 0, else x / x @site.5
    let mut half = FnBuilder::new("m.half", 1, Some(0));
    let is_zero = half.cmp_imm(CmpOp::Eq, 0, 0);
    half.if_(is_zero, |b| {
        let zero = b.konst(0);
        b.ret(Some(zero));
    });
    let q = half.chk(ChkOp::Div, 0, 0, 5);
    half.ret(Some(q));

    let calls = |name: &str, callee: &str| {
        let mut b = FnBuilder::new(name, 1, Some(0));
        let v = b.call(callee, &[0]);
        let w = b.chk(ChkOp::Add, v, 0, 6);
        b.ret(Some(w));
        b.finish()
    };
    let mut tail = FnBuilder::new("m.tail", 1, Some(0));
    tail.tail_call("m.half", 1);
    let mut functions = vec![
        half.finish(),
        calls("m.user", "m.half"),
        calls("m.even", "m.odd"),
        calls("m.odd", "m.even"),
        tail.finish(),
        calls("m.tailer", "m.tail"),
    ];
    assert!(super::inline::run(&mut functions));
    let words = super::sroa::words(&[]);
    for function in &mut functions {
        super::simplify(function, &words);
    }
    let user = dump(&functions[1..2], &[]);
    assert!(!user.contains("call"), "{user}");
    assert!(user.contains("div.chk v0, v0 @site.5"), "{user}");
    assert!(user.contains("@site.6"), "{user}");
    assert!(dump(&functions[2..3], &[]).contains("call m.odd"));
    assert!(dump(&functions[3..4], &[]).contains("call m.even"));
    assert!(dump(&functions[5..], &[]).contains("call m.tail"));
    assert!(!super::inline::run(&mut functions));
}

// Instructions, blocks, and registers of the user functions, without reference counting: that
// adds instructions to save memory, and here only the cleanup passes are measured
fn counts(source: &str, profile: Profile) -> [usize; 3] {
    let program = check(
        &[root().join("tests/e2e").join(source)],
        &Options::default(),
    )
    .unwrap();
    let mut lowered = lower_with(&program, Profile::Debug, Abi::Stack).unwrap();
    if profile == Profile::Release {
        super::optimize(&mut lowered);
    }
    let functions = lowered.functions;
    let sum = |f: fn(&LirFn) -> usize| functions.iter().map(f).sum();
    [
        sum(|f| f.blocks.iter().map(|b| b.insts.len()).sum()),
        sum(|f| f.blocks.len()),
        sum(|f| f.vregs as usize),
    ]
}

// Net of the longer code that replaces a constant division
#[test]
fn cleanup_shrinks_instructions_blocks_and_registers() {
    for source in ["factorial.lf", "while_collatz.lf", "order_total.lf"] {
        let debug = counts(source, Profile::Debug);
        let release = counts(source, Profile::Release);
        for (debug, release) in debug.into_iter().zip(release) {
            assert!(
                release * 100 <= debug * 95,
                "{source}: {debug} -> {release}"
            );
        }
    }
}

// What `name` returns for the arguments `setup` places, and how often it calls `rt.alloc`
fn allocs(
    source: &str,
    profile: Profile,
    name: &str,
    setup: impl FnOnce(&mut Machine) -> Vec<u64>,
) -> (u64, usize) {
    let program = check(&[root().join(source)], &Options::default()).unwrap();
    let lowered = lower_with(&program, profile, Abi::Stack).unwrap();
    let functions: Vec<LirFn> = lowered
        .functions
        .iter()
        .cloned()
        .chain(runtime::functions(profile))
        .collect();
    let mut machine = Machine::new(&functions, &lowered.rodata, profile);
    let args = setup(&mut machine);
    let before = machine.allocs;
    let result = machine.call(name, &args).unwrap();
    (result, machine.allocs - before)
}

#[test]
fn the_collatz_loop_does_not_allocate() {
    let run = |profile| {
        let source = "tests/e2e/while_collatz.lf";
        allocs(source, profile, "while_collatz.main", |_| Vec::new()).1
    };
    assert!(run(Profile::Debug) > 100);
    // The two logs after the loop each make one `int_to_text` and one `text_concat2`
    assert_eq!(run(Profile::Release), 4);
}

#[test]
fn problem008_does_not_allocate() {
    let source = std::fs::read_to_string(root().join("euler/problem008.lf")).unwrap();
    let digits: Vec<u64> = source
        .split_once("= [")
        .and_then(|(_, rest)| rest.split_once(']'))
        .unwrap()
        .0
        .split(',')
        .filter_map(|digit| digit.trim().parse().ok())
        .collect();
    assert_eq!(digits.len(), 1000);
    let run = |profile| {
        allocs("euler/euler.lf", profile, "problem008.problem008", |m| {
            vec![m.list(&digits), 13]
        })
    };
    assert_eq!(run(Profile::Debug), (23_514_624_000, 988 * 13));
    assert_eq!(run(Profile::Release), (23_514_624_000, 0));
}

// `tests/e2e/<source>` as release LIR
fn release(source: &str) -> LirProgram {
    let program = check(
        &[root().join("tests/e2e").join(source)],
        &Options::default(),
    )
    .unwrap();
    lower_with(&program, Profile::Release, Abi::Stack).unwrap()
}

#[test]
fn collatz_divides_by_two_without_a_check_or_a_division() {
    let lowered = release("while_collatz.lf");
    let text = dump(&lowered.functions, &[]);
    assert!(!text.contains("div") && !text.contains("rem"), "{text}");
    for function in &lowered.functions {
        let asm = crate::build::arch::amd64::dump(&crate::build::arch::amd64::select(function));
        assert!(!asm.contains("IDIVQ"), "{asm}");
    }
}

#[test]
fn order_total_subtracts_cents_without_a_check() {
    // `sum - off`, both `Cents`; the sum itself may overflow
    let code = dump(&release("order_total.lf").functions, &[]);
    assert!(!code.contains("sub.chk"), "{code}");
    assert!(code.contains("add.chk"), "{code}");
}

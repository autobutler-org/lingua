//! Each `rt.*` routine run through the LIR evaluator.

use super::*;
use crate::build::lir_eval::{Machine, Stop};

fn with_machine<T>(test: impl FnOnce(&mut Machine) -> T) -> T {
    let functions = functions(Profile::Debug);
    let mut machine = Machine::new(&functions, &[], Profile::Debug);
    test(&mut machine)
}

fn call(m: &mut Machine, name: &str, args: &[u64]) -> u64 {
    m.call(name, args).unwrap()
}

// Ok(v) as Ok(v), Err(variant singleton) as Err(name)
fn result(m: &Machine, value: u64) -> Result<u64, &'static str> {
    let payload = m.load(value + 8);
    match m.load(value) {
        0 => Ok(payload),
        1 if payload == m.symbol(OUT_OF_RANGE) => Err("OutOfRange"),
        1 if payload == m.symbol(NOT_AN_INTEGER) => Err("NotAnInteger"),
        other => panic!("not a Result tag: {other}"),
    }
}

#[test]
fn alloc_rounds_to_eight_and_grows_by_chunks() {
    with_machine(|m| {
        let a = call(m, "rt.alloc", &[1]);
        let b = call(m, "rt.alloc", &[8]);
        assert_eq!(a % 8, 0);
        assert_eq!(b - a, 8);
        // larger than a chunk: a new mapping rounded to 64 KiB
        let big = call(m, "rt.alloc", &[(5 << 20) + 1]);
        assert_eq!(
            m.load(m.symbol("rt.heap_end")) - big,
            (5 << 20) + (64 << 10)
        );
        let c = call(m, "rt.alloc", &[16]);
        assert_eq!(c, big + (5 << 20) + 8);
    });
}

#[test]
fn alloc_failure_is_l047_out_of_memory() {
    with_machine(|m| {
        m.mmap_fails = true;
        assert_eq!(m.call("rt.alloc", &[8]), Err(Stop::Exit(1)));
        assert_eq!(m.stderr, b"fault L047: out of memory\n");
    });
}

#[test]
fn log_writes_all_bytes_through_short_writes_and_eintr() {
    with_machine(|m| {
        m.short_writes = Some(3);
        let text = m.text("hello, world".as_bytes());
        assert_eq!(call(m, "rt.log", &[text]), 0);
        assert_eq!(m.stderr, b"hello, world\n");
    });
}

#[test]
fn clock_now_is_the_seconds_field() {
    with_machine(|m| assert_eq!(call(m, "rt.clock_now", &[]), 1_700_000_000));
}

#[test]
fn text_eq_compares_length_then_bytes() {
    with_machine(|m| {
        for (a, b, equal) in [
            ("", "", 1),
            ("abc", "abc", 1),
            ("abc", "abd", 0),
            ("abc", "ab", 0),
            ("héllo", "héllo", 1),
        ] {
            let (x, y) = (m.text(a.as_bytes()), m.text(b.as_bytes()));
            assert_eq!(call(m, "rt.text_eq", &[x, y]), equal, "{a:?} {b:?}");
        }
    });
}

#[test]
fn text_concat_joins_parts() {
    with_machine(|m| {
        let parts: Vec<u64> = ["a", "", "bc", "日本"]
            .iter()
            .map(|s| m.text(s.as_bytes()))
            .collect();
        let list = m.list(&parts);
        let out = call(m, "rt.text_concat", &[list]);
        assert_eq!(m.read_text(out), "abc日本".as_bytes());
        let empty = m.list(&[]);
        let out = call(m, "rt.text_concat", &[empty]);
        assert_eq!(m.read_text(out), b"");
    });
}

#[test]
fn text_concat2_and_3_join_their_arguments_in_one_allocation() {
    with_machine(|m| {
        for parts in [
            &["a", "bc"][..],
            &["", ""],
            &["", "日本"],
            &["a", "", "bc"],
            &["日", "本", ""],
            &["12345678", "9", "0"],
        ] {
            let args: Vec<u64> = parts.iter().map(|s| m.text(s.as_bytes())).collect();
            let before = m.allocs;
            let out = call(m, &format!("rt.text_concat{}", parts.len()), &args);
            assert_eq!(m.read_text(out), parts.concat().as_bytes());
            assert_eq!(m.allocs, before + 1, "{parts:?}");
        }
    });
}

#[test]
fn int_to_text_is_decimal_with_a_minus_only_when_negative() {
    with_machine(|m| {
        for n in [
            0,
            7,
            -7,
            10,
            99,
            -100,
            1_234_567_890,
            i64::MAX,
            i64::MIN,
            i64::MIN + 1,
        ] {
            let out = call(m, "rt.int_to_text", &[n.cast_unsigned()]);
            assert_eq!(m.read_text(out), n.to_string().as_bytes(), "{n}");
        }
    });
}

#[test]
fn trim_strips_only_the_four_spaces() {
    with_machine(|m| {
        for (input, want) in [
            ("  a b \t\n\r", "a b"),
            ("", ""),
            (" \t ", ""),
            ("x", "x"),
            ("\u{a0}x\u{a0}", "\u{a0}x\u{a0}"),
            ("\x0bx", "\x0bx"),
        ] {
            let text = m.text(input.as_bytes());
            let out = call(m, "rt.trim", &[text]);
            assert_eq!(m.read_text(out), want.as_bytes(), "{input:?}");
        }
    });
}

#[test]
fn lower_maps_only_ascii_capitals() {
    with_machine(|m| {
        let text = m.text("AZaz@[ ÀÉ Hello".as_bytes());
        let out = call(m, "rt.lower", &[text]);
        assert_eq!(m.read_text(out), "azaz@[ ÀÉ hello".as_bytes());
    });
}

#[test]
fn split_matches_the_prelude_table() {
    with_machine(|m| {
        for (text, sep, want) in [
            ("percent:10", ":", &["percent", "10"][..]),
            ("bogof", ":", &["bogof"]),
            ("a::b", ":", &["a", "", "b"]),
            (":a:", ":", &["", "a", ""]),
            ("", ":", &[""]),
            ("a--b---c", "--", &["a", "b", "-c"]),
            ("ab", "abc", &["ab"]),
        ] {
            let (t, s) = (m.text(text.as_bytes()), m.text(sep.as_bytes()));
            let report = m.text(b"unused");
            let out = call(m, "rt.split", &[t, s, report]);
            let pieces: Vec<Vec<u8>> = m
                .read_list(out)
                .into_iter()
                .map(|p| m.read_text(p))
                .collect();
            let want: Vec<Vec<u8>> = want.iter().map(|s| s.as_bytes().to_vec()).collect();
            assert_eq!(pieces, want, "{text:?} {sep:?}");
        }
    });
}

#[test]
fn split_on_an_empty_separator_dies_with_the_given_report() {
    with_machine(|m| {
        let (t, s) = (m.text(b"abc"), m.text(b""));
        let report = m.text(b"fault L046: split on an empty separator\n");
        assert_eq!(m.call("rt.split", &[t, s, report]), Err(Stop::Exit(1)));
        assert_eq!(m.stderr, b"fault L046: split on an empty separator\n");
    });
}

#[test]
fn contains_starts_with_and_ends_with_match_whole_bytes() {
    with_machine(|m| {
        let texts = [
            "", "a", "ab", "aab", "abab", "é", "è", "aé日", "日本", "本", "🎉z",
        ];
        for text in texts {
            for part in texts {
                // Each in turn ends at the end of memory, so a read past it is a bad access
                for text_last in [false, true] {
                    let (t, p) = if text_last {
                        let p = m.text(part.as_bytes());
                        (m.text(text.as_bytes()), p)
                    } else {
                        (m.text(text.as_bytes()), m.text(part.as_bytes()))
                    };
                    for (name, want) in [
                        ("rt.contains", text.contains(part)),
                        ("rt.starts_with", text.starts_with(part)),
                        ("rt.ends_with", text.ends_with(part)),
                    ] {
                        let got = call(m, name, &[t, p]);
                        assert_eq!(got, u64::from(want), "{name} {text:?} {part:?}");
                    }
                }
            }
        }
    });
}

#[test]
fn replace_rewrites_every_match_in_one_allocation() {
    with_machine(|m| {
        let report = m.text(b"unused");
        for text in ["", "a", "aaa", "a-b--c", "日本日", "xéx"] {
            for old in ["a", "aa", "-", "日", "é", "a-b--c-"] {
                for new in ["", "a", "日本語", "--"] {
                    let args = [text, old, new].map(|s| m.text(s.as_bytes()));
                    let before = m.allocs;
                    let out = call(m, "rt.replace", &[args[0], args[1], args[2], report]);
                    assert_eq!(m.allocs, before + 1);
                    let want = text.replace(old, new);
                    assert_eq!(
                        m.read_text(out),
                        want.as_bytes(),
                        "{text:?} {old:?} {new:?}"
                    );
                }
            }
        }
        let (text, empty) = (m.text(b"abc"), m.text(b""));
        let report = m.text(b"the report\n");
        assert_eq!(
            m.call("rt.replace", &[text, empty, text, report]),
            Err(Stop::Exit(1))
        );
        assert_eq!(m.stderr, b"the report\n");
    });
}

#[test]
fn chars_and_bytes_take_a_text_apart() {
    with_machine(|m| {
        for text in [
            "",
            "abc",
            "\u{7f}\u{80}\u{7ff}\u{800}\u{ffff}\u{10000}\u{10ffff}",
            "e\u{301}",
        ] {
            let t = m.text(text.as_bytes());
            let list = call(m, "rt.chars", &[t]);
            let got: Vec<Vec<u8>> = m
                .read_list(list)
                .into_iter()
                .map(|c| m.read_text(c))
                .collect();
            let want: Vec<Vec<u8>> = text.chars().map(|c| c.to_string().into_bytes()).collect();
            assert_eq!(got, want, "{text:?}");
            let list = call(m, "rt.bytes", &[t]);
            let want: Vec<u64> = text.bytes().map(u64::from).collect();
            assert_eq!(m.read_list(list), want, "{text:?}");
        }
    });
}

#[test]
fn join_copies_both_runs() {
    with_machine(|m| {
        let (a, b, e) = (m.list(&[1, 2]), m.list(&[3]), m.list(&[]));
        let out = call(m, "rt.join", &[a, b]);
        assert_eq!(m.read_list(out), [1, 2, 3]);
        let out = call(m, "rt.join", &[e, e]);
        assert_eq!(m.read_list(out), [0u64; 0]);
    });
}

// Ok(list) as its elements
fn list_result(m: &Machine, value: u64) -> Result<Vec<u64>, &'static str> {
    result(m, value).map(|list| m.read_list(list))
}

#[test]
fn slice_is_ok_only_inside_the_list() {
    with_machine(|m| {
        for elems in [&[][..], &[7], &[1, 2, 3]] {
            let list = m.list(elems);
            let bounds = [-1, 0, 1, 2, 3, 4, i64::MIN, i64::MAX];
            for low in bounds {
                for high in bounds {
                    let args = [list, low.cast_unsigned(), high.cast_unsigned()];
                    let got = call(m, "rt.slice", &args);
                    let want = usize::try_from(low)
                        .ok()
                        .zip(usize::try_from(high).ok())
                        .and_then(|(low, high)| elems.get(low..high))
                        .map(<[u64]>::to_vec)
                        .ok_or("OutOfRange");
                    assert_eq!(list_result(m, got), want, "{elems:?} {low} {high}");
                }
            }
        }
    });
}

#[test]
fn reverse_append_and_put_copy_the_list() {
    with_machine(|m| {
        for elems in [&[][..], &[7], &[1, 2], &[1, 2, 3]] {
            let list = m.list(elems);
            let out = call(m, "rt.reverse", &[list]);
            let want: Vec<u64> = elems.iter().rev().copied().collect();
            assert_eq!(m.read_list(out), want);
            let out = call(m, "rt.append", &[list, 9]);
            assert_eq!(m.read_list(out), [elems, &[9]].concat());
            for i in [-1, 0, 1, 2, 3, i64::MIN, i64::MAX] {
                let out = call(m, "rt.put", &[list, i.cast_unsigned(), 9]);
                let mut want = elems.to_vec();
                let want = match usize::try_from(i).ok().and_then(|i| want.get_mut(i)) {
                    Some(elem) => {
                        *elem = 9;
                        Ok(want)
                    }
                    None => Err("OutOfRange"),
                };
                assert_eq!(list_result(m, out), want, "{elems:?} {i}");
            }
            assert_eq!(m.read_list(list), elems, "the argument does not change");
        }
    });
}

#[test]
fn repeat_fills_a_list_or_runs_out_of_memory() {
    with_machine(|m| {
        for count in [0, 1, 5] {
            let out = call(m, "rt.repeat", &[7, count]);
            assert_eq!(m.read_list(out), vec![7; usize::try_from(count).unwrap()]);
        }
    });
    // The size in bytes would wrap
    for profile in [Profile::Debug, Profile::Release] {
        for count in [1 << 60, (1 << 61) + 1, i64::MAX.cast_unsigned()] {
            let functions = functions(profile);
            let mut m = Machine::new(&functions, &[], profile);
            assert_eq!(m.call("rt.repeat", &[7, count]), Err(Stop::Exit(1)));
        }
    }
}

#[test]
fn list_index_is_ok_or_out_of_range() {
    with_machine(|m| {
        let list = m.list(&[10, 20]);
        for (i, want) in [
            (0, Ok(10)),
            (1, Ok(20)),
            (2, Err("OutOfRange")),
            (-1, Err("OutOfRange")),
        ] {
            let r = call(m, "rt.list_index", &[list, i64::cast_unsigned(i)]);
            assert_eq!(result(m, r), want, "{i}");
        }
    });
}

#[test]
fn int_in_matches_the_lingua1_table() {
    with_machine(|m| {
        let (lo, hi) = (1i64.cast_unsigned(), 100i64.cast_unsigned());
        for (input, want) in [
            ("10", Ok(10)),
            ("100", Ok(100)),
            ("0100", Ok(100)),
            ("0", Err("OutOfRange")),
            ("101", Err("OutOfRange")),
            ("-5", Err("OutOfRange")),
            ("", Err("NotAnInteger")),
            ("-", Err("NotAnInteger")),
            (" 5", Err("NotAnInteger")),
            ("5 ", Err("NotAnInteger")),
            ("+5", Err("NotAnInteger")),
            ("1x", Err("NotAnInteger")),
            ("99999999999999999999", Err("OutOfRange")),
            ("99999999999999999999x", Err("NotAnInteger")),
        ] {
            let text = m.text(input.as_bytes());
            let r = call(m, "rt.int_in_text", &[text, lo, hi]);
            assert_eq!(result(m, r), want.map(i64::cast_unsigned), "{input:?}");
        }
        let (min, max) = (i64::MIN.cast_unsigned(), i64::MAX.cast_unsigned());
        for (input, want) in [
            ("9223372036854775807", Ok(i64::MAX)),
            ("-9223372036854775808", Ok(i64::MIN)),
            ("9223372036854775808", Err("OutOfRange")),
            ("-9223372036854775809", Err("OutOfRange")),
            ("-0", Ok(0)),
        ] {
            let text = m.text(input.as_bytes());
            let r = call(m, "rt.int_in_text", &[text, min, max]);
            assert_eq!(result(m, r), want.map(i64::cast_unsigned), "{input:?}");
        }
        for (n, want) in [
            (0, Ok(0)),
            (-1, Err("OutOfRange")),
            (i64::MAX, Ok(i64::MAX)),
        ] {
            let r = call(m, "rt.int_in_int", &[n.cast_unsigned(), 0, max]);
            assert_eq!(result(m, r), want.map(i64::cast_unsigned), "{n}");
        }
    });
}

fn percent_reference(part: i64, of: i64) -> i64 {
    let product = i128::from(part) * i128::from(of);
    i64::try_from((product + 50) / 100).unwrap()
}

#[test]
fn percent_matches_a_wide_reference() {
    with_machine(|m| {
        let check = |m: &mut Machine, part: i64, of: i64| {
            let got = call(
                m,
                "rt.percent",
                &[part.cast_unsigned(), of.cast_unsigned(), 0],
            );
            assert_eq!(
                got.cast_signed(),
                percent_reference(part, of),
                "{part} {of}"
            );
        };
        assert_eq!(call(m, "rt.percent", &[10, 1200, 0]), 120);
        assert_eq!(call(m, "rt.percent", &[1, 150, 0]), 2);
        for part in 1..=100 {
            for of in [0, 1, 49, 50, 99, 100, 12345, i64::MAX - 1, i64::MAX] {
                check(m, part, of);
            }
        }
        // a deterministic sample (xorshift)
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..2000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let part = i64::try_from(x % 100).unwrap() + 1;
            let of = (x >> 1).cast_signed();
            check(m, part, of);
        }
    });
}

#[test]
fn cstr_to_text_replaces_invalid_utf8_like_from_utf8_lossy() {
    let cases: [&[u8]; 12] = [
        b"plain",
        "héllo 世界 🎉".as_bytes(),
        b"\xff",
        b"a\x80b",
        b"\xc0\xaf",
        b"\xe0\x80\xaf",
        b"\xed\xa0\x80",
        b"\xf0\x9f\x8e",
        b"\xf4\x90\x80\x80",
        b"\xe2\x82",
        b"\xf5\x80",
        b"\xc3",
    ];
    with_machine(|m| {
        for case in cases {
            let at = m.text(&[case, &[0]].concat()) + 8;
            let out = call(m, "rt.cstr_to_text", &[at]);
            assert_eq!(
                m.read_text(out),
                String::from_utf8_lossy(case).as_bytes(),
                "{case:?}"
            );
        }
    });
}

#[test]
fn process_fills_every_field_from_argv() {
    with_machine(|m| {
        m.set_argv(&[b"./lingua-out", b"one", b"t\xffo"]);
        let p = call(m, "rt.process", &[]);
        let field = |i: u64| m.load(p + 8 * i);
        assert_eq!(m.read_text(field(0)), b"./lingua-out");
        let args: Vec<Vec<u8>> = m
            .read_list(field(1))
            .into_iter()
            .map(|a| m.read_text(a))
            .collect();
        assert_eq!(args, [b"one".to_vec(), "t\u{fffd}o".as_bytes().to_vec()]);
        assert_eq!(m.read_text(field(2)), b"linux");
        assert_eq!(m.read_text(field(3)), b"x86_64");
        assert_eq!(field(4), 42);
        assert_eq!(m.load(field(5)), 43);
        assert_eq!(m.read_text(m.load(field(5) + 8)), b"main");
        assert_eq!(field(6), 4, "popcount of the affinity mask");
    });
}

#[test]
fn process_with_no_argv_has_an_empty_program_and_no_args() {
    with_machine(|m| {
        m.set_argv(&[]);
        let p = call(m, "rt.process", &[]);
        assert_eq!(m.read_text(m.load(p)), b"");
        assert_eq!(m.read_list(m.load(p + 8)), [0u64; 0]);
    });
}

#[test]
fn every_runtime_function_is_nosplit() {
    assert!(
        functions(Profile::Release)
            .iter()
            .all(|f| f.stack_site.is_none())
    );
}

// `n` distinct nonzero bytes at `offset` past an 8-byte boundary, ending exactly at the end of
// memory, so a read past them is a bad access. Returns their address.
fn at_the_end(m: &mut Machine, offset: usize, bytes: &[u8]) -> u64 {
    m.text(&[vec![0xee; offset], bytes.to_vec()].concat()) + 8 + offset as u64
}

fn pattern(n: usize) -> Vec<u8> {
    (1..=u8::try_from(n).unwrap()).collect()
}

#[test]
fn copy_writes_exactly_n_bytes_at_every_length_and_offset() {
    for n in 0..=33usize {
        for (to, from) in (0..8).flat_map(|to| (0..8).map(move |from| (to, from))) {
            with_machine(|m| {
                let guarded = m.text(&vec![0xaa; to + n + 16]);
                let src = at_the_end(m, from, &pattern(n));
                let dst = guarded + 8 + to as u64;
                assert_eq!(call(m, "rt.copy", &[dst, src, n as u64]), 0);
                let want = [vec![0xaa; to], pattern(n), vec![0xaa; 16]].concat();
                assert_eq!(m.read_text(guarded), want, "n {n}, dst +{to}, src +{from}");
            });
        }
    }
}

#[test]
fn copy_reaches_the_end_of_memory_and_no_further() {
    for n in 0..=33usize {
        with_machine(|m| {
            let src = at_the_end(m, 0, &pattern(n));
            let dst = at_the_end(m, 0, &vec![0; n]);
            call(m, "rt.copy", &[dst, src, n as u64]);
            assert_eq!(m.read_text(dst - 8), pattern(n), "n {n}");
        });
    }
}

#[test]
fn bytes_eq_sees_every_mismatch_and_nothing_outside_n() {
    for n in 0..=33usize {
        for (p, q) in (0..8).flat_map(|p| (0..8).map(move |q| (p, q))) {
            with_machine(|m| {
                let len = n as u64;
                // The bytes around the two runs differ
                let around = |offset: usize, fill: u8, bytes: Vec<u8>| {
                    [vec![fill; offset], bytes, vec![fill; 9]].concat()
                };
                let left = m.text(&around(p, 0x55, pattern(n))) + 8 + p as u64;
                let same = m.text(&around(q, 0xaa, pattern(n))) + 8 + q as u64;
                assert_eq!(call(m, "rt.bytes_eq", &[left, same, len]), 1);
                for wrong in 0..n {
                    let mut bytes = pattern(n);
                    bytes[wrong] ^= 0x80;
                    let other = m.text(&around(q, 0xaa, bytes)) + 8 + q as u64;
                    assert_eq!(
                        call(m, "rt.bytes_eq", &[left, other, len]),
                        0,
                        "n {n}, +{p}, +{q}, byte {wrong}"
                    );
                }
                // Each side in turn ends at the end of memory
                let last = at_the_end(m, q, &pattern(n));
                assert_eq!(call(m, "rt.bytes_eq", &[left, last, len]), 1);
                assert_eq!(call(m, "rt.bytes_eq", &[last, left, len]), 1);
            });
        }
    }
}

#[test]
fn copy_and_bytes_eq_work_in_words() {
    use crate::build::lir::Inst;
    let has = |function: &LirFn, wanted: fn(&Inst) -> bool| {
        function
            .blocks
            .iter()
            .any(|block| block.insts.iter().any(wanted))
    };
    assert!(has(&copy(), |i| matches!(i, Inst::Load(..))));
    assert!(has(&copy(), |i| matches!(i, Inst::Store(..))));
    assert!(has(&bytes_eq(), |i| matches!(i, Inst::Load(..))));
}

#[test]
fn compact_reports_print_what_was_rendered_and_share_their_source_line() {
    use crate::ast::Span;
    use crate::lex::Location;
    use crate::report::{exception, fault};

    // Carets, gutters, colons, and a tail that looks like carets, in the source itself
    let line = "    return a::b | c * \u{e9} ^^ | ^^";
    let source = format!("fail \"x\"\n\n{}{line}\n", "\n".repeat(1200));
    let span = |line, column, end| Span {
        start: Location { line, column },
        end: Location { line, column: end },
    };
    let wide = format!("{}x", " ".repeat(70_000));
    let texts = [
        fault("L040", "a:b.lf", &source, Some(span(1203, 12, 20))),
        fault("L076", "a:b.lf", &source, Some(span(1203, 12, 20))),
        fault("L040", "a:b.lf", &source, Some(span(1203, 1, 35))),
        exception("two\nlines | ^^", "m.lf", &source, span(1, 1, 5)),
        exception("", "m.lf", &source, span(1, 6, 6)),
        // Past the end of the source, and a column too wide for 16 bits
        fault("L077", "m.lf", "", Some(span(9, 1, 2))),
        fault("L077", "m.lf", &wide, Some(span(1, 70_001, 70_002))),
        fault("L047", "", "", None),
        "internal error: no match arm matched at m.lf:3:4\n".to_owned(),
    ];
    let rodata: Vec<RoData> = (0..)
        .zip(&texts)
        .map(|(i, text): (u32, _)| text_block(&format!("site.{i}"), text))
        .collect();
    let functions = functions(Profile::Release);
    for (i, text) in texts.iter().enumerate() {
        let mut m = Machine::new(&functions, &rodata, Profile::Release);
        // It may be out of memory
        m.mmap_fails = true;
        m.short_writes = (i % 2 == 0).then_some(5000);
        let report = m.symbol(&format!("site.{i}"));
        assert_eq!(m.call("rt.die", &[report]), Err(Stop::Exit(1)));
        assert_eq!(String::from_utf8_lossy(&m.stderr), *text);
        assert_eq!(m.allocs, 0);
    }

    let mut compact = rodata[..3].to_vec();
    compact_reports(&mut compact);
    let [reports @ .., pool] = compact.as_slice() else {
        panic!("no pool");
    };
    assert!(reports.iter().all(|report| report.bytes.len() == 16));
    let times = pool
        .bytes
        .windows(line.len())
        .filter(|w| *w == line.as_bytes());
    assert_eq!(times.count(), 1);
}

#[test]
fn grow_copies_a_list_to_a_block_with_room() {
    let functions = functions(Profile::Debug);
    let mut m = Machine::new(&functions, &[], Profile::Debug);
    let list = m.list(&[1, 2]);
    let grown = m.call("rt.grow", &[list, 4]).unwrap();
    assert_ne!(grown, list);
    assert_eq!(m.read_list(grown), [1, 2]);
    // The next block starts after all four elements
    assert_eq!(m.call("rt.alloc", &[8]), Ok(grown + 8 + 8 * 4));
}

//! The `stdio` and `fs` routines run through the LIR evaluator, in both profiles.

use super::*;
use crate::build::lir_eval::{Machine, Stop};
use crate::build::runtime;
use crate::build::target::linux_amd64::OPEN_FLAGS;

const PROFILES: [Profile; 2] = [Profile::Debug, Profile::Release];
const EIO: i64 = 5;
const EPIPE: i64 = 32;

fn with_machine(test: impl Fn(&mut Machine)) {
    for profile in PROFILES {
        let functions = [runtime::functions(profile), functions(profile, &OPEN_FLAGS)].concat();
        test(&mut Machine::new(&functions, &[], profile));
    }
}

fn chunks(reads: &[&[u8]]) -> Vec<Result<Vec<u8>, i64>> {
    reads.iter().map(|read| Ok(read.to_vec())).collect()
}

// The `IoError` at `error`
fn shown_error(m: &Machine, error: u64) -> String {
    let name = ["PathNotFound", "AccessDenied", "NotUtf8", "IoFailed"];
    let subject = m.read_text(m.load(error + 8));
    let tag = usize::try_from(m.load(error)).unwrap();
    format!("{} {}", name[tag], String::from_utf8(subject).unwrap())
}

fn shown(m: &Machine, result: u64, ok: impl Fn(&Machine, u64) -> String) -> String {
    let payload = m.load(result + 8);
    match m.load(result) {
        0 => ok(m, payload),
        1 => shown_error(m, payload),
        tag => panic!("not a Result tag: {tag}"),
    }
}

fn text(m: &Machine, at: u64) -> String {
    String::from_utf8(m.read_text(at)).unwrap()
}

fn line(m: &mut Machine) -> String {
    let result = m.call("rt.stdin_line", &[]).unwrap();
    shown(m, result, |m, line| match m.load(line) {
        0 => format!("<{}>", text(m, m.load(line + 8))),
        1 => {
            assert_eq!(line, m.symbol(END_OF_INPUT));
            "end".to_owned()
        }
        tag => panic!("not a StdinLine tag: {tag}"),
    })
}

fn all(m: &mut Machine) -> String {
    let result = m.call("rt.stdin_all", &[]).unwrap();
    shown(m, result, |m, rest| format!("[{}]", text(m, rest)))
}

#[test]
fn stdin_line_takes_up_to_each_newline_across_reads() {
    let cases: [(&[&[u8]], &[&str]); 6] = [
        (&[], &["end", "end"]),
        (&[b"\n"], &["<>", "end"]),
        (&[b"a\n\nb"], &["<a>", "<>", "<b>", "end"]),
        (&[b"a\r\n"], &["<a\r>", "end"]),
        // One line over three reads, then a newline that starts a read
        (
            &[b"ab", b"cd", b"e\nf", b"\ng"],
            &["<abcde>", "<f>", "<g>", "end"],
        ),
        // A scalar split between two reads
        (&[b"\xe6\x97", b"\xa5\n"], &["<日>"]),
    ];
    for (reads, want) in cases {
        with_machine(|m| {
            m.stdin = chunks(reads).into();
            for want in want {
                assert_eq!(line(m), *want, "{reads:?}");
            }
        });
    }
}

#[test]
fn stdin_all_is_what_lines_left_and_then_nothing() {
    with_machine(|m| {
        m.stdin = chunks(&[b"a\nb", b"\nc"]).into();
        assert_eq!(line(m), "<a>");
        assert_eq!(all(m), "[b\nc]");
        assert_eq!(all(m), "[]");
        assert_eq!(line(m), "end");
    });
}

// A terminal can give more bytes after the end of input
#[test]
fn stdin_stays_at_its_end() {
    with_machine(|m| {
        m.stdin = chunks(&[b"a", b"", b"b\n"]).into();
        assert_eq!(line(m), "<a>");
        assert_eq!(line(m), "end");
        assert_eq!(all(m), "[]");
    });
}

#[test]
fn input_longer_than_the_buffer_is_whole_and_its_growth_is_freed() {
    let long: Vec<u8> = (0..300_000u32).map(|i| b'a' + (i % 23) as u8).collect();
    with_machine(|m| {
        m.stdin = chunks(&[&long, b"\n", &long]).into();
        let want = String::from_utf8(long.clone()).unwrap();
        assert_eq!(line(m), format!("<{want}>"));
        assert_eq!(all(m), format!("[{want}]"));
        // `Ok`, `NextLine`, and its text, then `Ok` and its text
        if !m.live.is_empty() {
            assert_eq!(m.live.len(), 5);
        }
    });
}

#[test]
fn input_that_is_not_utf8_is_consumed_and_freed() {
    with_machine(|m| {
        m.stdin = chunks(&[b"\xff\nb\nc\xc3"]).into();
        assert_eq!(line(m), "NotUtf8 stdin");
        // `Err` and `NotUtf8`: the text itself is gone
        assert!(m.live.is_empty() || m.live.len() == 2, "{:?}", m.live);
        assert_eq!(line(m), "<b>");
        assert_eq!(all(m), "NotUtf8 stdin");
        assert_eq!(all(m), "[]");
    });
}

#[test]
fn reads_retry_eintr_and_report_other_errors() {
    with_machine(|m| {
        m.stdin = vec![
            Err(EINTR),
            Ok(b"a".to_vec()),
            Err(EINTR),
            Err(-EIO),
            Ok(b"b".to_vec()),
        ]
        .into();
        assert_eq!(line(m), "IoFailed stdin");
        assert!(m.live.is_empty() || m.live.len() == 2, "{:?}", m.live);
        assert_eq!(all(m), "[b]");
    });
}

#[test]
fn input_past_memory_is_l047() {
    with_machine(|m| {
        m.mmap_fails = true;
        assert_eq!(m.call("rt.stdin_all", &[]), Err(Stop::Exit(1)));
        assert_eq!(m.stderr, b"fault L047: out of memory\n");
    });
}

#[test]
fn stdout_write_writes_every_byte_or_says_why_not() {
    with_machine(|m| {
        let write = |m: &mut Machine, bytes: &[u8]| {
            let text = m.text(bytes);
            let result = m.call("rt.stdout_write", &[text]).unwrap();
            shown(m, result, |_, nothing| format!("ok {nothing}"))
        };
        m.short_writes = Some(3);
        assert_eq!(write(m, b"hello, world"), "ok 0");
        assert_eq!(write(m, b""), "ok 0");
        assert_eq!(m.stdout, b"hello, world");
        for (errno, want) in [
            (EPIPE, "IoFailed stdout"),
            (EACCES, "AccessDenied stdout"),
            (EPERM, "AccessDenied stdout"),
            (ENOENT, "PathNotFound stdout"),
            // A write that accepts nothing is not a success
            (0, "IoFailed stdout"),
        ] {
            m.stdout_fails = Some(-errno);
            assert_eq!(write(m, b"x"), want, "{errno}");
            assert_eq!(write(m, b""), "ok 0", "nothing to write");
        }
    });
}

fn read(m: &mut Machine, path: &[u8]) -> String {
    let path = m.text(path);
    let result = m.call("rt.fs_read", &[path]).unwrap();
    assert!(m.descriptors.iter().eq(&[0, 1, 2]), "it is closed");
    shown(m, result, |m, at| format!("[{}]", text(m, at)))
}

fn write(m: &mut Machine, path: &[u8], bytes: &[u8]) -> String {
    let (path, bytes) = (m.text(path), m.text(bytes));
    let result = m.call("rt.fs_write", &[path, bytes]).unwrap();
    assert!(m.descriptors.iter().eq(&[0, 1, 2]), "it is closed");
    shown(m, result, |_, nothing| format!("ok {nothing}"))
}

#[test]
fn a_file_reads_back_whole_whatever_its_length() {
    let room = usize::try_from(FILE_ROOM).unwrap();
    for len in [0, 1, room - 1, room, room + 1, 2 * room, 100_000] {
        let bytes: Vec<u8> = (b'a'..=b'w').cycle().take(len).collect();
        with_machine(|m| {
            m.short_writes = Some(3000);
            assert_eq!(write(m, b"d/a.txt", b"longer than some of them"), "ok 0");
            assert_eq!(write(m, b"d/a.txt", &bytes), "ok 0");
            assert!(m.files[&b"d/a.txt"[..]] == bytes, "{len}");
            m.live.clear();
            let want = String::from_utf8(bytes.clone()).unwrap();
            assert!(read(m, b"d/a.txt") == format!("[{want}]"), "{len}");
            // `Ok` and its text: the copy of the path and what the text outgrew are freed
            assert!(m.live.is_empty() || m.live.len() == 2, "{:?}", m.live);
        });
    }
}

#[test]
fn a_path_with_a_nul_opens_nothing() {
    with_machine(|m| {
        m.files.insert(b"a".to_vec(), b"kept".to_vec());
        for path in [&b"a\0"[..], b"a\0b", b"\0"] {
            let shown = String::from_utf8(path.to_vec()).unwrap();
            assert_eq!(read(m, path), format!("PathNotFound {shown}"));
            assert_eq!(write(m, path, b"x"), format!("PathNotFound {shown}"));
        }
        assert_eq!(m.files.len(), 1);
        assert_eq!(read(m, b"a"), "[kept]");
    });
}

#[test]
fn a_file_that_fails_names_its_path() {
    for (errno, want) in [
        (ENOENT, "PathNotFound a"),
        (EACCES, "AccessDenied a"),
        (EPERM, "AccessDenied a"),
        (EIO, "IoFailed a"),
    ] {
        with_machine(|m| {
            m.files.insert(b"a".to_vec(), b"text".to_vec());
            let error = Some(-errno);
            for (fails, reads, writes) in [
                ([error, None, None], want, want),
                ([None, error, None], want, "ok 0"),
                ([None, None, error], "[]", want),
            ] {
                m.file_fails = fails;
                assert_eq!(read(m, b"a"), reads);
                assert_eq!(write(m, b"a", b"x"), writes);
                m.files.insert(b"a".to_vec(), Vec::new());
            }
        });
    }
    with_machine(|m| {
        m.files.insert(b"a".to_vec(), b"a\xff".to_vec());
        assert_eq!(read(m, b"a"), "NotUtf8 a");
        // `Err` and `NotUtf8`: the text itself is gone
        assert!(m.live.is_empty() || m.live.len() == 2, "{:?}", m.live);
        assert_eq!(read(m, b"b"), "PathNotFound b");
    });
}

// The error is one more owner of the path, which its caller still drops
#[test]
fn an_error_shares_a_counted_path() {
    let functions = [
        runtime::functions(Profile::Release),
        functions(Profile::Release, &OPEN_FLAGS),
    ]
    .concat();
    let mut m = Machine::new(&functions, &[], Profile::Release);
    let path = m.call("rt.int_to_text", &[7]).unwrap();
    let text = m.text(b"x");
    m.call("rt.fs_read", &[path]).unwrap();
    assert_eq!(m.load(path - 8), 2);
    m.call("rt.fs_write", &[path, text]).unwrap();
    assert_eq!(m.load(path - 8), 2);
}

#[test]
fn utf8_valid_agrees_with_rust() {
    // Every one- and two-byte input, and the edges of the longer forms
    let mut inputs: Vec<Vec<u8>> = (0..=255u8).map(|a| vec![a]).collect();
    inputs.extend((0..=u16::MAX).map(|n| n.to_be_bytes().to_vec()));
    let edges = [0x00, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0, 0xff];
    for lead in 0xe0..=0xf5u8 {
        for second in edges {
            for third in edges {
                inputs.push(vec![lead, second, third]);
                inputs.extend(edges.map(|fourth| vec![lead, second, third, fourth]));
                inputs.push(vec![lead, second, third, 0x80, b'a']);
            }
        }
    }
    inputs.push("aé日😀z".as_bytes().to_vec());
    let functions = [
        runtime::functions(Profile::Debug),
        functions(Profile::Debug, &OPEN_FLAGS),
    ]
    .concat();
    let mut m = Machine::new(&functions, &[], Profile::Debug);
    let at = m.text(&[0; 24]) + 8;
    for input in inputs {
        let mut word = [0; 8];
        word[..input.len().min(8)].copy_from_slice(&input[..input.len().min(8)]);
        m.store(at, u64::from_le_bytes(word));
        let len = input.len().min(8);
        let got = m.call("rt.utf8_valid", &[at, len as u64]).unwrap();
        let want = std::str::from_utf8(&input[..len]).is_ok();
        assert_eq!(got, u64::from(want), "{input:x?}");
    }
}

#[test]
fn host_init_ignores_sigpipe_and_fills_the_closed_descriptors() {
    for (open, want) in [
        (&[0, 1, 2][..], &[0, 1, 2][..]),
        (&[0, 2], &[0, 1, 2]),
        (&[], &[0, 1, 2]),
        // Inherited descriptors stay
        (&[0, 1, 2, 3], &[0, 1, 2, 3]),
    ] {
        with_machine(|m| {
            m.descriptors = open.iter().copied().collect();
            m.call("rt.host_init", &[]).unwrap();
            assert!(m.sigpipe_ignored);
            assert!(m.descriptors.iter().eq(want), "{:?}", m.descriptors);
        });
    }
    // Nothing to open: no loop, and nothing to close
    with_machine(|m| {
        m.open_fails = true;
        m.descriptors = [0].into();
        m.call("rt.host_init", &[]).unwrap();
        assert!(m.descriptors.iter().eq(&[0]));
    });
}

#[test]
fn every_host_routine_is_nosplit() {
    for profile in PROFILES {
        assert!(
            functions(profile, &OPEN_FLAGS)
                .iter()
                .all(|f| f.stack_site.is_none())
        );
    }
}

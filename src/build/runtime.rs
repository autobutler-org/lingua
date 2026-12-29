//! The runtime, written as LIR so every target compiles it through the same selection
//! (docs/build.md, Runtime). Every routine is nosplit (no stack check): none recurses, and
//! together they fit the 64 KiB stack reserve.
//!
//! The per-target shims they call: `rt.sys_write(fd, ptr, len) -> n`, `rt.sys_exit(code)`,
//! `rt.sys_mmap(size) -> ptr or 0`, `rt.sys_munmap(ptr, size)`, `rt.sys_clock(buf)`, `rt.sys_getpid() -> n`,
//! `rt.sys_gettid() -> n`, and `rt.sys_getaffinity(buf) -> bytes or negative`. Targets also
//! define the Text blocks `rt.os` and `rt.arch`.
//!
//! [`Profile::Debug`] bumps and never frees. [`Profile::Release`] counts references
//! (docs/build.md, Memory): every block, in rodata too, has its count at `ptr - 8`, and a heap
//! block has its size at `ptr - 16`. A routine borrows its arguments and returns an owned
//! block, except that `rt.join` takes over `left`, `rt.append` and `rt.own` their list,
//! `rt.swap` its item, and `rt.ok` and `rt.err` their payload.

pub mod host;

use std::collections::HashMap;

use super::Profile;
use super::lir::{BinOp, CmpOp, FnBuilder, LirFn, RoData, VReg, singleton_block, text_block};
use super::prog::SymName;
use crate::report;

/// The `fault L047: out of memory` report, which has no span.
pub const OOM: &str = "site.oom";
/// What release reports share ([`compact_reports`]).
const REPORT_POOL: &str = "site.pool";
pub const OUT_OF_RANGE: &str = "var.prelude.BoundsError.OutOfRange";
pub const NOT_AN_INTEGER: &str = "var.prelude.BoundsError.NotAnInteger";

/// `StdinLine`'s variant with no payload. Here and not in [`host`], because a program can name it
/// without reading stdin.
const END_OF_INPUT: &str = "var.prelude.StdinLine.EndOfInput";

/// Writable words in `.bss`: the heap's bump pointer and end, the stack bound rt0 sets, and
/// the process's initial stack pointer (`argc`, then `argv`).
pub const BSS: [&str; 4] = ["rt.heap_ptr", "rt.heap_end", "rt.stack_limit", "rt.argp"];

const CHUNK: i64 = 4 << 20;
const CHUNK_ALIGN: i64 = 64 << 10;

/// The offset of a block's reference count: 1 for one owner, negative for rodata.
pub const COUNT: i32 = -8;
/// The offset of a heap block's size, this header included. A power of two.
pub const SIZE: i32 = -16;
/// The count of a block that is never freed.
pub const IMMORTAL: i64 = -1;
const HEADER: i64 = 16;
const MIN_CLASS: i64 = 32;
/// A block over this is its own mapping.
const MAX_CLASS: i64 = 4096;
/// The head of the free list of each size class, at `size / 4`: 8 bytes apart from the
/// smallest up, so a class needs no logarithm to find.
const FREE_LISTS: &str = "rt.free_lists";
const FREE_LISTS_WORDS: i64 = MAX_CLASS / 32 + 1;

const EINTR: i64 = -4;
const EIO: i64 = -5;
const STDERR: i64 = 2;

/// The runtime's functions for `profile`, in layout order.
#[must_use]
pub fn functions(profile: Profile) -> Vec<LirFn> {
    let counted = profile == Profile::Release;
    let mut functions = if counted {
        vec![
            counted_alloc(),
            free(),
            inc(),
            drop_leaf(),
            counted_join("rt.join", false, false),
            counted_join("rt.join.heap", true, false),
            counted_join("rt.append", false, true),
            counted_join("rt.append.heap", true, true),
            own("rt.own", false),
            own("rt.own.heap", true),
            swap(),
            list_index("rt.list_index.heap", true),
            slice("rt.slice.heap", true),
            reverse("rt.reverse.heap", true),
            put("rt.put.heap", true),
            repeat("rt.repeat.heap", true),
        ]
    } else {
        vec![alloc(), join(), append(), grow()]
    };
    functions.extend([
        die(counted),
        write_all(),
        log(),
        clock_now(counted),
        bytes_eq(),
        text_eq(),
        copy(),
        text_new(),
        substr(),
        text_concat(),
        text_concat_args("rt.text_concat2", 2),
        text_concat_args("rt.text_concat3", 3),
        int_to_text(),
        trim(),
        lower(),
        split(),
        contains(),
        starts_with(),
        ends_with(),
        replace(),
        chars(),
        bytes(),
        result("rt.ok", 0),
        result("rt.err", 1),
        list_index("rt.list_index", false),
        slice("rt.slice", false),
        reverse("rt.reverse", false),
        put("rt.put", false),
        repeat("rt.repeat", false),
        int_in_int(),
        int_in_text(),
        percent(),
        cstr_to_text(),
        ncpu(counted),
        process(),
    ]);
    functions
}

/// The runtime's read-only data.
#[must_use]
pub fn rodata() -> Vec<RoData> {
    vec![
        text_block("rt.newline", "\n"),
        text_block("rt.main_name", "main"),
        text_block(OOM, &report::fault("L047", "", "", None)),
        singleton_block(OUT_OF_RANGE, 0),
        singleton_block(NOT_AN_INTEGER, 1),
        singleton_block(END_OF_INPUT, 1),
    ]
}

/// The `.bss` symbols for `profile`, 8 bytes each.
#[must_use]
pub fn bss(profile: Profile) -> Vec<SymName> {
    let free_lists = (profile == Profile::Release).then_some(FREE_LISTS);
    BSS.into_iter()
        .chain(free_lists)
        .map(str::to_owned)
        .collect()
}

/// Gives linked `Release` data what reference counting needs of it: an immortal count in the
/// word before each rodata block a value can point to, and the rest of the free-list table
/// after its first word. The linker lays both sections out in order, 8-byte aligned, so each
/// extra word needs only a name of its own.
pub fn count_data(rodata: &mut Vec<RoData>, bss: &mut Vec<SymName>) {
    *rodata = std::mem::take(rodata)
        .into_iter()
        .flat_map(|block| {
            // A report is only ever written out
            let count = (!block.name.starts_with("site.")).then(|| RoData {
                name: format!("{}.count", block.name),
                bytes: IMMORTAL.to_le_bytes().to_vec(),
            });
            count.into_iter().chain([block])
        })
        .collect();
    if let Some(at) = bss.iter().position(|name| name == FREE_LISTS) {
        bss.remove(at);
        bss.push(FREE_LISTS.to_owned());
        bss.extend((1..FREE_LISTS_WORDS).map(|i| format!("{FREE_LISTS}.{i}")));
    }
}

// The text `report` renders, without its last newline, in parts that other reports are likely to
// share: `fault L040: arithmetic overflow\n  --> path:`, then `line:column`, then everything up to
// the last gutter. After those come some spaces and some carets. A report of another shape is all
// in the first part.
fn parts(text: &str) -> ([&str; 3], u16, u16) {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let split = || {
        let indented = text.trim_end_matches('^');
        let gutter = indented.trim_end_matches(' ').strip_suffix('|')?.len() + "| ".len();
        let spaces = u16::try_from(indented.len().checked_sub(gutter)?).ok()?;
        let carets = u16::try_from(text.len() - indented.len()).ok()?;
        spaces.checked_add(carets)?;
        let (source, _) = text[..gutter].rmatch_indices('\n').nth(2)?;
        let (colon, _) = text[..source].rmatch_indices(':').nth(1)?;
        let parts = [
            &text[..=colon],
            &text[colon + 1..source],
            &text[source..gutter],
        ];
        Some((parts, spaces, carets))
    };
    split().unwrap_or(([text, "", ""], 0, 0))
}

/// Rewrites each report of linked `Release` data for `rt.die`, and adds the pool they share, so
/// that a source line is stored once however many sites are on it. A report becomes 16 bytes: the
/// offsets in the pool of its three parts, 32 bits each, then the offset and the length of its
/// spaces and carets, 16 bits each. A part is `{len, bytes}`, unaligned. The pool starts with the
/// longest runs of spaces and of carets, one after the other, and each report's are a slice of
/// that. Offsets, because static data holds no pointers.
pub fn compact_reports(rodata: &mut Vec<RoData>) {
    let texts: Vec<Option<String>> = rodata
        .iter()
        .map(|block| {
            let report = block.name.starts_with("site.");
            report.then(|| {
                let (len, bytes) = block.bytes.split_at(8.min(block.bytes.len()));
                let len = len.try_into().map_or(0, u64::from_le_bytes);
                let len = usize::try_from(len).unwrap_or(usize::MAX).min(bytes.len());
                String::from_utf8_lossy(&bytes[..len]).into_owned()
            })
        })
        .collect();
    let reports = || texts.iter().flatten().map(|text| parts(text));
    let spaces = reports().map(|(_, spaces, _)| spaces).max().unwrap_or(0);
    let carets = reports().map(|(_, _, carets)| carets).max().unwrap_or(0);
    let mut pool = [
        vec![b' '; usize::from(spaces)],
        vec![b'^'; usize::from(carets)],
    ]
    .concat();
    let mut offsets: HashMap<&str, u32> = HashMap::new();
    for (block, text) in rodata.iter_mut().zip(&texts) {
        let Some(text) = text else { continue };
        let (parts, indent, carets) = parts(text);
        block.bytes.clear();
        for part in parts {
            let offset = *offsets.entry(part).or_insert_with(|| {
                let at = u32::try_from(pool.len()).unwrap_or(u32::MAX);
                pool.extend((part.len() as u64).to_le_bytes());
                pool.extend(part.as_bytes());
                at
            });
            block.bytes.extend(offset.to_le_bytes());
        }
        block.bytes.extend((spaces - indent).to_le_bytes());
        block.bytes.extend((indent + carets).to_le_bytes());
    }
    if !offsets.is_empty() {
        pool.resize(pool.len().next_multiple_of(8), 0);
        rodata.push(RoData {
            name: REPORT_POOL.to_owned(),
            bytes: pool,
        });
    }
}

fn add(b: &mut FnBuilder, x: VReg, y: VReg) -> VReg {
    b.bin(BinOp::Add, x, y)
}

fn sub(b: &mut FnBuilder, x: VReg, y: VReg) -> VReg {
    b.bin(BinOp::Sub, x, y)
}

fn add_n(b: &mut FnBuilder, x: VReg, n: i64) -> VReg {
    let k = b.konst(n);
    add(b, x, k)
}

// A mutable copy of `init`
pub(super) fn var(b: &mut FnBuilder, init: VReg) -> VReg {
    let v = b.fresh();
    b.mov(v, init);
    v
}

fn set_const(b: &mut FnBuilder, dst: VReg, n: i64) {
    let k = b.konst(n);
    b.mov(dst, k);
}

// `&text.bytes[i]`
fn byte_at(b: &mut FnBuilder, text: VReg, i: VReg) -> VReg {
    let base = add(b, text, i);
    b.load8(base, 8)
}

// `&list.elems[i]`
pub(super) fn elem_addr(b: &mut FnBuilder, list: VReg, i: VReg) -> VReg {
    let three = b.konst(3);
    let off = b.bin(BinOp::Shl, i, three);
    let at = add(b, list, off);
    add_n(b, at, 8)
}

// for i in 0 until n
pub(super) fn for_each(b: &mut FnBuilder, n: VReg, body: impl FnOnce(&mut FnBuilder, VReg)) {
    let zero = b.konst(0);
    let i = var(b, zero);
    b.while_(
        |b| b.cmp(CmpOp::Lt, i, n),
        |b| {
            body(b, i);
            b.add_imm(i, 1);
        },
    );
}

// for i in 0 until n, in two loops: `word` sees each `i` that starts 8 whole bytes, then `byte`
// each of the `n % 8` left, so neither reaches past `n`. The addresses `i` indexes need no
// alignment: every target loads and stores unaligned words.
fn for_each_word(
    b: &mut FnBuilder,
    n: VReg,
    word: impl FnOnce(&mut FnBuilder, VReg),
    byte: impl FnOnce(&mut FnBuilder, VReg),
) {
    let mask = b.konst(-8);
    let words = b.bin(BinOp::And, n, mask);
    let zero = b.konst(0);
    let i = var(b, zero);
    for (end, step, body) in [
        (
            words,
            8,
            Box::new(word) as Box<dyn FnOnce(&mut FnBuilder, VReg)>,
        ),
        (n, 1, Box::new(byte)),
    ] {
        b.while_(
            |b| b.cmp(CmpOp::Lt, i, end),
            |b| {
                body(b, i);
                b.add_imm(i, step);
            },
        );
    }
}

// Debug `rt.alloc(bytes) -> ptr`: bump allocation over mmap'd chunks
fn alloc() -> LirFn {
    let mut b = FnBuilder::new("rt.alloc", 1, None);
    let seven = b.konst(7);
    let mask = b.konst(-8);
    let rounded = add(&mut b, 0, seven);
    let n = b.bin(BinOp::And, rounded, mask);
    let ptr_sym = b.addr("rt.heap_ptr");
    let end_sym = b.addr("rt.heap_end");
    let loaded = b.load(ptr_sym, 0);
    let p = var(&mut b, loaded);
    let end = b.load(end_sym, 0);
    let next = add(&mut b, p, n);
    let full = b.cmp(CmpOp::ULt, end, next);
    b.if_(full, |b| {
        let round = b.konst(CHUNK_ALIGN - 1);
        let align = b.konst(-CHUNK_ALIGN);
        let up = add(b, n, round);
        let wanted = b.bin(BinOp::And, up, align);
        let size = b.konst(CHUNK);
        let small = b.cmp(CmpOp::ULt, wanted, size);
        b.if_(small, |b| b.mov(wanted, size));
        let base = map(b, wanted);
        let chunk_end = add(b, base, wanted);
        b.store(end_sym, 0, chunk_end);
        b.mov(p, base);
    });
    let bumped = add(&mut b, p, n);
    b.store(ptr_sym, 0, bumped);
    b.ret(Some(p));
    b.finish()
}

// `size` fresh bytes, or `L047`
fn map(b: &mut FnBuilder, size: VReg) -> VReg {
    let base = b.call("rt.sys_mmap", &[size]);
    let failed = b.cmp_imm(CmpOp::Eq, base, 0);
    b.if_(failed, |b| {
        let report = b.addr(OOM);
        b.call_void("rt.die", &[report]);
    });
    base
}

// `&rt.free_lists[size / 32]`
fn free_list(b: &mut FnBuilder, size: VReg) -> VReg {
    let table = b.addr(FREE_LISTS);
    let two = b.konst(2);
    let off = b.bin(BinOp::Shr, size, two);
    add(b, table, off)
}

// Release `rt.alloc(bytes) -> ptr`: a block of the next power of two with one owner. It comes
// from its class's free list, else off the current slab, or is its own mapping when large.
// Rounding a mapping up too gives `rt.join` the slack that makes appending amortized O(1);
// pages nothing writes to cost no memory. A block holds what its last owner left in it.
fn counted_alloc() -> LirFn {
    let mut b = FnBuilder::new("rt.alloc", 1, None);
    let need = add_n(&mut b, 0, HEADER);
    let size = b.konst(MIN_CLASS);
    let size = var(&mut b, size);
    let one = b.konst(1);
    b.while_(
        |b| b.cmp(CmpOp::ULt, size, need),
        |b| b.bin_into(size, BinOp::Shl, size, one),
    );
    let block = b.fresh();
    let max = b.konst(MAX_CLASS);
    let large = b.cmp(CmpOp::ULt, max, size);
    b.if_else(
        large,
        |b| {
            // At least a page of every target, so that `munmap` gets whole pages
            let least = b.konst(CHUNK_ALIGN);
            let small = b.cmp(CmpOp::ULt, size, least);
            b.if_(small, |b| b.mov(size, least));
            let base = map(b, size);
            b.mov(block, base);
        },
        |b| {
            let list = free_list(b, size);
            let head = b.load(list, 0);
            b.if_else(
                head,
                |b| {
                    let next = b.load(head, 0);
                    b.store(list, 0, next);
                    b.mov(block, head);
                },
                |b| {
                    let (ptr_sym, end_sym) = (b.addr("rt.heap_ptr"), b.addr("rt.heap_end"));
                    let ptr = b.load(ptr_sym, 0);
                    b.mov(block, ptr);
                    let end = b.load(end_sym, 0);
                    let next = add(b, block, size);
                    let full = b.cmp(CmpOp::ULt, end, next);
                    b.if_(full, |b| {
                        let slab = b.konst(CHUNK);
                        let base = map(b, slab);
                        let end = add(b, base, slab);
                        b.store(end_sym, 0, end);
                        b.mov(block, base);
                    });
                    let next = add(b, block, size);
                    b.store(ptr_sym, 0, next);
                },
            );
        },
    );
    b.store(block, 0, size);
    b.store(block, 8, one);
    let ptr = add_n(&mut b, block, HEADER);
    b.ret(Some(ptr));
    b.finish()
}

// rt.free(ptr): back to its free list, or unmapped. Counts are the caller's business.
fn free() -> LirFn {
    let mut b = FnBuilder::new("rt.free", 1, None);
    let block = add_n(&mut b, 0, -HEADER);
    let size = b.load(block, 0);
    let max = b.konst(MAX_CLASS);
    let large = b.cmp(CmpOp::ULt, max, size);
    b.if_else(
        large,
        |b| b.call_void("rt.sys_munmap", &[block, size]),
        |b| {
            let list = free_list(b, size);
            let head = b.load(list, 0);
            b.store(block, 0, head);
            b.store(list, 0, block);
        },
    );
    b.ret(None);
    b.finish()
}

// rt.inc(ptr): one more owner, unless it is immortal
fn inc() -> LirFn {
    let mut b = FnBuilder::new("rt.inc", 1, None);
    let count = b.load(0, COUNT);
    let zero = b.konst(0);
    let counted = b.cmp(CmpOp::Lt, zero, count);
    b.if_(counted, |b| {
        let more = add_n(b, count, 1);
        b.store(0, COUNT, more);
    });
    b.ret(None);
    b.finish()
}

/// One owner fewer for `ptr`: `last` runs instead when that was the only one, with the count
/// left at 1. An immortal count stays as it is.
pub(super) fn dec(b: &mut FnBuilder, ptr: VReg, last: impl FnOnce(&mut FnBuilder)) {
    let count = b.load(ptr, COUNT);
    let one = b.konst(1);
    let unique = b.cmp(CmpOp::Eq, count, one);
    b.if_else(unique, last, |b| {
        let shared = b.cmp(CmpOp::Lt, one, count);
        b.if_(shared, |b| {
            let fewer = sub(b, count, one);
            b.store(ptr, COUNT, fewer);
        });
    });
}

// rt.drop(ptr): one owner fewer for a block that points to nothing. `opt::rc` writes a
// `rt.drop.<type>` for each type that does.
fn drop_leaf() -> LirFn {
    let mut b = FnBuilder::new("rt.drop", 1, None);
    dec(&mut b, 0, |b| b.call_void("rt.free", &[0]));
    b.ret(None);
    b.finish()
}

// rt.die(report): write the pre-rendered report to stderr and exit 1. A release report is what
// `compact_reports` made of it.
fn die(compact: bool) -> LirFn {
    let mut b = FnBuilder::new("rt.die", 1, None);
    let fd = b.konst(STDERR);
    if compact {
        let pool = b.addr(REPORT_POOL);
        let (low, thirty_two, sixteen) = (b.konst(0xffff_ffff), b.konst(32), b.konst(16));
        let first = b.load(0, 0);
        let second = b.load(0, 8);
        let header = b.bin(BinOp::And, first, low);
        let position = b.bin(BinOp::Shr, first, thirty_two);
        let source = b.bin(BinOp::And, second, low);
        for off in [header, position, source] {
            let text = add(&mut b, pool, off);
            let len = b.load(text, 0);
            let bytes = add_n(&mut b, text, 8);
            b.call_void("rt.write_all", &[fd, bytes, len]);
        }
        let carets = b.bin(BinOp::Shr, second, thirty_two);
        let mask = b.konst(0xffff);
        let from = b.bin(BinOp::And, carets, mask);
        let from = add(&mut b, pool, from);
        let len = b.bin(BinOp::Shr, carets, sixteen);
        b.call_void("rt.write_all", &[fd, from, len]);
        let newline = b.addr("rt.newline");
        let newline = add_n(&mut b, newline, 8);
        let one = b.konst(1);
        b.call_void("rt.write_all", &[fd, newline, one]);
    } else {
        let len = b.load(0, 0);
        let bytes = add_n(&mut b, 0, 8);
        b.call_void("rt.write_all", &[fd, bytes, len]);
    }
    let one = b.konst(1);
    b.call_void("rt.sys_exit", &[one]);
    b.ret(None);
    b.finish()
}

// How many of `left` bytes to read or write in one system call: darwin refuses more than
// `i32::MAX`
fn at_once(b: &mut FnBuilder, left: VReg) -> VReg {
    let size = var(b, left);
    let most = b.konst(1 << 30);
    let over = b.cmp(CmpOp::Lt, most, size);
    b.if_(over, |b| b.mov(size, most));
    size
}

// rt.write_all(fd, ptr, len) -> 0, or -errno: write until done, retrying EINTR. A write that
// accepts nothing is an error too.
fn write_all() -> LirFn {
    let mut b = FnBuilder::new("rt.write_all", 3, None);
    let p = var(&mut b, 1);
    let left = var(&mut b, 2);
    b.while_(
        |b| {
            let zero = b.konst(0);
            b.cmp(CmpOp::Lt, zero, left)
        },
        |b| {
            let size = at_once(b, left);
            let n = b.call("rt.sys_write", &[0, p, size]);
            let zero = b.konst(0);
            let wrote = b.cmp(CmpOp::Lt, zero, n);
            b.if_else(
                wrote,
                |b| {
                    b.bin_into(p, BinOp::Add, p, n);
                    b.bin_into(left, BinOp::Sub, left, n);
                },
                |b| {
                    let other = b.cmp_imm(CmpOp::Ne, n, EINTR);
                    b.if_(other, |b| {
                        let error = var(b, n);
                        let nothing = b.cmp(CmpOp::Eq, n, zero);
                        b.if_(nothing, |b| set_const(b, error, EIO));
                        b.ret(Some(error));
                    });
                },
            );
        },
    );
    let zero = b.konst(0);
    b.ret(Some(zero));
    b.finish()
}

// rt.log(text) -> 0: the text, then "\n", to stderr
fn log() -> LirFn {
    let mut b = FnBuilder::new("rt.log", 1, None);
    let fd = b.konst(STDERR);
    let len = b.load(0, 0);
    let bytes = add_n(&mut b, 0, 8);
    b.call_void("rt.write_all", &[fd, bytes, len]);
    let newline = b.addr("rt.newline");
    let newline = add_n(&mut b, newline, 8);
    let one = b.konst(1);
    b.call_void("rt.write_all", &[fd, newline, one]);
    let zero = b.konst(0);
    b.ret(Some(zero));
    b.finish()
}

// rt.clock_now() -> seconds: clock_gettime(CLOCK_REALTIME).tv_sec
fn clock_now(counted: bool) -> LirFn {
    let mut b = FnBuilder::new("rt.clock_now", 0, None);
    let size = b.konst(16);
    let buf = b.call("rt.alloc", &[size]);
    b.call_void("rt.sys_clock", &[buf]);
    let seconds = b.load(buf, 0);
    if counted {
        b.call_void("rt.free", &[buf]);
    }
    b.ret(Some(seconds));
    b.finish()
}

// rt.bytes_eq(p, q, n) -> 0/1, a word at a time
fn bytes_eq() -> LirFn {
    let mut b = FnBuilder::new("rt.bytes_eq", 3, None);
    let compare = |b: &mut FnBuilder, i, load: fn(&mut FnBuilder, VReg, i32) -> VReg| {
        let x = add(b, 0, i);
        let y = add(b, 1, i);
        let x = load(b, x, 0);
        let y = load(b, y, 0);
        let differ = b.cmp(CmpOp::Ne, x, y);
        b.if_(differ, |b| {
            let zero = b.konst(0);
            b.ret(Some(zero));
        });
    };
    for_each_word(
        &mut b,
        2,
        |b, i| compare(b, i, FnBuilder::load),
        |b, i| compare(b, i, FnBuilder::load8),
    );
    let one = b.konst(1);
    b.ret(Some(one));
    b.finish()
}

// rt.text_eq(a, b) -> 0/1: equal lengths and equal bytes
fn text_eq() -> LirFn {
    let mut b = FnBuilder::new("rt.text_eq", 2, None);
    let la = b.load(0, 0);
    let lb = b.load(1, 0);
    let differ = b.cmp(CmpOp::Ne, la, lb);
    b.if_(differ, |b| {
        let zero = b.konst(0);
        b.ret(Some(zero));
    });
    let pa = add_n(&mut b, 0, 8);
    let pb = add_n(&mut b, 1, 8);
    let equal = b.call("rt.bytes_eq", &[pa, pb, la]);
    b.ret(Some(equal));
    b.finish()
}

// rt.copy(dst, src, n) -> 0: n bytes, a word at a time; the two runs do not overlap
fn copy() -> LirFn {
    let mut b = FnBuilder::new("rt.copy", 3, None);
    for_each_word(
        &mut b,
        2,
        |b, i| {
            let from = add(b, 1, i);
            let word = b.load(from, 0);
            let to = add(b, 0, i);
            b.store(to, 0, word);
        },
        |b, i| {
            let from = add(b, 1, i);
            let byte = b.load8(from, 0);
            let to = add(b, 0, i);
            b.store8(to, 0, byte);
        },
    );
    let zero = b.konst(0);
    b.ret(Some(zero));
    b.finish()
}

// rt.text_new(len) -> text with `len` set and its bytes left to the caller
fn text_new() -> LirFn {
    let mut b = FnBuilder::new("rt.text_new", 1, None);
    let size = add_n(&mut b, 0, 8);
    let text = b.call("rt.alloc", &[size]);
    b.store(text, 0, 0);
    b.ret(Some(text));
    b.finish()
}

// rt.substr(text, start, n) -> text
fn substr() -> LirFn {
    let mut b = FnBuilder::new("rt.substr", 3, None);
    let text = b.call("rt.text_new", &[2]);
    let to = add_n(&mut b, text, 8);
    let from = add(&mut b, 0, 1);
    let from = add_n(&mut b, from, 8);
    b.call_void("rt.copy", &[to, from, 2]);
    b.ret(Some(text));
    b.finish()
}

// rt.text_concat(list) -> text: one allocation of the summed length
fn text_concat() -> LirFn {
    let mut b = FnBuilder::new("rt.text_concat", 1, None);
    let n = b.load(0, 0);
    let zero = b.konst(0);
    let total = var(&mut b, zero);
    for_each(&mut b, n, |b, i| {
        let at = elem_addr(b, 0, i);
        let text = b.load(at, 0);
        let len = b.load(text, 0);
        b.bin_into(total, BinOp::Add, total, len);
    });
    let out = b.call("rt.text_new", &[total]);
    let start = add_n(&mut b, out, 8);
    let cursor = var(&mut b, start);
    for_each(&mut b, n, |b, i| {
        let at = elem_addr(b, 0, i);
        let text = b.load(at, 0);
        let len = b.load(text, 0);
        let bytes = add_n(b, text, 8);
        b.call_void("rt.copy", &[cursor, bytes, len]);
        b.bin_into(cursor, BinOp::Add, cursor, len);
    });
    b.ret(Some(out));
    b.finish()
}

// rt.text_concat2(a, b), rt.text_concat3(a, b, c) -> text: as `rt.text_concat`, with the parts
// as arguments instead of in a list
fn text_concat_args(name: &str, parts: VReg) -> LirFn {
    let mut b = FnBuilder::new(name, parts, None);
    let lens: Vec<VReg> = (0..parts).map(|part| b.load(part, 0)).collect();
    let total = lens[1..]
        .iter()
        .fold(lens[0], |sum, &len| add(&mut b, sum, len));
    let out = b.call("rt.text_new", &[total]);
    let mut to = add_n(&mut b, out, 8);
    for (part, len) in (0..).zip(lens) {
        let bytes = add_n(&mut b, part, 8);
        b.call_void("rt.copy", &[to, bytes, len]);
        to = add(&mut b, to, len);
    }
    b.ret(Some(out));
    b.finish()
}

// rt.int_to_text(n) -> text: decimal, `-` only if negative. The magnitude is unsigned, so
// `0 - INT_MIN` (2^63) is exact.
fn int_to_text() -> LirFn {
    let mut b = FnBuilder::new("rt.int_to_text", 1, None);
    let zero = b.konst(0);
    let ten = b.konst(10);
    let negative = b.cmp(CmpOp::Lt, 0, zero);
    let magnitude = var(&mut b, 0);
    b.if_(negative, |b| b.bin_into(magnitude, BinOp::Sub, zero, 0));
    let one = b.konst(1);
    let digits = var(&mut b, one);
    let rest = var(&mut b, magnitude);
    b.while_(
        |b| {
            let small = b.cmp(CmpOp::ULt, rest, ten);
            b.cmp_imm(CmpOp::Eq, small, 0)
        },
        |b| {
            b.bin_into(rest, BinOp::UDiv, rest, ten);
            b.add_imm(digits, 1);
        },
    );
    let len = add(&mut b, digits, negative);
    let text = b.call("rt.text_new", &[len]);
    b.if_(negative, |b| {
        let minus = b.konst(i64::from(b'-'));
        b.store8(text, 8, minus);
    });
    // the last digit's address, walking left
    let end = add(&mut b, text, len);
    let at = var(&mut b, end);
    b.while_(
        |b| b.cmp(CmpOp::Lt, zero, digits),
        |b| {
            let digit = b.bin(BinOp::URem, magnitude, ten);
            let ascii = add_n(b, digit, i64::from(b'0'));
            b.store8(at, 7, ascii);
            b.bin_into(magnitude, BinOp::UDiv, magnitude, ten);
            b.add_imm(at, -1);
            b.add_imm(digits, -1);
        },
    );
    b.ret(Some(text));
    b.finish()
}

// 1 when `byte` is U+0020, U+0009, U+000A, or U+000D
fn is_space(b: &mut FnBuilder, byte: VReg) -> VReg {
    let checks: Vec<VReg> = b" \t\n\r"
        .iter()
        .copied()
        .map(|c| b.cmp_imm(CmpOp::Eq, byte, i64::from(c)))
        .collect();
    checks[1..]
        .iter()
        .fold(checks[0], |acc, &c| b.bin(BinOp::Or, acc, c))
}

// rt.trim(text) -> text
fn trim() -> LirFn {
    let mut b = FnBuilder::new("rt.trim", 1, None);
    let len = b.load(0, 0);
    let zero = b.konst(0);
    let start = var(&mut b, zero);
    b.while_(
        |b| {
            let go = b.cmp(CmpOp::Lt, start, len);
            b.if_(go, |b| {
                let byte = byte_at(b, 0, start);
                let space = is_space(b, byte);
                b.mov(go, space);
            });
            go
        },
        |b| b.add_imm(start, 1),
    );
    let end = var(&mut b, len);
    b.while_(
        |b| {
            let go = b.cmp(CmpOp::Lt, start, end);
            b.if_(go, |b| {
                let last = add_n(b, end, -1);
                let byte = byte_at(b, 0, last);
                let space = is_space(b, byte);
                b.mov(go, space);
            });
            go
        },
        |b| b.add_imm(end, -1),
    );
    let n = sub(&mut b, end, start);
    let out = b.call("rt.substr", &[0, start, n]);
    b.ret(Some(out));
    b.finish()
}

// rt.lower(text) -> text: bytes A-Z to a-z
fn lower() -> LirFn {
    let mut b = FnBuilder::new("rt.lower", 1, None);
    let len = b.load(0, 0);
    let out = b.call("rt.text_new", &[len]);
    for_each(&mut b, len, |b, i| {
        let byte = byte_at(b, 0, i);
        let c = var(b, byte);
        let a = b.konst(i64::from(b'A'));
        let offset = sub(b, c, a);
        let upper = b.cmp_imm(CmpOp::ULt, offset, 26);
        b.if_(upper, |b| b.add_imm(c, 32));
        let at = add(b, out, i);
        b.store8(at, 8, c);
    });
    b.ret(Some(out));
    b.finish()
}

// The separator matches `text` at byte `i`
fn sep_at(b: &mut FnBuilder, text: VReg, sep: VReg, sep_len: VReg, i: VReg) -> VReg {
    let at = add(b, text, i);
    let at = add_n(b, at, 8);
    let bytes = add_n(b, sep, 8);
    b.call("rt.bytes_eq", &[at, bytes, sep_len])
}

// Scans `text` for non-overlapping separators left to right, calling `found(i)` at each
fn each_sep(
    b: &mut FnBuilder,
    text_len: VReg,
    sep_len: VReg,
    mut found: impl FnMut(&mut FnBuilder, VReg),
) {
    let zero = b.konst(0);
    let i = var(b, zero);
    b.while_(
        |b| {
            let end = add(b, i, sep_len);
            b.cmp(CmpOp::Le, end, text_len)
        },
        |b| {
            let hit = sep_at(b, 0, 1, sep_len, i);
            b.if_else(
                hit,
                |b| {
                    found(b, i);
                    b.bin_into(i, BinOp::Add, i, sep_len);
                },
                |b| b.add_imm(i, 1),
            );
        },
    );
}

// rt.split(text, sep, report) -> List<Text>; an empty separator dies with `report` (L046)
fn split() -> LirFn {
    let mut b = FnBuilder::new("rt.split", 3, None);
    let sep_len = b.load(1, 0);
    let empty = b.cmp_imm(CmpOp::Eq, sep_len, 0);
    b.if_(empty, |b| b.call_void("rt.die", &[2]));
    let text_len = b.load(0, 0);
    let one = b.konst(1);
    let count = var(&mut b, one);
    each_sep(&mut b, text_len, sep_len, |b, _| b.add_imm(count, 1));
    let list = list_new(&mut b, count);
    let zero = b.konst(0);
    let k = var(&mut b, zero);
    let start = var(&mut b, zero);
    let piece = |b: &mut FnBuilder, end: VReg| {
        let n = sub(b, end, start);
        let text = b.call("rt.substr", &[0, start, n]);
        let at = elem_addr(b, list, k);
        b.store(at, 0, text);
        b.add_imm(k, 1);
    };
    each_sep(&mut b, text_len, sep_len, |b, i| {
        piece(b, i);
        let next = add(b, i, sep_len);
        b.mov(start, next);
    });
    piece(&mut b, text_len);
    b.ret(Some(list));
    b.finish()
}

// rt.contains(text, part) -> 0/1
fn contains() -> LirFn {
    let mut b = FnBuilder::new("rt.contains", 2, None);
    let text_len = b.load(0, 0);
    let part_len = b.load(1, 0);
    let last = sub(&mut b, text_len, part_len);
    let zero = b.konst(0);
    let i = var(&mut b, zero);
    b.while_(
        |b| b.cmp(CmpOp::Le, i, last),
        |b| {
            let hit = sep_at(b, 0, 1, part_len, i);
            b.if_(hit, |b| {
                let one = b.konst(1);
                b.ret(Some(one));
            });
            b.add_imm(i, 1);
        },
    );
    b.ret(Some(zero));
    b.finish()
}

// `part` matches `text` at byte `at(text_len - part_len)`, if it is no longer than `text`
fn matches_at(name: &str, at: impl FnOnce(&mut FnBuilder, VReg) -> VReg) -> LirFn {
    let mut b = FnBuilder::new(name, 2, None);
    let text_len = b.load(0, 0);
    let part_len = b.load(1, 0);
    let longer = b.cmp(CmpOp::Lt, text_len, part_len);
    b.if_(longer, |b| {
        let zero = b.konst(0);
        b.ret(Some(zero));
    });
    let rest = sub(&mut b, text_len, part_len);
    let i = at(&mut b, rest);
    let equal = sep_at(&mut b, 0, 1, part_len, i);
    b.ret(Some(equal));
    b.finish()
}

// rt.starts_with(text, prefix) -> 0/1
fn starts_with() -> LirFn {
    matches_at("rt.starts_with", |b, _| b.konst(0))
}

// rt.ends_with(text, suffix) -> 0/1
fn ends_with() -> LirFn {
    matches_at("rt.ends_with", |_, rest| rest)
}

// rt.replace(text, old, new, report) -> text; an empty `old` dies with `report` (L046)
fn replace() -> LirFn {
    let mut b = FnBuilder::new("rt.replace", 4, None);
    let old_len = b.load(1, 0);
    let empty = b.cmp_imm(CmpOp::Eq, old_len, 0);
    b.if_(empty, |b| b.call_void("rt.die", &[3]));
    let text_len = b.load(0, 0);
    let new_len = b.load(2, 0);
    let growth = sub(&mut b, new_len, old_len);
    let total = var(&mut b, text_len);
    each_sep(&mut b, text_len, old_len, |b, _| {
        b.bin_into(total, BinOp::Add, total, growth);
        // The product of two lengths can pass `INT_MAX`; one step cannot wrap past 0
        let wrapped = b.cmp_imm(CmpOp::Lt, total, 0);
        b.if_(wrapped, |b| {
            let oom = b.addr(OOM);
            b.call_void("rt.die", &[oom]);
        });
    });
    let out = b.call("rt.text_new", &[total]);
    let start = add_n(&mut b, out, 8);
    let to = var(&mut b, start);
    let zero = b.konst(0);
    let from = var(&mut b, zero);
    // text[from..end]
    let keep = |b: &mut FnBuilder, end: VReg| {
        let n = sub(b, end, from);
        let at = add(b, 0, from);
        let at = add_n(b, at, 8);
        b.call_void("rt.copy", &[to, at, n]);
        b.bin_into(to, BinOp::Add, to, n);
    };
    each_sep(&mut b, text_len, old_len, |b, i| {
        keep(b, i);
        let new = add_n(b, 2, 8);
        b.call_void("rt.copy", &[to, new, new_len]);
        b.bin_into(to, BinOp::Add, to, new_len);
        let next = add(b, i, old_len);
        b.mov(from, next);
    });
    keep(&mut b, text_len);
    b.ret(Some(out));
    b.finish()
}

// A list of `count` elements, which are left to the caller
fn list_new(b: &mut FnBuilder, count: VReg) -> VReg {
    let three = b.konst(3);
    let words = b.bin(BinOp::Shl, count, three);
    let size = add_n(b, words, 8);
    let list = b.call("rt.alloc", &[size]);
    b.store(list, 0, count);
    list
}

// rt.chars(text) -> List<Text>, one for each scalar. A `Text` is valid UTF-8, so a lead byte
// gives the length of its sequence.
fn chars() -> LirFn {
    let mut b = FnBuilder::new("rt.chars", 1, None);
    let len = b.load(0, 0);
    let zero = b.konst(0);
    let count = var(&mut b, zero);
    for_each(&mut b, len, |b, i| {
        let byte = byte_at(b, 0, i);
        let mask = b.konst(0xc0);
        let high = b.bin(BinOp::And, byte, mask);
        let lead = b.cmp_imm(CmpOp::Ne, high, 0x80);
        b.bin_into(count, BinOp::Add, count, lead);
    });
    let list = list_new(&mut b, count);
    let start = var(&mut b, zero);
    for_each(&mut b, count, |b, k| {
        let lead = byte_at(b, 0, start);
        let one = b.konst(1);
        let width = var(b, one);
        for least in [0xc0, 0xe0, 0xf0] {
            let longer = b.cmp_imm(CmpOp::Ge, lead, least);
            b.bin_into(width, BinOp::Add, width, longer);
        }
        let text = b.call("rt.substr", &[0, start, width]);
        let at = elem_addr(b, list, k);
        b.store(at, 0, text);
        b.bin_into(start, BinOp::Add, start, width);
    });
    b.ret(Some(list));
    b.finish()
}

// rt.bytes(text) -> List<Int in 0 through 255>
fn bytes() -> LirFn {
    let mut b = FnBuilder::new("rt.bytes", 1, None);
    let len = b.load(0, 0);
    let list = list_new(&mut b, len);
    for_each(&mut b, len, |b, i| {
        let byte = byte_at(b, 0, i);
        let at = elem_addr(b, list, i);
        b.store(at, 0, byte);
    });
    b.ret(Some(list));
    b.finish()
}

// Debug `rt.join(left, right) -> list`: both element runs copied
fn join() -> LirFn {
    let mut b = FnBuilder::new("rt.join", 2, None);
    let n = b.load(0, 0);
    let m = b.load(1, 0);
    let total = add(&mut b, n, m);
    let three = b.konst(3);
    let left_bytes = b.bin(BinOp::Shl, n, three);
    let right_bytes = b.bin(BinOp::Shl, m, three);
    let words = b.bin(BinOp::Shl, total, three);
    let size = add_n(&mut b, words, 8);
    let list = b.call("rt.alloc", &[size]);
    b.store(list, 0, total);
    let to = add_n(&mut b, list, 8);
    let from = add_n(&mut b, 0, 8);
    b.call_void("rt.copy", &[to, from, left_bytes]);
    let to = add(&mut b, to, left_bytes);
    let from = add_n(&mut b, 1, 8);
    b.call_void("rt.copy", &[to, from, right_bytes]);
    b.ret(Some(list));
    b.finish()
}

// Release `rt.join(left, right) -> list`, taking over `left`. With no other owner and room for
// `right`, `left` grows in place: appending is amortized O(1). Else the runs are copied, and
// `left`'s references move when this was its only owner. `heap` is whether elements are
// counted. For `join(xs, xs)` the caller holds `right` too, so `left` has two owners.
// When `one`, it is `rt.append(list, item) -> list`, whose second argument is one element.
fn counted_join(name: &str, heap: bool, one: bool) -> LirFn {
    let mut b = FnBuilder::new(name, 2, None);
    let n = b.load(0, 0);
    let m = if one { b.konst(1) } else { b.load(1, 0) };
    let total = add(&mut b, n, m);
    let three = b.konst(3);
    let words = b.bin(BinOp::Shl, total, three);
    let bytes = add_n(&mut b, words, 8);
    let share = |b: &mut FnBuilder, list: VReg, count: VReg| {
        if heap {
            for_each(b, count, |b, i| {
                let at = elem_addr(b, list, i);
                let elem = b.load(at, 0);
                b.call_void("rt.inc", &[elem]);
            });
        }
    };
    let append = |b: &mut FnBuilder, list: VReg| {
        if one {
            share_elem(b, heap, list, n, 1);
        } else {
            share(b, 1, m);
            let to = elem_addr(b, list, n);
            let from = add_n(b, 1, 8);
            let right_bytes = b.bin(BinOp::Shl, m, three);
            b.call_void("rt.copy", &[to, from, right_bytes]);
        }
        b.store(list, 0, total);
    };
    let count = b.load(0, COUNT);
    let unique = b.cmp_imm(CmpOp::Eq, count, 1);
    b.if_(unique, |b| {
        let size = b.load(0, SIZE);
        let room = add_n(b, size, -HEADER);
        let fits = b.cmp(CmpOp::Le, bytes, room);
        b.if_(fits, |b| {
            append(b, 0);
            b.ret(Some(0));
        });
    });
    let list = b.call("rt.alloc", &[bytes]);
    let to = add_n(&mut b, list, 8);
    let from = add_n(&mut b, 0, 8);
    let left_bytes = b.bin(BinOp::Shl, n, three);
    b.call_void("rt.copy", &[to, from, left_bytes]);
    append(&mut b, list);
    b.if_else(
        unique,
        |b| b.call_void("rt.free", &[0]),
        |b| {
            share(b, 0, n);
            // Never the last owner here
            dec(b, 0, |_| {});
        },
    );
    b.ret(Some(list));
    b.finish()
}

// rt.ok(v) / rt.err(v) -> Result
fn result(name: &str, tag: i64) -> LirFn {
    let mut b = FnBuilder::new(name, 1, None);
    let size = b.konst(16);
    let block = b.call("rt.alloc", &[size]);
    let tag = b.konst(tag);
    b.store(block, 0, tag);
    b.store(block, 8, 0);
    b.ret(Some(block));
    b.finish()
}

fn ret_err(b: &mut FnBuilder, variant: &str) {
    let payload = b.addr(variant);
    let err = b.call("rt.err", &[payload]);
    b.ret(Some(err));
}

// rt.list_index(list, i) -> Ok(elem) or Err(OutOfRange). `heap` is whether the list and the
// result now share a counted element.
fn list_index(name: &str, heap: bool) -> LirFn {
    let mut b = FnBuilder::new(name, 2, None);
    let len = b.load(0, 0);
    let inside = b.cmp(CmpOp::ULt, 1, len);
    b.if_(inside, |b| {
        let at = elem_addr(b, 0, 1);
        let elem = b.load(at, 0);
        if heap {
            b.call_void("rt.inc", &[elem]);
        }
        let ok = b.call("rt.ok", &[elem]);
        b.ret(Some(ok));
    });
    ret_err(&mut b, OUT_OF_RANGE);
    b.finish()
}

// list.elems[i] = elem, which `heap` says is counted
fn share_elem(b: &mut FnBuilder, heap: bool, list: VReg, i: VReg, elem: VReg) {
    if heap {
        b.call_void("rt.inc", &[elem]);
    }
    let at = elem_addr(b, list, i);
    b.store(at, 0, elem);
}

// The first `count` elements of `to` from the ones at `from`
fn share_elems(b: &mut FnBuilder, heap: bool, to: VReg, from: VReg, count: VReg) {
    let three = b.konst(3);
    let bytes = b.bin(BinOp::Shl, count, three);
    let start = add_n(b, to, 8);
    b.call_void("rt.copy", &[start, from, bytes]);
    if heap {
        for_each(b, count, |b, i| {
            let at = elem_addr(b, to, i);
            let elem = b.load(at, 0);
            b.call_void("rt.inc", &[elem]);
        });
    }
}

fn ret_ok(b: &mut FnBuilder, value: VReg) {
    let ok = b.call("rt.ok", &[value]);
    b.ret(Some(ok));
}

// rt.slice(list, low, high) -> Ok(list) or Err(OutOfRange) unless 0 <= low <= high <= length.
// `heap` is whether the elements are counted, here and in the routines below.
fn slice(name: &str, heap: bool) -> LirFn {
    let mut b = FnBuilder::new(name, 3, None);
    let len = b.load(0, 0);
    // Unsigned, so a negative bound is past every length
    let past = b.cmp(CmpOp::ULt, len, 2);
    let crossed = b.cmp(CmpOp::ULt, 2, 1);
    let outside = b.bin(BinOp::Or, past, crossed);
    b.if_(outside, |b| ret_err(b, OUT_OF_RANGE));
    let count = sub(&mut b, 2, 1);
    let list = list_new(&mut b, count);
    let from = elem_addr(&mut b, 0, 1);
    share_elems(&mut b, heap, list, from, count);
    ret_ok(&mut b, list);
    b.finish()
}

// rt.reverse(list) -> list
fn reverse(name: &str, heap: bool) -> LirFn {
    let mut b = FnBuilder::new(name, 1, None);
    let len = b.load(0, 0);
    let list = list_new(&mut b, len);
    let top = add_n(&mut b, len, -1);
    for_each(&mut b, len, |b, i| {
        let at = elem_addr(b, 0, i);
        let elem = b.load(at, 0);
        let to = sub(b, top, i);
        share_elem(b, heap, list, to, elem);
    });
    b.ret(Some(list));
    b.finish()
}

// Debug `rt.append(list, item) -> list`
fn append() -> LirFn {
    let mut b = FnBuilder::new("rt.append", 2, None);
    let len = b.load(0, 0);
    let count = add_n(&mut b, len, 1);
    let list = b.call("rt.grow", &[0, count]);
    b.store(list, 0, count);
    share_elem(&mut b, false, list, len, 1);
    b.ret(Some(list));
    b.finish()
}

// Debug `rt.grow(list, capacity) -> list`: a copy with room for `capacity` elements in all
fn grow() -> LirFn {
    let mut b = FnBuilder::new("rt.grow", 2, None);
    let len = b.load(0, 0);
    let list = list_new(&mut b, 1);
    b.store(list, 0, len);
    let from = add_n(&mut b, 0, 8);
    share_elems(&mut b, false, list, from, len);
    b.ret(Some(list));
    b.finish()
}

// Release `rt.own(list) -> list`, taking over `list`: itself when that was its only owner, else
// a copy, which the caller may write to
fn own(name: &str, heap: bool) -> LirFn {
    let mut b = FnBuilder::new(name, 1, None);
    let count = b.load(0, COUNT);
    let unique = b.cmp_imm(CmpOp::Eq, count, 1);
    b.if_(unique, |b| b.ret(Some(0)));
    let len = b.load(0, 0);
    let list = list_new(&mut b, len);
    let from = add_n(&mut b, 0, 8);
    share_elems(&mut b, heap, list, from, len);
    // Never the last owner here
    dec(&mut b, 0, |_| {});
    b.ret(Some(list));
    b.finish()
}

// Release `rt.swap(list, i, item) -> elem`: writes to a list that `rt.own` returned. The list
// takes over `item`, and the caller what was there.
fn swap() -> LirFn {
    let mut b = FnBuilder::new("rt.swap", 3, None);
    let at = elem_addr(&mut b, 0, 1);
    let replaced = b.load(at, 0);
    b.store(at, 0, 2);
    b.ret(Some(replaced));
    b.finish()
}

// rt.put(list, i, item) -> Ok(list) or Err(OutOfRange)
fn put(name: &str, heap: bool) -> LirFn {
    let mut b = FnBuilder::new(name, 3, None);
    let len = b.load(0, 0);
    let inside = b.cmp(CmpOp::ULt, 1, len);
    b.if_(inside, |b| {
        let list = list_new(b, len);
        let from = add_n(b, 0, 8);
        share_elems(b, heap, list, from, len);
        if heap {
            // `list` holds the element too, so this is not its last owner
            let at = elem_addr(b, list, 1);
            let replaced = b.load(at, 0);
            dec(b, replaced, |_| {});
        }
        share_elem(b, heap, list, 1, 2);
        ret_ok(b, list);
    });
    ret_err(&mut b, OUT_OF_RANGE);
    b.finish()
}

// rt.repeat(item, count) -> list
fn repeat(name: &str, heap: bool) -> LirFn {
    let mut b = FnBuilder::new(name, 2, None);
    // Past the address space, and the size in bytes could wrap
    let most = b.konst(1 << 48);
    let huge = b.cmp(CmpOp::ULt, most, 1);
    b.if_(huge, |b| {
        let oom = b.addr(OOM);
        b.call_void("rt.die", &[oom]);
    });
    let list = list_new(&mut b, 1);
    for_each(&mut b, 1, |b, i| share_elem(b, heap, list, i, 0));
    b.ret(Some(list));
    b.finish()
}

// rt.int_in_int(n, lo, hi) -> Ok(n) or Err(OutOfRange)
fn int_in_int() -> LirFn {
    let mut b = FnBuilder::new("rt.int_in_int", 3, None);
    let above = b.cmp(CmpOp::Le, 1, 0);
    let below = b.cmp(CmpOp::Le, 0, 2);
    let inside = b.bin(BinOp::And, above, below);
    b.if_(inside, |b| {
        let ok = b.call("rt.ok", &[0]);
        b.ret(Some(ok));
    });
    ret_err(&mut b, OUT_OF_RANGE);
    b.finish()
}

// rt.int_in_text(text, lo, hi) -> Result: an optional `-` and one or more digits, else
// Err(NotAnInteger); a value outside `Int` or `lo..=hi` is Err(OutOfRange). The magnitude is
// accumulated unsigned against the limit for the sign, so INT_MIN parses.
fn int_in_text() -> LirFn {
    let mut b = FnBuilder::new("rt.int_in_text", 3, None);
    let len = b.load(0, 0);
    let zero = b.konst(0);
    let i = var(&mut b, zero);
    let negative = var(&mut b, zero);
    let nonempty = b.cmp(CmpOp::Lt, zero, len);
    b.if_(nonempty, |b| {
        let first = b.load8(0, 8);
        let minus = b.cmp_imm(CmpOp::Eq, first, i64::from(b'-'));
        b.if_(minus, |b| {
            set_const(b, negative, 1);
            set_const(b, i, 1);
        });
    });
    let no_digits = b.cmp(CmpOp::Eq, i, len);
    b.if_(no_digits, |b| ret_err(b, NOT_AN_INTEGER));
    let int_max = b.konst(i64::MAX);
    let limit = var(&mut b, int_max);
    b.if_(negative, |b| set_const(b, limit, i64::MIN));
    let magnitude = var(&mut b, zero);
    let over = var(&mut b, zero);
    let ten = b.konst(10);
    b.while_(
        |b| b.cmp(CmpOp::Lt, i, len),
        |b| {
            let byte = byte_at(b, 0, i);
            let ascii_zero = b.konst(i64::from(b'0'));
            let digit = sub(b, byte, ascii_zero);
            let is_digit = b.cmp(CmpOp::ULt, digit, ten);
            b.if_else(
                is_digit,
                |b| {
                    let room = sub(b, limit, digit);
                    let room = b.bin(BinOp::UDiv, room, ten);
                    let too_big = b.cmp(CmpOp::ULt, room, magnitude);
                    b.if_else(
                        too_big,
                        |b| set_const(b, over, 1),
                        |b| {
                            b.bin_into(magnitude, BinOp::Mul, magnitude, ten);
                            b.bin_into(magnitude, BinOp::Add, magnitude, digit);
                        },
                    );
                },
                |b| ret_err(b, NOT_AN_INTEGER),
            );
            b.add_imm(i, 1);
        },
    );
    b.if_(over, |b| ret_err(b, OUT_OF_RANGE));
    b.if_(negative, |b| {
        b.bin_into(magnitude, BinOp::Sub, zero, magnitude);
    });
    let result = b.call("rt.int_in_int", &[magnitude, 1, 2]);
    b.ret(Some(result));
    b.finish()
}

// rt.percent(part, of, round) -> Cents: round-half-up `part * of / 100` without a wide
// intermediate. With `of = 100a + b`: q = part*a + (part*b)/100, r = (part*b) % 100, and
// q + 1 when r >= 50. `round` is ignored: `Rounding` has the one variant `half_up`.
fn percent() -> LirFn {
    let mut b = FnBuilder::new("rt.percent", 3, None);
    let hundred = b.konst(100);
    let a = b.bin(BinOp::UDiv, 1, hundred);
    let rem = b.bin(BinOp::URem, 1, hundred);
    let whole = b.bin(BinOp::Mul, 0, a);
    let partial = b.bin(BinOp::Mul, 0, rem);
    let carry = b.bin(BinOp::UDiv, partial, hundred);
    let q = add(&mut b, whole, carry);
    let r = b.bin(BinOp::URem, partial, hundred);
    let up = b.cmp_imm(CmpOp::Ge, r, 50);
    b.if_(up, |b| b.add_imm(q, 1));
    b.ret(Some(q));
    b.finish()
}

// Sets `dst` to `then_value` when `cond`, else leaves it
fn set_if(b: &mut FnBuilder, cond: VReg, dst: VReg, then_value: i64) {
    b.if_(cond, |b| set_const(b, dst, then_value));
}

// For a non-ASCII lead byte: the sequence width (0 when the byte cannot start one) and the
// allowed range of the second byte (Unicode Table 3-7)
fn utf8_lead(b: &mut FnBuilder, lead: VReg) -> (VReg, VReg, VReg) {
    let zero = b.konst(0);
    let width = var(b, zero);
    let lo = b.konst(0x80);
    let lo = var(b, lo);
    let hi = b.konst(0xbf);
    let hi = var(b, hi);
    for (op, byte, dst, value) in [
        (CmpOp::Ge, 0xc2, width, 2),
        (CmpOp::Ge, 0xe0, width, 3),
        (CmpOp::Eq, 0xe0, lo, 0xa0),
        (CmpOp::Eq, 0xed, hi, 0x9f),
        (CmpOp::Ge, 0xf0, width, 4),
        (CmpOp::Eq, 0xf0, lo, 0x90),
        (CmpOp::Eq, 0xf4, hi, 0x8f),
        (CmpOp::Ge, 0xf5, width, 0),
    ] {
        let c = b.cmp_imm(op, lead, byte);
        set_if(b, c, dst, value);
    }
    (width, lo, hi)
}

// rt.cstr_to_text(ptr) -> text: a NUL-terminated C string copied as UTF-8, each invalid
// sequence (maximal subpart) replaced by U+FFFD, the rule of Rust's `from_utf8_lossy`.
fn cstr_to_text() -> LirFn {
    let mut b = FnBuilder::new("rt.cstr_to_text", 1, None);
    let zero = b.konst(0);
    let len = var(&mut b, zero);
    b.while_(
        |b| {
            let at = add(b, 0, len);
            let byte = b.load8(at, 0);
            b.cmp_imm(CmpOp::Ne, byte, 0)
        },
        |b| b.add_imm(len, 1),
    );
    // every invalid byte can become three
    let three = b.konst(3);
    let room = b.bin(BinOp::Mul, len, three);
    let text = b.call("rt.text_new", &[room]);
    let out = var(&mut b, zero);
    let i = var(&mut b, zero);
    let emit = |b: &mut FnBuilder, byte: VReg| {
        let at = add(b, text, out);
        b.store8(at, 8, byte);
        b.add_imm(out, 1);
    };
    let replace = |b: &mut FnBuilder, consumed: VReg| {
        for byte in [0xef, 0xbf, 0xbd] {
            let k = b.konst(byte);
            emit(b, k);
        }
        b.bin_into(i, BinOp::Add, i, consumed);
    };
    b.while_(
        |b| b.cmp(CmpOp::Lt, i, len),
        |b| {
            let at = add(b, 0, i);
            let lead = b.load8(at, 0);
            let ascii = b.cmp_imm(CmpOp::Lt, lead, 0x80);
            b.if_else(
                ascii,
                |b| {
                    emit(b, lead);
                    b.add_imm(i, 1);
                },
                |b| {
                    let (width, lo, hi) = utf8_lead(b, lead);
                    let one = b.konst(1);
                    let invalid_lead = b.cmp_imm(CmpOp::Eq, width, 0);
                    b.if_else(
                        invalid_lead,
                        |b| replace(b, one),
                        |b| {
                            let second = b.load8(at, 1);
                            let low = b.cmp(CmpOp::Lt, second, lo);
                            let high = b.cmp(CmpOp::Lt, hi, second);
                            let bad = b.bin(BinOp::Or, low, high);
                            b.if_else(
                                bad,
                                |b| replace(b, one),
                                |b| {
                                    let two = b.konst(2);
                                    let k = var(b, two);
                                    let ok = var(b, one);
                                    b.while_(
                                        |b| {
                                            let go = b.cmp(CmpOp::Lt, k, width);
                                            b.bin(BinOp::And, go, ok)
                                        },
                                        |b| {
                                            let next = add(b, at, k);
                                            let byte = b.load8(next, 0);
                                            let low = b.konst(0x80);
                                            let offset = sub(b, byte, low);
                                            let cont = b.cmp_imm(CmpOp::ULt, offset, 0x40);
                                            b.if_else(
                                                cont,
                                                |b| b.add_imm(k, 1),
                                                |b| set_const(b, ok, 0),
                                            );
                                        },
                                    );
                                    b.if_else(
                                        ok,
                                        |b| {
                                            let to = add(b, text, out);
                                            let to = add_n(b, to, 8);
                                            b.call_void("rt.copy", &[to, at, width]);
                                            b.bin_into(out, BinOp::Add, out, width);
                                            b.bin_into(i, BinOp::Add, i, width);
                                        },
                                        |b| replace(b, k),
                                    );
                                },
                            );
                        },
                    );
                },
            );
        },
    );
    b.store(text, 0, out);
    b.ret(Some(text));
    b.finish()
}

// rt.ncpu() -> n: CPUs in the affinity mask, at least 1
fn ncpu(counted: bool) -> LirFn {
    let mut b = FnBuilder::new("rt.ncpu", 0, None);
    let size = b.konst(128);
    let mask = b.call("rt.alloc", &[size]);
    let bytes = b.call("rt.sys_getaffinity", &[mask]);
    let zero = b.konst(0);
    let count = var(&mut b, zero);
    let got = b.cmp(CmpOp::Lt, zero, bytes);
    b.if_(got, |b| {
        for_each(b, bytes, |b, i| {
            let at = add(b, mask, i);
            let byte = b.load8(at, 0);
            let bits = var(b, byte);
            let one = b.konst(1);
            b.while_(
                |b| b.cmp(CmpOp::Ne, bits, zero),
                |b| {
                    let low = b.bin(BinOp::And, bits, one);
                    b.bin_into(count, BinOp::Add, count, low);
                    b.bin_into(bits, BinOp::Shr, bits, one);
                },
            );
        });
    });
    let none = b.cmp(CmpOp::Eq, count, zero);
    set_if(&mut b, none, count, 1);
    if counted {
        b.call_void("rt.free", &[mask]);
    }
    b.ret(Some(count));
    b.finish()
}

// rt.process() -> Process from the initial stack (`argc`, `argv...`) that rt0 saved
fn process() -> LirFn {
    let mut b = FnBuilder::new("rt.process", 0, None);
    let slot = b.addr("rt.argp");
    let initial_sp = b.load(slot, 0);
    let argc = b.load(initial_sp, 0);
    let zero = b.konst(0);
    let program = b.fresh();
    let nargs = var(&mut b, zero);
    let has_program = b.cmp(CmpOp::Lt, zero, argc);
    b.if_else(
        has_program,
        |b| {
            let argv0 = b.load(initial_sp, 8);
            let text = b.call("rt.cstr_to_text", &[argv0]);
            b.mov(program, text);
            let rest = add_n(b, argc, -1);
            b.mov(nargs, rest);
        },
        |b| {
            let empty = b.call("rt.text_new", &[zero]);
            b.mov(program, empty);
        },
    );
    let three = b.konst(3);
    let words = b.bin(BinOp::Shl, nargs, three);
    let size = add_n(&mut b, words, 8);
    let list = b.call("rt.alloc", &[size]);
    b.store(list, 0, nargs);
    // argv[i + 1] is at initial_sp + 16 + 8i, the offset of list element i plus 8
    let argv1 = add_n(&mut b, initial_sp, 8);
    for_each(&mut b, nargs, |b, i| {
        let from = elem_addr(b, argv1, i);
        let arg = b.load(from, 0);
        let text = b.call("rt.cstr_to_text", &[arg]);
        let to = elem_addr(b, list, i);
        b.store(to, 0, text);
    });
    let os = b.addr("rt.os");
    let arch = b.addr("rt.arch");
    let pid = b.call("rt.sys_getpid", &[]);
    let tid = b.call("rt.sys_gettid", &[]);
    let name = b.addr("rt.main_name");
    let size = b.konst(16);
    let thread = b.call("rt.alloc", &[size]);
    b.store(thread, 0, tid);
    b.store(thread, 8, name);
    let parallelism = b.call("rt.ncpu", &[]);
    let size = b.konst(56);
    let process = b.call("rt.alloc", &[size]);
    for (i, field) in [program, list, os, arch, pid, thread, parallelism]
        .into_iter()
        .enumerate()
    {
        b.store(process, i32::try_from(8 * i).unwrap_or(0), field);
    }
    b.ret(Some(process));
    b.finish()
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;

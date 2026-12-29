//! The routines behind `stdio`, runtime `fs`, and host adapters (docs/runtime-resources.md). Only a
//! program that uses one, whose [`LirProgram::host`](crate::build::lir::LirProgram) is set, links
//! them, their data, and the shims they call: `rt.sys_read(fd, ptr, len) -> n`,
//! `rt.sys_open(path, flags, mode) -> fd`, `rt.sys_close(fd)`, and `rt.sys_ignore_sigpipe()`. With
//! these, `rt.sys_write` too returns a negative error number on failure.

use super::{
    BinOp, CmpOp, EINTR, END_OF_INPUT, FnBuilder, LirFn, Profile, RoData, VReg, add, add_n,
    at_once, map, set_const, sub, text_block, utf8_lead, var,
};

/// The stdin buffer, the offsets in it of the first byte not yet read and of the end, and
/// whether stdin has ended. Then the last block of [`host_scratch`].
pub const BSS: [&str; 5] = [BUFFER, POSITION, FILLED, ENDED, SCRATCH];
const BUFFER: &str = "rt.stdin_buffer";
const POSITION: &str = "rt.stdin_position";
const FILLED: &str = "rt.stdin_filled";
const ENDED: &str = "rt.stdin_ended";
const SCRATCH: &str = "rt.host_blocks";
const BUFFER_SIZE: i64 = 64 << 10;

const STDIN_NAME: &str = "rt.stdin_name";
const STDOUT_NAME: &str = "rt.stdout_name";
const DEV_NULL: &str = "rt.dev_null";
/// The same on every target.
const O_RDWR: i64 = 2;

/// More elements or bytes than any address space holds. As an unsigned number, a negative length
/// is longer too.
const MAX_LEN: i64 = 1 << 48;

/// The mode of a new file, before the umask.
const CREATE_MODE: i64 = 0o666;
/// What a file's text first has room for: with its header, the largest pooled block.
const FILE_ROOM: i64 = 4096 - 24;

/// A target's `open` flags to read a file, and to create or truncate one and write it.
pub struct OpenFlags {
    pub read: i64,
    pub write: i64,
}

const STDIN: i64 = 0;
const STDOUT: i64 = 1;
const STDERR: i64 = 2;

const EPERM: i64 = 1;
const ENOENT: i64 = 2;
const EACCES: i64 = 13;

/// The tags of `IoError`.
const PATH_NOT_FOUND: i64 = 0;
const ACCESS_DENIED: i64 = 1;
const NOT_UTF8: i64 = 2;
const IO_FAILED: i64 = 3;

/// The routines for `profile` on the target of `flags`, in layout order.
#[must_use]
pub fn functions(profile: Profile, flags: &OpenFlags) -> Vec<LirFn> {
    let counted = profile == Profile::Release;
    vec![
        host_init(),
        stdin_fill(),
        stdin_text(counted),
        stdin_line(counted),
        stdin_all(counted),
        stdout_write(),
        open(counted),
        file_text(counted),
        fs_read(counted, flags.read),
        fs_write(counted, flags.write),
        utf8_valid(),
        io_error(),
        host_scratch(),
        host_scratch_free(counted),
        host_text(),
    ]
}

/// The read-only data the routines use.
#[must_use]
pub fn rodata() -> Vec<RoData> {
    vec![
        text_block(STDIN_NAME, "stdin"),
        text_block(STDOUT_NAME, "stdout"),
        RoData {
            name: DEV_NULL.to_owned(),
            bytes: b"/dev/null\0".to_vec(),
        },
    ]
}

// rt.host_init(): before `main`, ignore SIGPIPE, so that a write to a closed pipe is an error, and
// open /dev/null on each of descriptors 0 to 2 that is closed, so that no file takes its place
fn host_init() -> LirFn {
    let mut b = FnBuilder::new("rt.host_init", 0, None);
    b.call_void("rt.sys_ignore_sigpipe", &[]);
    let path = b.addr(DEV_NULL);
    let flags = b.konst(O_RDWR);
    let mode = b.konst(0);
    let first = b.konst(STDIN);
    let fd = var(&mut b, first);
    let last = b.konst(STDERR + 1);
    // Unsigned, so a failure ends the loop too
    b.while_(
        |b| b.cmp(CmpOp::ULt, fd, last),
        |b| {
            let opened = b.call("rt.sys_open", &[path, flags, mode]);
            b.mov(fd, opened);
        },
    );
    let extra = b.cmp(CmpOp::Le, last, fd);
    b.if_(extra, |b| b.call_void("rt.sys_close", &[fd]));
    b.ret(None);
    b.finish()
}

// rt.stdin_fill() -> how many bytes the buffer holds that are not yet read, after a read when
// there were none; 0 at the end of input, or -errno
fn stdin_fill() -> LirFn {
    let mut b = FnBuilder::new("rt.stdin_fill", 0, None);
    let (position_sym, filled_sym) = (b.addr(POSITION), b.addr(FILLED));
    let position = b.load(position_sym, 0);
    let filled = b.load(filled_sym, 0);
    let unread = sub(&mut b, filled, position);
    b.if_(unread, |b| b.ret(Some(unread)));
    let zero = b.konst(0);
    let ended_sym = b.addr(ENDED);
    let ended = b.load(ended_sym, 0);
    b.if_(ended, |b| b.ret(Some(zero)));
    let buffer_sym = b.addr(BUFFER);
    let loaded = b.load(buffer_sym, 0);
    let buffer = var(&mut b, loaded);
    let size = b.konst(BUFFER_SIZE);
    let unmapped = b.cmp(CmpOp::Eq, buffer, zero);
    b.if_(unmapped, |b| {
        let base = map(b, size);
        b.store(buffer_sym, 0, base);
        b.mov(buffer, base);
    });
    let fd = b.konst(STDIN);
    let n = read(&mut b, fd, buffer, size);
    let some = b.cmp(CmpOp::Lt, zero, n);
    b.if_(some, |b| {
        b.store(position_sym, 0, zero);
        b.store(filled_sym, 0, n);
    });
    let end = b.cmp(CmpOp::Eq, n, zero);
    b.if_(end, |b| {
        let one = b.konst(1);
        b.store(ended_sym, 0, one);
    });
    b.ret(Some(n));
    b.finish()
}

// rt.stdin_text(line) -> text: when `line`, the bytes up to the next "\n", which is consumed too,
// else all that is left. 0 at the end of input, or -errno. Its bytes may not be UTF-8.
fn stdin_text(counted: bool) -> LirFn {
    let mut b = FnBuilder::new("rt.stdin_text", 1, None);
    let line = 0;
    let zero = b.konst(0);
    let one = b.konst(1);
    let text = var(&mut b, zero);
    let len = var(&mut b, zero);
    let none = b.konst(-1);
    // The bytes `text` has room for
    let room = var(&mut b, none);
    let more = var(&mut b, one);
    let free = |b: &mut FnBuilder| {
        if counted {
            b.if_(text, |b| b.call_void("rt.free", &[text]));
        }
    };
    b.while_(
        |_| more,
        |b| {
            let n = b.call("rt.stdin_fill", &[]);
            let failed = b.cmp(CmpOp::Lt, n, zero);
            b.if_(failed, |b| {
                free(b);
                b.ret(Some(n));
            });
            b.if_else(
                n,
                |b| {
                    let (buffer, position_sym) = (b.addr(BUFFER), b.addr(POSITION));
                    let buffer = b.load(buffer, 0);
                    let position = b.load(position_sym, 0);
                    let from = add(b, buffer, position);
                    let taken = var(b, n);
                    b.if_(line, |b| {
                        b.mov(taken, zero);
                        b.while_(
                            |b| {
                                let go = b.cmp(CmpOp::Lt, taken, n);
                                b.if_(go, |b| {
                                    let at = add(b, from, taken);
                                    let byte = b.load8(at, 0);
                                    let other = b.cmp_imm(CmpOp::Ne, byte, i64::from(b'\n'));
                                    b.mov(go, other);
                                });
                                go
                            },
                            |b| b.add_imm(taken, 1),
                        );
                    });
                    let need = add(b, len, taken);
                    let full = b.cmp(CmpOp::Lt, room, need);
                    b.if_(full, |b| {
                        // Doubled, so that a long text is copied O(1) times per byte
                        b.bin_into(room, BinOp::Add, room, room);
                        let short = b.cmp(CmpOp::Lt, room, need);
                        b.if_(short, |b| b.mov(room, need));
                        let wider = b.call("rt.text_new", &[room]);
                        b.if_(text, |b| {
                            let to = add_n(b, wider, 8);
                            let from = add_n(b, text, 8);
                            b.call_void("rt.copy", &[to, from, len]);
                        });
                        free(b);
                        b.mov(text, wider);
                    });
                    let to = add(b, text, len);
                    let to = add_n(b, to, 8);
                    b.call_void("rt.copy", &[to, from, taken]);
                    b.mov(len, need);
                    let newline = b.cmp(CmpOp::Lt, taken, n);
                    let position = add(b, position, taken);
                    let position = add(b, position, newline);
                    b.store(position_sym, 0, position);
                    b.if_(newline, |b| b.mov(more, zero));
                },
                |b| b.mov(more, zero),
            );
        },
    );
    b.if_(text, |b| b.store(text, 0, len));
    b.ret(Some(text));
    b.finish()
}

// What `rt.sys_read` returns, after a retry for each EINTR
fn read(b: &mut FnBuilder, fd: VReg, to: VReg, size: VReg) -> VReg {
    let interrupted = b.konst(EINTR);
    let n = var(b, interrupted);
    b.while_(
        |b| b.cmp_imm(CmpOp::Eq, n, EINTR),
        |b| {
            let read = b.call("rt.sys_read", &[fd, to, size]);
            b.mov(n, read);
        },
    );
    n
}

// Returns an `Err` instead of `text` when it is a `-errno` or not UTF-8. `subject` is what the
// error names, with a reference for it to own
fn check_input(
    b: &mut FnBuilder,
    text: VReg,
    counted: bool,
    subject: impl Fn(&mut FnBuilder) -> VReg,
) {
    ret_if_negative(b, text, &subject);
    let len = b.load(text, 0);
    let bytes = add_n(b, text, 8);
    let valid = b.call("rt.utf8_valid", &[bytes, len]);
    let invalid = b.cmp_imm(CmpOp::Eq, valid, 0);
    b.if_(invalid, |b| {
        if counted {
            b.call_void("rt.free", &[text]);
        }
        let tag = b.konst(NOT_UTF8);
        let subject = subject(b);
        let error = variant(b, tag, subject);
        let err = b.call("rt.err", &[error]);
        b.ret(Some(err));
    });
}

// rt.stdin_line() -> Result<StdinLine, IoError>
fn stdin_line(counted: bool) -> LirFn {
    let mut b = FnBuilder::new("rt.stdin_line", 0, None);
    let line = b.konst(1);
    let text = b.call("rt.stdin_text", &[line]);
    let end = b.cmp_imm(CmpOp::Eq, text, 0);
    b.if_(end, |b| {
        let end = b.addr(END_OF_INPUT);
        let ok = b.call("rt.ok", &[end]);
        b.ret(Some(ok));
    });
    check_input(&mut b, text, counted, |b| b.addr(STDIN_NAME));
    let next_line = b.konst(0);
    let line = variant(&mut b, next_line, text);
    let ok = b.call("rt.ok", &[line]);
    b.ret(Some(ok));
    b.finish()
}

// rt.stdin_all() -> Result<Text, IoError>
fn stdin_all(counted: bool) -> LirFn {
    let mut b = FnBuilder::new("rt.stdin_all", 0, None);
    let zero = b.konst(0);
    let read = b.call("rt.stdin_text", &[zero]);
    let text = var(&mut b, read);
    let end = b.cmp(CmpOp::Eq, text, zero);
    b.if_(end, |b| {
        let empty = b.call("rt.text_new", &[zero]);
        b.mov(text, empty);
    });
    check_input(&mut b, text, counted, |b| b.addr(STDIN_NAME));
    let ok = b.call("rt.ok", &[text]);
    b.ret(Some(ok));
    b.finish()
}

// rt.stdout_write(text) -> Result<Nothing, IoError>
// ponytail: one system call per `write_stdout`; a buffer flushed at exit, before a read, and
// before `log` is the upgrade
fn stdout_write() -> LirFn {
    let mut b = FnBuilder::new("rt.stdout_write", 1, None);
    let fd = b.konst(STDOUT);
    let len = b.load(0, 0);
    let bytes = add_n(&mut b, 0, 8);
    let status = b.call("rt.write_all", &[fd, bytes, len]);
    ret_if_negative(&mut b, status, |b| b.addr(STDOUT_NAME));
    let nothing = b.konst(0);
    let ok = b.call("rt.ok", &[nothing]);
    b.ret(Some(ok));
    b.finish()
}

// rt.open(path, flags) -> fd, or -errno. `open` takes a copy of `path` that ends in U+0000. One
// that holds a U+0000 names no file, and is not cut short to one that does
fn open(counted: bool) -> LirFn {
    let mut b = FnBuilder::new("rt.open", 2, None);
    let len = b.load(0, 0);
    let size = add_n(&mut b, len, 1);
    let copy = b.call("rt.alloc", &[size]);
    let bytes = add_n(&mut b, 0, 8);
    b.call_void("rt.copy", &[copy, bytes, len]);
    let zero = b.konst(0);
    let end = add(&mut b, copy, len);
    b.store8(end, 0, zero);
    let missing = b.konst(-ENOENT);
    let fd = var(&mut b, missing);
    let i = var(&mut b, zero);
    b.while_(
        |b| {
            let at = add(b, copy, i);
            b.load8(at, 0)
        },
        |b| b.add_imm(i, 1),
    );
    let whole = b.cmp(CmpOp::Eq, i, len);
    b.if_(whole, |b| {
        let mode = b.konst(CREATE_MODE);
        let opened = b.call("rt.sys_open", &[copy, 1, mode]);
        b.mov(fd, opened);
    });
    if counted {
        b.call_void("rt.free", &[copy]);
    }
    b.ret(Some(fd));
    b.finish()
}

// rt.file_text(fd) -> text: all that is left to read, or -errno. Its bytes may not be UTF-8.
fn file_text(counted: bool) -> LirFn {
    let mut b = FnBuilder::new("rt.file_text", 1, None);
    let zero = b.konst(0);
    let first = b.konst(FILE_ROOM);
    let room = var(&mut b, first);
    let new = b.call("rt.text_new", &[room]);
    let text = var(&mut b, new);
    let len = var(&mut b, zero);
    let more = b.konst(1);
    let more = var(&mut b, more);
    b.while_(
        |_| more,
        |b| {
            let full = b.cmp(CmpOp::Eq, len, room);
            b.if_(full, |b| {
                // Doubled, so that a long text is copied O(1) times per byte
                b.bin_into(room, BinOp::Add, room, room);
                let wider = b.call("rt.text_new", &[room]);
                let to = add_n(b, wider, 8);
                let from = add_n(b, text, 8);
                b.call_void("rt.copy", &[to, from, len]);
                if counted {
                    b.call_void("rt.free", &[text]);
                }
                b.mov(text, wider);
            });
            let left = sub(b, room, len);
            let size = at_once(b, left);
            let to = add(b, text, len);
            let to = add_n(b, to, 8);
            let n = read(b, 0, to, size);
            let failed = b.cmp(CmpOp::Lt, n, zero);
            b.if_(failed, |b| {
                if counted {
                    b.call_void("rt.free", &[text]);
                }
                b.ret(Some(n));
            });
            b.bin_into(len, BinOp::Add, len, n);
            b.mov(more, n);
        },
    );
    b.store(text, 0, len);
    b.ret(Some(text));
    b.finish()
}

// The path a routine was given as its first argument, with one more owner for an error to be it
fn path(counted: bool) -> impl Fn(&mut FnBuilder) -> VReg {
    move |b| {
        if counted {
            b.call_void("rt.inc", &[0]);
        }
        0
    }
}

// rt.fs_read(path) -> Result<Text, IoError>
fn fs_read(counted: bool, flags: i64) -> LirFn {
    let mut b = FnBuilder::new("rt.fs_read", 1, None);
    let flags = b.konst(flags);
    let fd = b.call("rt.open", &[0, flags]);
    ret_if_negative(&mut b, fd, path(counted));
    let text = b.call("rt.file_text", &[fd]);
    b.call_void("rt.sys_close", &[fd]);
    check_input(&mut b, text, counted, path(counted));
    let ok = b.call("rt.ok", &[text]);
    b.ret(Some(ok));
    b.finish()
}

// rt.fs_write(path, text) -> Result<Nothing, IoError>
fn fs_write(counted: bool, flags: i64) -> LirFn {
    let mut b = FnBuilder::new("rt.fs_write", 2, None);
    let flags = b.konst(flags);
    let fd = b.call("rt.open", &[0, flags]);
    ret_if_negative(&mut b, fd, path(counted));
    let len = b.load(1, 0);
    let bytes = add_n(&mut b, 1, 8);
    let status = b.call("rt.write_all", &[fd, bytes, len]);
    b.call_void("rt.sys_close", &[fd]);
    ret_if_negative(&mut b, status, path(counted));
    let nothing = b.konst(0);
    let ok = b.call("rt.ok", &[nothing]);
    b.ret(Some(ok));
    b.finish()
}

// rt.utf8_valid(ptr, len) -> 0/1
fn utf8_valid() -> LirFn {
    let mut b = FnBuilder::new("rt.utf8_valid", 2, None);
    let zero = b.konst(0);
    let i = var(&mut b, zero);
    let reject_if = |b: &mut FnBuilder, bad: VReg| b.if_(bad, |b| b.ret(Some(zero)));
    b.while_(
        |b| b.cmp(CmpOp::Lt, i, 1),
        |b| {
            let at = add(b, 0, i);
            let lead = b.load8(at, 0);
            let ascii = b.cmp_imm(CmpOp::Lt, lead, 0x80);
            b.if_else(
                ascii,
                |b| b.add_imm(i, 1),
                |b| {
                    let (width, lo, hi) = utf8_lead(b, lead);
                    let bad = b.cmp(CmpOp::Eq, width, zero);
                    reject_if(b, bad);
                    b.bin_into(i, BinOp::Add, i, width);
                    let cut = b.cmp(CmpOp::Lt, 1, i);
                    reject_if(b, cut);
                    // The bytes after the lead; only the second has bounds of its own
                    let one = b.konst(1);
                    let k = var(b, one);
                    b.while_(
                        |b| b.cmp(CmpOp::Lt, k, width),
                        |b| {
                            let next = add(b, at, k);
                            let byte = b.load8(next, 0);
                            let low = b.cmp(CmpOp::Lt, byte, lo);
                            let high = b.cmp(CmpOp::Lt, hi, byte);
                            let bad = b.bin(BinOp::Or, low, high);
                            reject_if(b, bad);
                            set_const(b, lo, 0x80);
                            set_const(b, hi, 0xbf);
                            b.add_imm(k, 1);
                        },
                    );
                },
            );
        },
    );
    let one = b.konst(1);
    b.ret(Some(one));
    b.finish()
}

// rt.io_error(errno, subject) -> Err(IoError)
fn io_error() -> LirFn {
    let mut b = FnBuilder::new("rt.io_error", 2, None);
    let failed = b.konst(IO_FAILED);
    let tag = var(&mut b, failed);
    for (errno, of) in [
        (ENOENT, PATH_NOT_FOUND),
        (EACCES, ACCESS_DENIED),
        (EPERM, ACCESS_DENIED),
    ] {
        let same = b.cmp_imm(CmpOp::Eq, 0, errno);
        b.if_(same, |b| set_const(b, tag, of));
    }
    let error = variant(&mut b, tag, 1);
    let err = b.call("rt.err", &[error]);
    b.ret(Some(err));
    b.finish()
}

// Returns the `Err` for `status` when it is a `-errno`. The error owns `subject`
fn ret_if_negative(b: &mut FnBuilder, status: VReg, subject: impl Fn(&mut FnBuilder) -> VReg) {
    let zero = b.konst(0);
    let failed = b.cmp(CmpOp::Lt, status, zero);
    b.if_(failed, |b| {
        let errno = sub(b, zero, status);
        let subject = subject(b);
        let err = b.call("rt.io_error", &[errno, subject]);
        b.ret(Some(err));
    });
}

// A sum's `{tag, payload}` block, which takes over `payload`
fn variant(b: &mut FnBuilder, tag: VReg, payload: VReg) -> VReg {
    let size = b.konst(16);
    let block = b.call("rt.alloc", &[size]);
    b.store(block, 0, tag);
    b.store(block, 8, payload);
    block
}

/// Stops with `report` when `bad`.
pub(in crate::build) fn reject_if(b: &mut FnBuilder, bad: VReg, report: VReg) {
    b.if_(bad, |b| b.call_void("rt.die", &[report]));
}

/// The length of the C text or list at `from`, whose first word is `items`, or `report` when it
/// has no such length or a null `items`.
pub(in crate::build) fn checked_len(
    b: &mut FnBuilder,
    items: VReg,
    from: VReg,
    report: VReg,
) -> VReg {
    let len = b.load(from, 8);
    let max = b.konst(MAX_LEN);
    let short = b.cmp(CmpOp::ULt, len, max);
    let bad = b.cmp_imm(CmpOp::Eq, short, 0);
    reject_if(b, bad, report);
    b.if_(len, |b| {
        let null = b.cmp_imm(CmpOp::Eq, items, 0);
        reject_if(b, null, report);
    });
    len
}

// rt.host_scratch(bytes) -> ptr: a block that lives until `rt.host_scratch_free`. The word before
// it links it to the block before it
fn host_scratch() -> LirFn {
    let mut b = FnBuilder::new("rt.host_scratch", 1, None);
    let size = add_n(&mut b, 0, 8);
    let block = b.call("rt.alloc", &[size]);
    let last_sym = b.addr(SCRATCH);
    let last = b.load(last_sym, 0);
    b.store(block, 0, last);
    b.store(last_sym, 0, block);
    let ptr = add_n(&mut b, block, 8);
    b.ret(Some(ptr));
    b.finish()
}

// rt.host_scratch_free(): frees every block of `rt.host_scratch`
fn host_scratch_free(counted: bool) -> LirFn {
    let mut b = FnBuilder::new("rt.host_scratch_free", 0, None);
    let last_sym = b.addr(SCRATCH);
    let zero = b.konst(0);
    if counted {
        let last = b.load(last_sym, 0);
        let block = var(&mut b, last);
        b.while_(
            |_| block,
            |b| {
                let before = b.load(block, 0);
                b.call_void("rt.free", &[block]);
                b.mov(block, before);
            },
        );
    }
    b.store(last_sym, 0, zero);
    b.ret(None);
    b.finish()
}

// rt.host_text(from, report) -> text: a copy of the C text at `from`, or `report`
fn host_text() -> LirFn {
    let mut b = FnBuilder::new("rt.host_text", 2, None);
    let (from, report) = (0, 1);
    let bytes = b.load(from, 0);
    let len = checked_len(&mut b, bytes, from, report);
    let valid = b.call("rt.utf8_valid", &[bytes, len]);
    let invalid = b.cmp_imm(CmpOp::Eq, valid, 0);
    reject_if(&mut b, invalid, report);
    let text = b.call("rt.text_new", &[len]);
    let to = add_n(&mut b, text, 8);
    b.call_void("rt.copy", &[to, bytes, len]);
    b.ret(Some(text));
    b.finish()
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;

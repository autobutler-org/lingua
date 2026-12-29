//! Mach-O writer for a darwin/arm64 `MH_EXECUTE`, with its ad-hoc code signature.
//!
//! File layout: header, load commands, code, and rodata (`__TEXT`, mapped from file offset 0
//! at the base), the import slots (`__DATA_CONST`), and `__LINKEDIT`: bind opcodes, symbol
//! table, indirect symbols, strings, and the signature. `__DATA` (`.bss` only) sits between
//! `__DATA_CONST` and `__LINKEDIT` in memory and has no file bytes.
//!
//! `dyld` fills each import slot from the `LC_DYLD_INFO_ONLY` opcodes before it calls the entry,
//! then makes `__DATA_CONST` read-only. Static data holds no pointers, so there are no rebases.

use std::collections::{HashMap, HashSet};

use super::{
    BSS_WORD, FUNCTION_ALIGN, Library, RODATA_ALIGN, align, define, len, pad, relocate, slot, words,
};
use crate::build::arch::Encoded;
use crate::build::lir::RoData;
use crate::sha256;

const BASE: u64 = 0x1_0000_0000;
const PAGE: u64 = 0x4000;
const HEADER_SIZE: u64 = 32;

const MH_MAGIC_64: u32 = 0xfeed_facf;
const CPU_TYPE_ARM64: u32 = 0x0100_000c;
const FAT_MAGIC: u32 = 0xcafe_babe;
const FAT_ARCH_SIZE: usize = 20;
const MH_EXECUTE: u32 = 2;
const MH_DYLIB: u32 = 6;
const MH_FLAGS: u32 = 0x1 | 0x4 | 0x80 | 0x20_0000; // NOUNDEFS, DYLDLINK, TWOLEVEL, PIE

const LC_SYMTAB: u32 = 0x2;
const LC_DYSYMTAB: u32 = 0xb;
const LC_LOAD_DYLIB: u32 = 0xc;
const LC_LOAD_DYLINKER: u32 = 0xe;
const LC_SEGMENT_64: u32 = 0x19;
const LC_CODE_SIGNATURE: u32 = 0x1d;
const LC_BUILD_VERSION: u32 = 0x32;
const LC_DYLD_INFO: u32 = 0x22;
const LC_DYLD_INFO_ONLY: u32 = 0x8000_0022;
const LC_DYLD_EXPORTS_TRIE: u32 = 0x8000_0033;
const LC_MAIN: u32 = 0x8000_0028;

const DYLD: &[u8] = b"/usr/lib/dyld\0";
const LIB_SYSTEM: &[u8] = b"/usr/lib/libSystem.B.dylib\0";
/// In front of an adapter's file name: the executable's directory.
const EXECUTABLE_PATH: &str = "@executable_path/";
const PLATFORM_MACOS: u32 = 1;
const MACOS_11: u32 = 11 << 16;

const VM_PROT_READ: u32 = 1;
const VM_PROT_WRITE: u32 = 2;
const VM_PROT_EXECUTE: u32 = 4;
const SG_READ_ONLY: u32 = 0x10;
const S_ZEROFILL: u32 = 1;
const S_NON_LAZY_SYMBOL_POINTERS: u32 = 6;
const S_TEXT: u32 = 0x8000_0400; // S_ATTR_PURE_INSTRUCTIONS | S_ATTR_SOME_INSTRUCTIONS

const DATA_CONST_SEGMENT: u8 = 2;
const N_UNDF_EXT: u8 = 1;
const LIB_SYSTEM_ORDINAL: u8 = 1;

const CS_PAGE_BITS: u8 = 12;
const CS_PAGE: usize = 1 << CS_PAGE_BITS;
const CS_IDENT: &[u8] = b"lingua-out\0";
const CS_SUPER_BLOB_SIZE: u64 = 20;
const CS_CODE_DIRECTORY_SIZE: u64 = 88;
const CS_HASH_SIZE: u64 = 32;

// A file offset or size as a 32-bit field. `link` rejects an image too large for them.
fn half(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn halves(out: &mut Vec<u8>, values: &[u32]) {
    for value in values {
        out.extend(value.to_le_bytes());
    }
}

// A segment or section name in its 16-byte field
fn name16(name: &str) -> [u8; 16] {
    let mut out = [0; 16];
    for (to, from) in out.iter_mut().zip(name.bytes()) {
        *to = from;
    }
    out
}

/// A `__LINKEDIT` table: its file offset and size.
type Range = (u64, u64);

/// Offsets of each part. A part of `__TEXT` or `__DATA_CONST` has the same offset in the file
/// and from the image base in memory. `__DATA` and `__LINKEDIT` have separate ones.
#[derive(Default)]
struct Layout {
    text: Range,
    rodata: Range,
    /// `__DATA_CONST`'s start, which is `__TEXT`'s end, and the bytes of slots in it.
    got: Range,
    /// `__DATA`'s offset in memory and the size of its `.bss`.
    bss: Range,
    /// `__LINKEDIT`'s offset in the file (the end of `__DATA_CONST`) and in memory.
    linkedit: u64,
    linkedit_vm: u64,
    binds: Range,
    symbols: Range,
    indirect: Range,
    strings: Range,
    /// The signature, which ends the file.
    signature: Range,
}

// A section: name, offset in memory, size, file offset, log2 alignment, flags
type Section = (&'static str, u64, u64, u64, u32, u32);

// LC_SEGMENT_64 with its sections. `vm` and `file` are offsets and sizes.
fn segment(
    name: &str,
    vm: Range,
    file: Range,
    prot: u32,
    flags: u32,
    sections: &[Section],
) -> (u32, Vec<u8>) {
    let mut out = name16(name).to_vec();
    words(&mut out, &[BASE + vm.0, vm.1, file.0, file.1]);
    halves(&mut out, &[prot, prot, half(sections.len() as u64), flags]);
    for (section, addr, size, offset, align, flags) in sections {
        out.extend(name16(section));
        out.extend(name16(name));
        words(&mut out, &[BASE + addr, *size]);
        // offset, align, reloff, nreloc, flags, reserved1 (`__got`'s first indirect symbol),
        // reserved2, reserved3
        halves(&mut out, &[half(*offset), *align, 0, 0, *flags, 0, 0, 0]);
    }
    (LC_SEGMENT_64, out)
}

// A load command that names a file: the string's offset in the command, `fields`, the string
fn path_command(cmd: u32, fields: &[u32], path: &[u8]) -> (u32, Vec<u8>) {
    let mut out = Vec::new();
    halves(&mut out, &[12 + 4 * half(fields.len() as u64)]);
    halves(&mut out, fields);
    out.extend(path);
    (cmd, out)
}

impl Layout {
    fn segments(&self) -> [(u32, Vec<u8>); 5] {
        let (got, got_size) = self.got;
        let (bss, bss_size) = self.bss;
        let linkedit = self.signature.0 + self.signature.1 - self.linkedit;
        let mut page_zero = name16("__PAGEZERO").to_vec();
        words(&mut page_zero, &[0, BASE, 0, 0]);
        halves(&mut page_zero, &[0; 4]);
        [
            (LC_SEGMENT_64, page_zero),
            segment(
                "__TEXT",
                (0, got),
                (0, got),
                VM_PROT_READ | VM_PROT_EXECUTE,
                0,
                &[
                    ("__text", self.text.0, self.text.1, self.text.0, 4, S_TEXT),
                    ("__const", self.rodata.0, self.rodata.1, self.rodata.0, 3, 0),
                ],
            ),
            segment(
                "__DATA_CONST",
                (got, self.linkedit - got),
                (got, self.linkedit - got),
                VM_PROT_READ | VM_PROT_WRITE,
                SG_READ_ONLY,
                &[("__got", got, got_size, got, 3, S_NON_LAZY_SYMBOL_POINTERS)],
            ),
            segment(
                "__DATA",
                (bss, self.linkedit_vm - bss),
                (self.linkedit, 0),
                VM_PROT_READ | VM_PROT_WRITE,
                0,
                &[("__bss", bss, bss_size, 0, 3, S_ZEROFILL)],
            ),
            segment(
                "__LINKEDIT",
                (self.linkedit_vm, align(linkedit, PAGE)),
                (self.linkedit, linkedit),
                VM_PROT_READ,
                0,
                &[],
            ),
        ]
    }

    // The number of load commands and their bytes. The size does not depend on the layout.
    fn commands(&self, libraries: &[Library]) -> (u32, Vec<u8>) {
        let simple = |cmd: u32, fields: &[u32]| {
            let mut out = Vec::new();
            halves(&mut out, fields);
            (cmd, out)
        };
        let count = |table: Range, entry: u64| half(table.1 / entry);
        let imports = count(self.symbols, 16);
        let mut dyld_info = [0; 10]; // rebase, bind, weak, lazy, export: offset, size
        dyld_info[2..4].copy_from_slice(&[half(self.binds.0), half(self.binds.1)]);
        let mut dysymtab = [0; 18]; // no local or exported symbols; every one is undefined
        dysymtab[5] = imports; // nundefsym
        dysymtab[12..14].copy_from_slice(&[half(self.indirect.0), count(self.indirect, 4)]);
        let mut main = Vec::new();
        words(&mut main, &[self.text.0, 0]); // entryoff, stacksize
        let mut commands = self.segments().to_vec();
        commands.extend([
            simple(LC_DYLD_INFO_ONLY, &dyld_info),
            simple(
                LC_SYMTAB,
                &[
                    half(self.symbols.0),
                    imports,
                    half(self.strings.0),
                    half(self.strings.1),
                ],
            ),
            simple(LC_DYSYMTAB, &dysymtab),
            path_command(LC_LOAD_DYLINKER, &[], DYLD),
            // platform, minos, sdk, ntools
            simple(LC_BUILD_VERSION, &[PLATFORM_MACOS, MACOS_11, MACOS_11, 0]),
            (LC_MAIN, main),
            // timestamp, current and compatibility version: zero accepts any libSystem
            path_command(LC_LOAD_DYLIB, &[0, 0, 0], LIB_SYSTEM),
        ]);
        commands.extend(libraries.iter().map(|library| {
            let path = format!("{EXECUTABLE_PATH}{}\0", library.name);
            path_command(LC_LOAD_DYLIB, &[0, 0, 0], path.as_bytes())
        }));
        commands.push(simple(
            LC_CODE_SIGNATURE,
            &[half(self.signature.0), half(self.signature.1)],
        ));
        let mut out = Vec::new();
        for (cmd, mut body) in commands.iter().cloned() {
            body.resize(body.len().next_multiple_of(8), 0);
            halves(&mut out, &[cmd, half(8 + len(&body))]);
            out.extend(body);
        }
        (half(commands.len() as u64), out)
    }

    fn headers(&self, libraries: &[Library]) -> Vec<u8> {
        let (count, commands) = self.commands(libraries);
        let mut out = Vec::new();
        halves(
            &mut out,
            &[
                MH_MAGIC_64,
                CPU_TYPE_ARM64,
                0, // CPU_SUBTYPE_ARM64_ALL
                MH_EXECUTE,
                count,
                half(len(&commands)),
                MH_FLAGS,
                0,
            ],
        );
        out.extend(commands);
        out
    }
}

/// A symbol as `dyld` looks it up, and the ordinal of the `LC_LOAD_DYLIB` it is in, from 1.
type Import = (String, u8);

// Each of `imports` in `libSystem`, unless one of `libraries` has it. Those are named as in C,
// so they gain the underscore.
fn find(imports: &[&str], libraries: &[Library]) -> Result<Vec<Import>, String> {
    let import = |&name: &&str| {
        let library = libraries
            .iter()
            .position(|library| library.symbols.iter().any(|symbol| symbol == name));
        let Some(library) = library else {
            return Ok((name.to_owned(), LIB_SYSTEM_ORDINAL));
        };
        // MAX_LIBRARY_ORDINAL
        match u8::try_from(library + 2) {
            Ok(ordinal @ ..=0xfd) => Ok((format!("_{name}"), ordinal)),
            _ => Err("a darwin executable can load at most 252 adapters".to_owned()),
        }
    };
    imports.iter().map(import).collect()
}

// The bind opcodes: every slot in order, from the start of `__DATA_CONST`
fn binds(imports: &[Import]) -> Vec<u8> {
    let mut last = LIB_SYSTEM_ORDINAL;
    let mut out = vec![
        0x10 | last, // BIND_OPCODE_SET_DYLIB_ORDINAL_IMM
        0x50 | 1,    // BIND_OPCODE_SET_TYPE_IMM, BIND_TYPE_POINTER
        // BIND_OPCODE_SET_SEGMENT_AND_OFFSET_ULEB, offset 0
        0x70 | DATA_CONST_SEGMENT,
        0,
    ];
    for (name, ordinal) in imports {
        if *ordinal != last {
            last = *ordinal;
            out.push(0x20); // BIND_OPCODE_SET_DYLIB_ORDINAL_ULEB
            if last < 0x80 {
                out.push(last);
            } else {
                out.extend([last, 1]); // two groups of 7 bits, the first with the high bit set
            }
        }
        out.push(0x40); // BIND_OPCODE_SET_SYMBOL_TRAILING_FLAGS_IMM
        out.extend(name.as_bytes());
        out.push(0);
        out.push(0x90); // BIND_OPCODE_DO_BIND, which steps to the next slot
    }
    out.push(0); // BIND_OPCODE_DONE
    out.resize(out.len().next_multiple_of(8), 0);
    out
}

// The `nlist_64` symbol table and its strings: each import, undefined
fn symbol_table(imports: &[Import]) -> (Vec<u8>, Vec<u8>) {
    let (mut symbols, mut strings) = (Vec::new(), b"\0".to_vec());
    for (name, ordinal) in imports {
        halves(&mut symbols, &[half(len(&strings))]);
        // n_type, n_sect, then n_desc, whose high byte is the library ordinal
        symbols.extend([N_UNDF_EXT, 0, 0, *ordinal]);
        words(&mut symbols, &[0]);
        strings.extend(name.as_bytes());
        strings.push(0);
    }
    (symbols, strings)
}

fn signature_size(code_limit: u64) -> u64 {
    CS_SUPER_BLOB_SIZE
        + CS_CODE_DIRECTORY_SIZE
        + len(CS_IDENT)
        + CS_HASH_SIZE * code_limit.div_ceil(CS_PAGE as u64)
}

// The ad-hoc, linker-signed `CS_SuperBlob` over `image`, everything before the signature. Its
// fields are big-endian. `text_size` is `__TEXT`'s, which starts at file offset 0.
fn signature(image: &[u8], text_size: u64) -> Vec<u8> {
    let size = half(signature_size(len(image)));
    let hash_offset = CS_CODE_DIRECTORY_SIZE + len(CS_IDENT);
    let mut out = Vec::new();
    let mut put = |values: &[u32]| {
        for value in values {
            out.extend(value.to_be_bytes());
        }
    };
    // Magic, length, count, then one index entry: CSSLOT_CODEDIRECTORY and its offset
    put(&[0xfade_0cc0, size, 1, 0, half(CS_SUPER_BLOB_SIZE)]);
    put(&[
        0xfade_0c02,
        size - half(CS_SUPER_BLOB_SIZE),
        0x20400, // version: the first with the execSeg fields
        0x20002, // CS_ADHOC | CS_LINKER_SIGNED
        half(hash_offset),
        half(CS_CODE_DIRECTORY_SIZE), // identOffset
        0,                            // nSpecialSlots
        half(image.len().div_ceil(CS_PAGE) as u64),
        half(len(image)), // codeLimit
        // hashSize, hashType CS_HASHTYPE_SHA256, platform, pageSize
        u32::from_be_bytes([32, 2, 0, CS_PAGE_BITS]),
        0, // spare2
        0, // scatterOffset
        0, // teamOffset
        0, // spare3
    ]);
    // codeLimit64 (unused below 4 GiB), execSegBase, execSegLimit, CS_EXECSEG_MAIN_BINARY
    for value in [0, 0, text_size, 1] {
        out.extend(u64::to_be_bytes(value));
    }
    out.extend(CS_IDENT);
    for page in image.chunks(CS_PAGE) {
        out.extend(sha256::digest(page));
    }
    out
}

/// Lays out `functions` (the first is rt0, the `LC_MAIN` entry), `rodata`, and the zeroed
/// 8-byte `bss` words, resolves every relocation, and returns the signed file image. Each of
/// `imports` (a function of `libSystem`, or a symbol of one of `libraries`) gets an import slot
/// named by [`slot`].
///
/// # Errors
/// More libraries than a symbol can name, or an internal error for no functions, an undefined or
/// duplicate symbol, a displacement that does not fit its field, or an image of 4 GiB or more.
pub fn link(
    functions: &[Encoded],
    rodata: &[RoData],
    bss: &[String],
    imports: &[&str],
    libraries: &[Library],
) -> Result<Vec<u8>, String> {
    if functions.is_empty() {
        return Err("internal error: nothing to link; rt0 must come first".to_owned());
    }
    let slots: Vec<String> = imports.iter().map(|name| slot(name)).collect();
    let mut symbols: HashMap<&str, u64> = HashMap::new();
    let headers = HEADER_SIZE + len(&Layout::default().commands(libraries).1);
    let text = align(headers, FUNCTION_ALIGN);
    let mut at = text;
    let mut function_offsets = Vec::new();
    for function in functions {
        at = align(at, FUNCTION_ALIGN);
        define(&mut symbols, &function.name, at)?;
        function_offsets.push(at);
        at += len(&function.bytes);
    }
    let text_end = at;
    let rodata_start = align(text_end, RODATA_ALIGN);
    at = rodata_start;
    let mut rodata_offsets = Vec::new();
    for block in rodata {
        at = align(at, RODATA_ALIGN);
        define(&mut symbols, &block.name, at)?;
        rodata_offsets.push(at);
        at += len(&block.bytes);
    }
    let rodata_end = at;
    let got = align(rodata_end, PAGE);
    for (i, name) in slots.iter().enumerate() {
        define(&mut symbols, name, got + 8 * i as u64)?;
    }
    let got_size = 8 * slots.len() as u64;
    let linkedit = align(got + got_size, PAGE);
    let bss_start = linkedit; // in memory, where __DATA comes before __LINKEDIT
    for (i, name) in bss.iter().enumerate() {
        define(&mut symbols, name, bss_start + BSS_WORD * i as u64)?;
    }
    let bss_size = BSS_WORD * bss.len() as u64;

    // __LINKEDIT, in the order dyld and codesign expect. Every table but the strings is a
    // multiple of 8 bytes, or of 4 for the indirect symbols, so each is aligned.
    let found = find(imports, libraries)?;
    let binds = binds(&found);
    let (symbol_table, strings) = symbol_table(&found);
    let mut indirect = Vec::new();
    halves(
        &mut indirect,
        &(0..half(imports.len() as u64)).collect::<Vec<_>>(),
    );
    let mut end = linkedit;
    let mut place = |bytes: &[u8]| {
        end += len(bytes);
        (end - len(bytes), len(bytes))
    };
    let mut layout = Layout {
        text: (text, text_end - text),
        rodata: (rodata_start, rodata_end - rodata_start),
        got: (got, got_size),
        bss: (bss_start, bss_size),
        linkedit,
        linkedit_vm: align(bss_start + bss_size, PAGE),
        binds: place(&binds),
        symbols: place(&symbol_table),
        indirect: place(&indirect),
        strings: place(&strings),
        signature: (0, 0),
    };
    let code_limit = align(end, 16);
    layout.signature = (code_limit, signature_size(code_limit));
    if u32::try_from(code_limit + layout.signature.1).is_err() {
        return Err("internal error: the executable is 4 GiB or larger".to_owned());
    }

    let mut image = layout.headers(libraries);
    for (function, &offset) in functions.iter().zip(&function_offsets) {
        pad(&mut image, offset, 0); // zero is UDF #0
        image.extend(relocate(function, offset, &symbols)?);
    }
    for (block, &offset) in rodata.iter().zip(&rodata_offsets) {
        pad(&mut image, offset, 0);
        image.extend(&block.bytes);
    }
    // The slots are zero in the file; dyld fills them
    pad(&mut image, linkedit, 0);
    for table in [&binds, &symbol_table, &indirect, &strings] {
        image.extend(table);
    }
    pad(&mut image, code_limit, 0);
    let signature = signature(&image, got);
    image.extend(signature);
    Ok(image)
}

/// Which of `wanted`, as C names, the shared library `library` exports, or `None` when it is not
/// one that a `darwin/arm64` executable can load. It looks them up as `dyld` does: in the slice for
/// the architecture if the file is universal, and in the exports trie. `strip` empties the symbol
/// table of a library, which still loads.
#[must_use]
pub fn exports<'a>(library: &[u8], wanted: &'a [String]) -> Option<HashSet<&'a str>> {
    // A universal file's header is big-endian: the magic, a count, then an entry for each slice:
    // cputype, cpusubtype, offset, size, align
    let big = |at: usize| Some(u32::from_be_bytes(*library.get(at..)?.first_chunk()?));
    let trie = if big(0)? == FAT_MAGIC {
        let count = usize::try_from(big(4)?).ok()?;
        let (entries, _) = library.get(8..)?.as_chunks::<FAT_ARCH_SIZE>();
        entries.iter().take(count).find_map(|entry| {
            let field = |at: usize| u32::from_be_bytes([0, 1, 2, 3].map(|i| entry[at + i]));
            exports_trie(slice(library, field(8), field(12))?)
        })
    } else {
        exports_trie(library)
    }?;
    let found = |name: &&'a String| exported(trie, &format!("_{name}")) == Some(true);
    Some(wanted.iter().filter(found).map(String::as_str).collect())
}

fn slice(bytes: &[u8], at: u32, size: u32) -> Option<&[u8]> {
    let at = usize::try_from(at).ok()?;
    bytes.get(at..at.checked_add(usize::try_from(size).ok()?)?)
}

// The exports trie of an arm64 `MH_DYLIB`, empty when it has none. An arm64e library is one too:
// an arm64 process can load it.
fn exports_trie(image: &[u8]) -> Option<&[u8]> {
    fn word(bytes: &[u8], at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
    }
    let header = [0, 4, 12].map(|at| word(image, at));
    if header != [MH_MAGIC_64, CPU_TYPE_ARM64, MH_DYLIB].map(Some) {
        return None;
    }
    let mut commands = image.get(32..)?;
    for _ in 0..word(image, 16)? {
        let size = usize::try_from(word(commands, 4)?).ok()?;
        let command = commands.get(..size).filter(|_| size >= 8)?;
        commands = &commands[size..];
        // The trie's offset and size
        let at = match word(command, 0)? {
            LC_DYLD_EXPORTS_TRIE => 8,
            LC_DYLD_INFO | LC_DYLD_INFO_ONLY => 40,
            _ => continue,
        };
        return slice(image, word(command, at)?, word(command, at + 4)?);
    }
    Some(&[])
}

fn uleb(bytes: &[u8], at: &mut usize) -> Option<usize> {
    let mut value = 0;
    for shift in (0..usize::BITS).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

// Whether `trie` holds `symbol`, or `None` when it is damaged or has no such path. A node is the
// size of its value, zero when no symbol ends there, the value, a count of children, and for each
// the text on its edge and the offset of its node. An edge with no text ends the walk, so it takes
// at most a step for each byte of `symbol`.
fn exported(trie: &[u8], symbol: &str) -> Option<bool> {
    let (mut rest, mut at) = (symbol.as_bytes(), 0);
    while !rest.is_empty() {
        let value = uleb(trie, &mut at)?;
        at = at.checked_add(value)?;
        let children = *trie.get(at)?;
        at += 1;
        let mut next = None;
        for _ in 0..children {
            let edge = trie.get(at..)?;
            let edge = &edge[..edge.iter().position(|&byte| byte == 0)?];
            at += edge.len() + 1;
            let node = uleb(trie, &mut at)?;
            if let Some(after) = rest.strip_prefix(edge)
                && !edge.is_empty()
            {
                next = Some((after, node));
                break;
            }
        }
        (rest, at) = next?;
    }
    Some(uleb(trie, &mut at)? != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::arch::Reloc;

    fn commands(image: &[u8]) -> Vec<(u32, &[u8])> {
        let word = |at: usize| u32::from_le_bytes(*image[at..].first_chunk().unwrap());
        let mut at = 32;
        let mut out = Vec::new();
        for _ in 0..word(16) {
            let size = word(at + 4) as usize;
            out.push((word(at), &image[at..at + size]));
            at += size;
        }
        out
    }

    #[test]
    fn adapters_follow_lib_system_with_the_next_ordinals() {
        let library = |name: &str, symbols: &[&str]| Library {
            name: name.to_owned(),
            symbols: symbols.iter().map(|&symbol| symbol.to_owned()).collect(),
        };
        let imports = ["_write", "b_get", "a_get", "a_get_release"];
        let rt0 = Encoded {
            name: "rt0".to_owned(),
            bytes: vec![0; 4],
            relocs: vec![Reloc::AdrpPage21 {
                at: 0,
                sym: "got.a_get".to_owned(),
                off: 0,
            }],
            line_map: vec![],
        };
        let libraries = [
            library("liba.dylib", &["a_get", "a_get_release"]),
            library("libb.dylib", &["b_get"]),
        ];
        let image = link(&[rt0], &[], &[], &imports, &libraries).unwrap();
        let paths: Vec<&str> = commands(&image)
            .into_iter()
            .filter(|(kind, _)| *kind == LC_LOAD_DYLIB)
            .map(|(_, command)| std::str::from_utf8(&command[24..]).unwrap())
            .map(|path| path.trim_end_matches('\0'))
            .collect();
        assert_eq!(
            paths,
            [
                "/usr/lib/libSystem.B.dylib",
                "@executable_path/liba.dylib",
                "@executable_path/libb.dylib"
            ]
        );
        let found = find(&imports, &libraries).unwrap();
        let expected = [
            ("_write", 1),
            ("_b_get", 3),
            ("_a_get", 2),
            ("_a_get_release", 2),
        ];
        assert_eq!(found, expected.map(|(name, n)| (name.to_owned(), n)));
        let opcodes = b"\x11\x51\x72\0\x40_write\0\x90\x20\x03\x40_b_get\0\x90\x20\x02\x40_a_get\0\x90\x40_a_get_release\0\x90\0";
        assert!(binds(&found).starts_with(opcodes));
        // `n_desc` holds the ordinal too
        let (symbols, _) = symbol_table(&found);
        let ordinals: Vec<u8> = symbols.iter().skip(7).step_by(16).copied().collect();
        assert_eq!(ordinals, [1, 3, 2, 2]);
    }

    #[test]
    fn a_large_ordinal_takes_two_bytes_and_a_larger_one_is_an_error() {
        let libraries = |count: usize| -> Vec<Library> {
            (0..count)
                .map(|i| Library {
                    name: format!("lib{i}.dylib"),
                    symbols: vec![format!("get{i}")],
                })
                .collect()
        };
        let found = find(&["get251"], &libraries(252)).unwrap();
        assert_eq!(found, [("_get251".to_owned(), 253)]);
        assert!(binds(&found)[4..].starts_with(b"\x20\xfd\x01\x40_get251\0"));
        assert!(find(&["get252"], &libraries(253)).is_err());
    }

    /// `_lf_a` and `_lf_ab`, which share a path, and a node `_lf_` that no symbol ends at.
    const TRIE: &[u8] = b"\0\x01_lf_\0\x08\0\x01a\0\x0d\x01\0\x01b\0\x13\x01\0\0";

    // A library whose only load commands are an empty one and that of the trie
    fn library(command: u32) -> Vec<u8> {
        let fields = if command == LC_DYLD_EXPORTS_TRIE {
            2
        } else {
            10
        };
        let size = 8 + 4 * fields;
        let mut out = Vec::new();
        let header = [MH_MAGIC_64, CPU_TYPE_ARM64, 0, MH_DYLIB, 2, 8 + size, 0, 0];
        halves(&mut out, &header);
        halves(&mut out, &[0x1b, 8, command, size]);
        halves(&mut out, &vec![0; fields as usize - 2]);
        halves(&mut out, &[32 + 8 + size, half(len(TRIE))]);
        out.extend(TRIE);
        out
    }

    fn universal(slices: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut at = 8 + 20 * slices.len();
        let mut put = |value: usize| out.extend(u32::try_from(value).unwrap().to_be_bytes());
        put(FAT_MAGIC as usize);
        put(slices.len());
        for slice in slices {
            for value in [0, 0, at, slice.len(), 0] {
                put(value);
            }
            at += slice.len();
        }
        out.extend(slices.concat());
        out
    }

    fn names() -> Vec<String> {
        ["lf_a", "lf_ab", "lf_", "lf_abc", "lf_b", "a", ""]
            .map(str::to_owned)
            .to_vec()
    }

    #[test]
    fn exports_are_the_names_in_the_trie_of_a_library_for_the_architecture() {
        let names = names();
        let both = Some(HashSet::from(["lf_a", "lf_ab"]));
        let image = library(LC_DYLD_EXPORTS_TRIE);
        for command in [LC_DYLD_EXPORTS_TRIE, LC_DYLD_INFO, LC_DYLD_INFO_ONLY] {
            assert_eq!(exports(&library(command), &names), both);
        }
        assert_eq!(exports(&library(0x1b), &names), Some(HashSet::new()));
        // Another architecture, and a file that is not a dynamic library
        let changed = |at: usize, byte: u8| {
            let mut image = image.clone();
            image[at] = byte;
            image
        };
        for (at, byte) in [(4, 7), (12, 8)] {
            assert_eq!(exports(&changed(at, byte), &names), None);
        }
        let slices = [changed(4, 7), changed(12, 8), image];
        assert_eq!(exports(&universal(&slices), &names), both);
        assert_eq!(exports(&universal(&slices[..2]), &names), None);
    }

    // Any file can be named on the command line
    #[test]
    fn a_damaged_library_is_no_panic() {
        let names = names();
        for image in [
            library(LC_DYLD_EXPORTS_TRIE),
            universal(&[library(LC_DYLD_INFO_ONLY)]),
        ] {
            for end in 0..image.len() {
                let _ = exports(&image[..end], &names);
            }
            for at in 0..image.len() {
                for byte in [0, 0x7f, 0x80, 0xff] {
                    let mut image = image.clone();
                    image[at] = byte;
                    let _ = exports(&image, &names);
                }
            }
        }
        // An offset that wraps, and an edge with no text back to its own node
        assert_eq!(
            exported(b"\xff\xff\xff\xff\xff\xff\xff\xff\xff\x01", "a"),
            None
        );
        assert_eq!(exported(b"\0\x01\0\0", "a"), None);
    }
}

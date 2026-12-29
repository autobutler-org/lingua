//! ELF64 writer for a linux/amd64 or linux/arm64 `ET_EXEC`, static or `--dynamic`.
//!
//! File layout: ELF header, program headers, code (the text segment, R+X, mapped from file
//! offset 0 at the base), rodata on the next page (R), then `.shstrtab` and the section
//! headers, which are not loaded and exist for `objdump` and `readelf`. The data segment
//! (R+W, `.bss` only) follows rodata in memory and has no file bytes.
//!
//! A debug image also has `.symtab` and `.strtab`, with every function, and `.debug_line`. They
//! are not loaded either.
//!
//! A dynamic image (one with imports) also has `.interp`, `.hash`, `.dynsym`, `.dynstr`, and
//! `.rela.dyn` at the end of rodata, and `.dynamic` and `.got` on their own R+W page before
//! `.bss`. The libraries are `libc.so.6` and then those of the host adapters, which are found next to
//! the executable. That page is `PT_GNU_RELRO`, so it is read-only once `ld.so` has bound every slot.
//! Every binding is an immediate `R_X86_64_GLOB_DAT` or `R_AARCH64_GLOB_DAT`; there is no PLT.
//! Segments are aligned to 4 KiB on amd64 and 64 KiB on arm64, where 64 KiB-page kernels
//! exist.

use std::collections::{HashMap, HashSet};

use super::{
    BSS_WORD, FUNCTION_ALIGN, RODATA_ALIGN, align, define, dwarf, len, pad, relocate, slot, words,
};
use crate::build::arch::{Arch, Encoded};
use crate::build::lir::RoData;

const BASE: u64 = 0x40_0000;
const EHDR_SIZE: u64 = 64;
const PHDR_SIZE: u64 = 56;
const SHDR_SIZE: u64 = 64;
const PHNUM: u64 = 4;
const PHNUM_DYNAMIC: u64 = 8;

const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const PT_GNU_STACK: u32 = 0x6474_e551;
const PT_GNU_RELRO: u32 = 0x6474_e552;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;
const SHT_PROGBITS: u32 = 1;
const SHT_SYMTAB: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_RELA: u32 = 4;
const SHT_HASH: u32 = 5;
const SHT_DYNAMIC: u32 = 6;
const SHT_NOBITS: u32 = 8;
const SHT_DYNSYM: u32 = 11;
const SHF_WRITE: u64 = 1;
const SHF_ALLOC: u64 = 2;
const SHF_EXECINSTR: u64 = 4;

const LIBC: &[u8] = b"libc.so.6";
const SYM_SIZE: u64 = 24;
const SYM_BYTES: usize = 24;
const RELA_SIZE: u64 = 24;
const DYN_SIZE: u64 = 16;
/// Without a host adapter's.
const DYN_ENTRIES: u64 = 12;
/// In `DT_RUNPATH`, the executable's directory.
const ORIGIN: &[u8] = b"$ORIGIN";
const STB_GLOBAL: u8 = 1;
const STB_WEAK: u8 = 2;
const STB_GLOBAL_STT_FUNC: u8 = 0x12;
const DT_NEEDED: u64 = 1;
const DT_HASH: u64 = 4;
const DT_STRTAB: u64 = 5;
const DT_SYMTAB: u64 = 6;
const DT_RELA: u64 = 7;
const DT_RELASZ: u64 = 8;
const DT_RELAENT: u64 = 9;
const DT_STRSZ: u64 = 10;
const DT_SYMENT: u64 = 11;
const DT_RUNPATH: u64 = 29;
const DT_FLAGS: u64 = 30;
const DT_FLAGS_1: u64 = 0x6fff_fffb;
const DF_BIND_NOW: u64 = 8;
const DF_1_NOW: u64 = 1;

/// What differs between the ELF images of two architectures.
#[derive(Clone, Copy)]
struct Machine {
    em: u16,
    /// Segment alignment: the largest page size of the architecture's kernels.
    page: u64,
    interp: &'static [u8],
    glob_dat: u64,
    /// The padding between functions: `INT3` on amd64, and on arm64 zero, which is `UDF #0`.
    fill: u8,
}

fn machine(arch: Arch) -> Result<Machine, String> {
    Ok(match arch {
        Arch::Amd64 => Machine {
            em: 62, // EM_X86_64
            page: 0x1000,
            interp: b"/lib64/ld-linux-x86-64.so.2\0",
            glob_dat: 6, // R_X86_64_GLOB_DAT
            fill: 0xcc,
        },
        Arch::Arm64 => Machine {
            em: 183, // EM_AARCH64
            page: 0x1_0000,
            interp: b"/lib/ld-linux-aarch64.so.1\0",
            glob_dat: 1025, // R_AARCH64_GLOB_DAT
            fill: 0,
        },
        Arch::Wasm32 => return Err("internal error: ELF has no wasm32 machine".to_owned()),
    })
}

/// A dynamic image's import tables. Offsets are file offsets; an address is `BASE` plus one.
struct Imports {
    machine: Machine,
    interp: u64,
    hash: Vec<u8>,
    hash_at: u64,
    dynsym: Vec<u8>,
    dynsym_at: u64,
    dynstr: Vec<u8>,
    dynstr_at: u64,
    /// `DT_NEEDED` and `DT_RUNPATH` for the libraries after `libc.so.6`.
    libraries: Vec<(u64, u64)>,
    rela_at: u64,
    /// The R+W page: `.dynamic`, then `.got`, then padding to the page end.
    dynamic_at: u64,
    got_at: u64,
    got_end: u64,
    count: usize,
}

impl Imports {
    // Lays out the read-only tables from `at` (the end of the rodata blocks)
    fn new(machine: Machine, imports: &[&str], libraries: &[String], at: u64) -> Self {
        let mut dynstr = b"\0".to_vec();
        dynstr.extend(LIBC);
        dynstr.push(0);
        let mut dynsym = vec![0; 24]; // the null symbol
        for name in imports {
            dynsym.extend(u32::try_from(dynstr.len()).unwrap_or(0).to_le_bytes());
            dynsym.extend([STB_GLOBAL_STT_FUNC, 0]); // st_info, st_other
            dynsym.extend(0u16.to_le_bytes()); // st_shndx: SHN_UNDEF
            words(&mut dynsym, &[0, 0]); // st_value, st_size
            dynstr.extend(name.as_bytes());
            dynstr.push(0);
        }
        let mut entries = Vec::new();
        let names = libraries.iter().map(|name| (DT_NEEDED, name.as_bytes()));
        for (tag, name) in names.chain((!libraries.is_empty()).then_some((DT_RUNPATH, ORIGIN))) {
            entries.push((tag, len(&dynstr)));
            dynstr.extend(name);
            dynstr.push(0);
        }
        // One bucket holding every symbol in one chain: 1, 2, ..., n
        let symbols = u32::try_from(imports.len() + 1).unwrap_or(0);
        let mut hash = Vec::new();
        for word in [1, symbols, 1, 0].into_iter().chain(2..symbols).chain([0]) {
            hash.extend(u32::to_le_bytes(word));
        }
        let interp = align(at, RODATA_ALIGN);
        let hash_at = align(interp + len(machine.interp), RODATA_ALIGN);
        let dynsym_at = align(hash_at + len(&hash), RODATA_ALIGN);
        let dynstr_at = dynsym_at + len(&dynsym);
        let rela_at = align(dynstr_at + len(&dynstr), RODATA_ALIGN);
        let dynamic_at = align(rela_at + RELA_SIZE * imports.len() as u64, machine.page);
        let got_at = dynamic_at + DYN_SIZE * (DYN_ENTRIES + entries.len() as u64);
        Self {
            machine,
            interp,
            hash,
            hash_at,
            dynsym,
            dynsym_at,
            dynstr,
            dynstr_at,
            libraries: entries,
            rela_at,
            dynamic_at,
            got_at,
            got_end: got_at + 8 * imports.len() as u64,
            count: imports.len(),
        }
    }

    fn rodata_end(&self) -> u64 {
        self.rela_at + RELA_SIZE * self.count as u64
    }

    // .interp through .got; .dynsym is section 7 and .dynstr section 8
    fn sections(&self) -> [Section; 7] {
        let rw = SHF_ALLOC | SHF_WRITE;
        let n = self.count as u64;
        [
            (
                ".interp",
                SHT_PROGBITS,
                SHF_ALLOC,
                (self.interp, len(self.machine.interp)),
                1,
                0,
                0,
                0,
            ),
            (
                ".hash",
                SHT_HASH,
                SHF_ALLOC,
                (self.hash_at, len(&self.hash)),
                8,
                7,
                0,
                4,
            ),
            (
                ".dynsym",
                SHT_DYNSYM,
                SHF_ALLOC,
                (self.dynsym_at, len(&self.dynsym)),
                8,
                8,
                1,
                SYM_SIZE,
            ),
            (
                ".dynstr",
                SHT_STRTAB,
                SHF_ALLOC,
                (self.dynstr_at, len(&self.dynstr)),
                1,
                0,
                0,
                0,
            ),
            (
                ".rela.dyn",
                SHT_RELA,
                SHF_ALLOC,
                (self.rela_at, RELA_SIZE * n),
                8,
                7,
                0,
                RELA_SIZE,
            ),
            (
                ".dynamic",
                SHT_DYNAMIC,
                rw,
                (self.dynamic_at, self.got_at - self.dynamic_at),
                8,
                8,
                0,
                DYN_SIZE,
            ),
            (".got", SHT_PROGBITS, rw, (self.got_at, 8 * n), 8, 0, 0, 8),
        ]
    }

    fn rela(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..self.count as u64 {
            words(
                &mut out,
                &[
                    BASE + self.got_at + 8 * i,
                    ((i + 1) << 32) | self.machine.glob_dat,
                    0,
                ],
            );
        }
        out
    }

    fn dynamic(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let entries = [
            (DT_HASH, BASE + self.hash_at),
            (DT_STRTAB, BASE + self.dynstr_at),
            (DT_SYMTAB, BASE + self.dynsym_at),
            (DT_STRSZ, len(&self.dynstr)),
            (DT_SYMENT, SYM_SIZE),
            (DT_RELA, BASE + self.rela_at),
            (DT_RELASZ, RELA_SIZE * self.count as u64),
            (DT_RELAENT, RELA_SIZE),
            (DT_FLAGS, DF_BIND_NOW),
            (DT_FLAGS_1, DF_1_NOW),
            (0, 0), // DT_NULL
        ];
        let needed = [(DT_NEEDED, 1)].into_iter().chain(self.libraries.clone());
        for (tag, value) in needed.chain(entries) {
            words(&mut out, &[tag, value]);
        }
        out
    }
}

/// File offsets of each part; a loaded part's address is `BASE` plus its offset.
struct Layout {
    machine: Machine,
    entry: u64,
    text_start: u64,
    text_end: u64,
    rodata_start: u64,
    /// The end of the rodata blocks; a dynamic image's tables follow.
    rodata_end: u64,
    /// The `.bss` start (page-aligned, past the file's loaded bytes) and size.
    bss_start: u64,
    bss_size: u64,
    /// Past the loaded and the debug bytes.
    shstrtab_start: u64,
    shoff: u64,
    dynamic: Option<Imports>,
}

// (sh_name text, sh_type, sh_flags, (offset, size), sh_addralign, sh_link, sh_info, sh_entsize)
type Section = (&'static str, u32, u64, (u64, u64), u64, u32, u32, u64);

impl Layout {
    // ELF header, then the program headers
    fn headers(&self, shnum: usize) -> Vec<u8> {
        let mut out = b"\x7fELF\x02\x01\x01".to_vec(); // ELFCLASS64, ELFDATA2LSB, EV_CURRENT
        out.resize(16, 0);
        out.extend(ET_EXEC.to_le_bytes());
        out.extend(self.machine.em.to_le_bytes());
        out.extend(1u32.to_le_bytes()); // e_version
        words(&mut out, &[BASE + self.entry, EHDR_SIZE, self.shoff]); // e_entry, e_phoff, e_shoff
        out.extend(0u32.to_le_bytes()); // e_flags
        let segments = self.segments();
        // e_ehsize, e_phentsize, e_phnum, e_shentsize, e_shnum, e_shstrndx
        for half in [
            EHDR_SIZE,
            PHDR_SIZE,
            segments.len() as u64,
            SHDR_SIZE,
            shnum as u64,
            3,
        ] {
            out.extend(u16::try_from(half).unwrap_or(u16::MAX).to_le_bytes());
        }
        for (kind, flags, offset, filesz, memsz, align) in segments {
            out.extend(kind.to_le_bytes());
            out.extend(flags.to_le_bytes());
            let addr = if kind == PT_GNU_STACK {
                0
            } else {
                BASE + offset
            };
            words(&mut out, &[offset, addr, addr, filesz, memsz, align]); // p_paddr = p_vaddr
        }
        out
    }

    // (p_type, p_flags, p_offset, p_filesz, p_memsz, p_align); p_vaddr is BASE + p_offset
    fn segments(&self) -> Vec<(u32, u32, u64, u64, u64, u64)> {
        let page = self.machine.page;
        let text = (PT_LOAD, PF_R | PF_X, 0, self.text_end, self.text_end, page);
        let rodata_size = self.file_end_of_rodata() - self.rodata_start;
        let rodata = (
            PT_LOAD,
            PF_R,
            self.rodata_start,
            rodata_size,
            rodata_size,
            page,
        );
        let bss = (PT_LOAD, PF_R | PF_W, self.bss_start, 0, self.bss_size, page);
        let stack = (PT_GNU_STACK, PF_R | PF_W, 0, 0, 0, 16);
        let Some(d) = &self.dynamic else {
            return vec![text, rodata, bss, stack];
        };
        let interp = len(self.machine.interp);
        let filesz = d.got_end - d.dynamic_at;
        // ld.so rounds the RELRO end down to a page, so it covers the whole page
        let memsz = align(d.got_end, page) - d.dynamic_at;
        let dyn_size = d.got_at - d.dynamic_at;
        vec![
            (PT_INTERP, PF_R, d.interp, interp, interp, 1),
            text,
            rodata,
            (PT_LOAD, PF_R | PF_W, d.dynamic_at, filesz, memsz, page),
            bss,
            (PT_DYNAMIC, PF_R | PF_W, d.dynamic_at, dyn_size, dyn_size, 8),
            (PT_GNU_RELRO, PF_R, d.dynamic_at, filesz, memsz, 1),
            stack,
        ]
    }

    fn file_end_of_rodata(&self) -> u64 {
        self.dynamic
            .as_ref()
            .map_or(self.rodata_end, Imports::rodata_end)
    }

    // null, .text, .rodata, .shstrtab, .bss, then the dynamic sections
    fn sections(&self) -> Vec<Section> {
        let text = (self.text_start, self.text_end - self.text_start);
        let rodata = (self.rodata_start, self.rodata_end - self.rodata_start);
        let bss = (self.bss_start, self.bss_size);
        let mut sections: Vec<Section> = vec![
            ("", 0, 0, (0, 0), 0, 0, 0, 0),
            (
                ".text",
                SHT_PROGBITS,
                SHF_ALLOC | SHF_EXECINSTR,
                text,
                FUNCTION_ALIGN,
                0,
                0,
                0,
            ),
            (
                ".rodata",
                SHT_PROGBITS,
                SHF_ALLOC,
                rodata,
                RODATA_ALIGN,
                0,
                0,
                0,
            ),
            (
                ".shstrtab",
                SHT_STRTAB,
                0,
                (self.shstrtab_start, 0),
                1,
                0,
                0,
                0,
            ),
            (
                ".bss",
                SHT_NOBITS,
                SHF_ALLOC | SHF_WRITE,
                bss,
                BSS_WORD,
                0,
                0,
                0,
            ),
        ];
        sections.extend(self.dynamic.iter().flat_map(Imports::sections));
        sections
    }
}

// `.symtab`'s and `.strtab`'s bytes: the null symbol, then each function, all global
fn symtab(functions: &[Encoded], offsets: &[u64]) -> (Vec<u8>, Vec<u8>) {
    let mut symtab = vec![0; 24];
    let mut strtab = b"\0".to_vec();
    for (function, offset) in functions.iter().zip(offsets) {
        symtab.extend(u32::try_from(strtab.len()).unwrap_or(0).to_le_bytes());
        symtab.extend([STB_GLOBAL_STT_FUNC, 0]); // st_info, st_other
        symtab.extend(1u16.to_le_bytes()); // st_shndx: .text
        words(&mut symtab, &[BASE + offset, len(&function.bytes)]);
        strtab.extend(function.name.as_bytes());
        strtab.push(0);
    }
    (symtab, strtab)
}

// `.symtab`, `.strtab`, and `.debug_line`, and their bytes, which start at file offset `start`,
// a multiple of 8. `.symtab` is section `first`.
fn debug_sections(
    functions: &[Encoded],
    offsets: &[u64],
    files: &[&str],
    start: u64,
    first: u32,
) -> Result<(Vec<Section>, Vec<u8>), String> {
    let (mut image, strtab) = symtab(functions, offsets);
    let placed = offsets.iter().map(|at| BASE + at).zip(functions);
    let lines = dwarf::debug_line(files, placed)?;
    let symtab = (start, len(&image));
    let strtab_range = (start + len(&image), len(&strtab));
    image.extend(strtab);
    let lines_range = (start + len(&image), len(&lines));
    image.extend(lines);
    let sections = vec![
        (".symtab", SHT_SYMTAB, 0, symtab, 8, first + 1, 1, SYM_SIZE),
        (".strtab", SHT_STRTAB, 0, strtab_range, 1, 0, 0, 0),
        (".debug_line", SHT_PROGBITS, 0, lines_range, 1, 0, 0, 0),
    ];
    Ok((sections, image))
}

// `.shstrtab`'s bytes and each section's name offset in it
fn shstrtab(sections: &[Section]) -> (Vec<u8>, Vec<u32>) {
    let mut bytes = b"\0".to_vec();
    let mut names = Vec::new();
    for (name, ..) in sections {
        if name.is_empty() {
            names.push(0);
        } else {
            names.push(u32::try_from(bytes.len()).unwrap_or(0));
            bytes.extend(name.as_bytes());
            bytes.push(0);
        }
    }
    (bytes, names)
}

fn section_headers(sections: &[Section], names: &[u32], shstrtab_size: u64) -> Vec<u8> {
    let mut out = Vec::new();
    for ((name, kind, flags, (offset, size), align, link, info, entsize), &at) in
        sections.iter().zip(names)
    {
        let size = if *name == ".shstrtab" {
            shstrtab_size
        } else {
            *size
        };
        let addr = if flags & SHF_ALLOC == 0 {
            0
        } else {
            BASE + offset
        };
        out.extend(at.to_le_bytes());
        out.extend(kind.to_le_bytes());
        words(&mut out, &[*flags, addr, *offset, size]);
        out.extend(link.to_le_bytes());
        out.extend(info.to_le_bytes());
        words(&mut out, &[*align, *entsize]);
    }
    out
}

/// Lays out `functions` (the first is rt0, the entry), `rodata`, and the zeroed 8-byte `bss`
/// words for `arch`, resolves every relocation, and returns the file image. Each of `imports` (a
/// function of `libc.so.6` or of `libraries`, the file names of the host adapters) gets an import slot
/// named by [`slot`]; no imports is a static image.
/// `debug` holds the paths that the functions' line maps index, for a debug image.
///
/// # Errors
/// An internal error for no functions, an undefined or duplicate symbol, or a displacement
/// that does not fit its field.
#[allow(clippy::too_many_lines)]
pub fn link(
    arch: Arch,
    functions: &[Encoded],
    rodata: &[RoData],
    bss: &[String],
    imports: &[&str],
    libraries: &[String],
    debug: Option<&[&str]>,
) -> Result<Vec<u8>, String> {
    let machine = machine(arch)?;
    let page = machine.page;
    let slots: Vec<String> = imports.iter().map(|name| slot(name)).collect();
    let mut symbols: HashMap<&str, u64> = HashMap::new();
    let phnum = if imports.is_empty() {
        PHNUM
    } else {
        PHNUM_DYNAMIC
    };
    let text_start = align(EHDR_SIZE + phnum * PHDR_SIZE, FUNCTION_ALIGN);
    let mut function_offsets = Vec::new();
    let mut at = text_start;
    for function in functions {
        at = align(at, FUNCTION_ALIGN);
        define(&mut symbols, &function.name, at)?;
        function_offsets.push(at);
        at += len(&function.bytes);
    }
    let text_end = at;
    let rodata_start = align(text_end, page);
    let mut rodata_offsets = Vec::new();
    at = rodata_start;
    for block in rodata {
        at = align(at, RODATA_ALIGN);
        define(&mut symbols, &block.name, at)?;
        rodata_offsets.push(at);
        at += len(&block.bytes);
    }
    let rodata_end = at;
    let dynamic =
        (!imports.is_empty()).then(|| Imports::new(machine, imports, libraries, rodata_end));
    if let Some(d) = &dynamic {
        for (i, name) in slots.iter().enumerate() {
            define(&mut symbols, name, d.got_at + 8 * i as u64)?;
        }
    }
    let file_end = dynamic.as_ref().map_or(rodata_end, |d| d.got_end);
    let bss_start = align(file_end, page);
    for (i, name) in bss.iter().enumerate() {
        define(&mut symbols, name, bss_start + BSS_WORD * i as u64)?;
    }
    let debug_start = align(file_end, 8);
    // The debug sections follow the null section and the others
    let first = if dynamic.is_some() { 5 + 7 } else { 5 };
    let debug = debug
        .map(|files| debug_sections(functions, &function_offsets, files, debug_start, first))
        .transpose()?;
    let mut layout = Layout {
        machine,
        entry: *function_offsets
            .first()
            .ok_or("internal error: nothing to link; rt0 must come first")?,
        text_start,
        text_end,
        rodata_start,
        rodata_end,
        bss_start,
        bss_size: BSS_WORD * bss.len() as u64,
        shstrtab_start: debug
            .as_ref()
            .map_or(file_end, |(_, bytes)| debug_start + len(bytes)),
        shoff: 0,
        dynamic,
    };
    let mut sections = layout.sections();
    sections.extend(debug.iter().flat_map(|(sections, _)| sections));
    let (shstrtab, names) = shstrtab(&sections);
    layout.shoff = align(layout.shstrtab_start + len(&shstrtab), 8);

    let mut image = layout.headers(sections.len());
    for (function, &offset) in functions.iter().zip(&function_offsets) {
        pad(
            &mut image,
            offset,
            if offset == text_start {
                0
            } else {
                machine.fill
            },
        );
        image.extend(relocate(function, offset, &symbols)?);
    }
    for (block, &offset) in rodata.iter().zip(&rodata_offsets) {
        pad(&mut image, offset, 0);
        image.extend(&block.bytes);
    }
    pad(&mut image, layout.rodata_end, 0);
    if let Some(d) = &layout.dynamic {
        for (offset, bytes) in [
            (d.interp, machine.interp.to_vec()),
            (d.hash_at, d.hash.clone()),
            (d.dynsym_at, d.dynsym.clone()),
            (d.dynstr_at, d.dynstr.clone()),
            (d.rela_at, d.rela()),
            (d.dynamic_at, d.dynamic()),
        ] {
            pad(&mut image, offset, 0);
            image.extend(bytes);
        }
        // The slots are zero in the file; ld.so fills them
        pad(&mut image, d.got_end, 0);
    }
    if let Some((_, bytes)) = &debug {
        pad(&mut image, debug_start, 0);
        image.extend(bytes);
    }
    image.extend(&shstrtab);
    pad(&mut image, layout.shoff, 0);
    image.extend(section_headers(&sections, &names, len(&shstrtab)));
    Ok(image)
}

/// The symbols that the shared library `library` exports, or `None` when it is not one for `arch`.
/// It finds them through the section headers, which every linker writes and `strip` keeps.
#[must_use]
pub fn exports(arch: Arch, library: &[u8]) -> Option<HashSet<&str>> {
    let slice = |at: u64, size: u64| {
        let at = usize::try_from(at).ok()?;
        library.get(at..at.checked_add(usize::try_from(size).ok()?)?)
    };
    let half = |at: u64| Some(u16::from_le_bytes(slice(at, 2)?.try_into().ok()?));
    let word = |at: u64| Some(u32::from_le_bytes(slice(at, 4)?.try_into().ok()?));
    let long = |at: u64| Some(u64::from_le_bytes(slice(at, 8)?.try_into().ok()?));
    // ELFCLASS64, ELFDATA2LSB; e_type, e_machine
    if slice(0, 6)? != b"\x7fELF\x02\x01"
        || half(16)? != ET_DYN
        || half(18)? != machine(arch).ok()?.em
    {
        return None;
    }
    let (shoff, shnum) = (long(40)?, u64::from(half(60)?));
    let section = |index: u64| {
        let at = shoff.checked_add(index.checked_mul(SHDR_SIZE)?)?;
        slice(at, SHDR_SIZE).map(|_| at)
    };
    let dynsym = (0..shnum)
        .filter_map(section)
        .find(|at| word(at + 4) == Some(SHT_DYNSYM))?;
    // sh_offset, sh_size, and the string table in sh_link
    let symbols = slice(long(dynsym + 24)?, long(dynsym + 32)?)?;
    let strings = section(word(dynsym + 40)?.into())?;
    let strings = slice(long(strings + 24)?, long(strings + 32)?)?;
    let exported = |symbol: &&[u8]| {
        let bind = symbol[4] >> 4;
        let undefined = symbol[6..8] == [0, 0];
        (bind == STB_GLOBAL || bind == STB_WEAK) && !undefined
    };
    let name = |symbol: &[u8]| {
        let at = u32::from_le_bytes(symbol.first_chunk().copied()?);
        let name = strings.get(usize::try_from(at).ok()?..)?;
        let name = &name[..name.iter().position(|&byte| byte == 0)?];
        std::str::from_utf8(name).ok()
    };
    let symbols = symbols
        .as_chunks::<SYM_BYTES>()
        .0
        .iter()
        .map(|symbol| &symbol[..]);
    Some(symbols.filter(exported).filter_map(name).collect())
}

/// Writes `image` to `path` with mode `0755`.
///
/// # Errors
/// The I/O error from writing the file or setting its mode.
pub fn write_executable(path: &std::path::Path, image: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, image)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::arch::Reloc;

    fn function(name: &str, sym: &str) -> Encoded {
        Encoded {
            name: name.to_owned(),
            bytes: vec![0x48, 0x8d, 0x35, 0, 0, 0, 0],
            relocs: vec![Reloc::Pcrel32 {
                at: 3,
                sym: sym.to_owned(),
                off: 0,
            }],
            line_map: vec![],
        }
    }

    #[test]
    fn an_undefined_symbol_is_an_internal_error() {
        assert_eq!(
            link(
                Arch::Amd64,
                &[function("rt0", "missing")],
                &[],
                &[],
                &[],
                &[],
                None
            ),
            Err("internal error: `rt0` refers to undefined symbol `missing`".to_owned())
        );
    }

    #[test]
    fn a_duplicate_symbol_is_an_internal_error() {
        let block = RoData {
            name: "rt0".to_owned(),
            bytes: vec![1],
        };
        assert_eq!(
            link(
                Arch::Amd64,
                &[function("rt0", "rt0")],
                &[block],
                &[],
                &[],
                &[],
                None
            ),
            Err("internal error: symbol `rt0` is defined twice".to_owned())
        );
    }

    #[test]
    fn a_pcrel32_is_measured_from_the_end_of_its_field() {
        let image = link(
            Arch::Amd64,
            &[function("rt0", "rt0")],
            &[],
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        // rt0 refers to its own start: -(3 + 4)
        let at = usize::try_from(align(EHDR_SIZE + PHNUM * PHDR_SIZE, FUNCTION_ALIGN)).unwrap() + 3;
        assert_eq!(image[at..at + 4], (-7i32).to_le_bytes());
    }

    #[test]
    fn bss_words_follow_rodata_on_a_new_page() {
        let block = RoData {
            name: "r".to_owned(),
            bytes: vec![1; 8],
        };
        let image = link(
            Arch::Amd64,
            &[function("rt0", "w1")],
            &[block],
            &["w0".to_owned(), "w1".to_owned()],
            &[],
            &[],
            None,
        )
        .unwrap();
        // rodata is at 0x1000, so .bss is at 0x2000 and w1 at 0x2008
        let at = usize::try_from(align(EHDR_SIZE + PHNUM * PHDR_SIZE, FUNCTION_ALIGN)).unwrap();
        let disp = i32::from_le_bytes(image[at + 3..at + 7].try_into().unwrap());
        let end = BASE + u64::try_from(at + 7).unwrap();
        assert_eq!(end.wrapping_add_signed(disp.into()), BASE + 0x2008);
    }

    #[test]
    fn an_import_slot_is_a_got_word_on_the_page_after_rodata() {
        let image = link(
            Arch::Amd64,
            &[function("rt0", "got.write")],
            &[],
            &[],
            &["_exit", "write"],
            &[],
            None,
        )
        .unwrap();
        // rodata (empty, then the import tables) is at 0x1000; .dynamic opens 0x2000 and
        // .got follows its 12 entries, so the second slot is at 0x2000 + 192 + 8
        let at =
            usize::try_from(align(EHDR_SIZE + PHNUM_DYNAMIC * PHDR_SIZE, FUNCTION_ALIGN)).unwrap();
        let disp = i32::from_le_bytes(image[at + 3..at + 7].try_into().unwrap());
        let end = BASE + u64::try_from(at + 7).unwrap();
        assert_eq!(
            end.wrapping_add_signed(disp.into()),
            BASE + 0x2000 + 192 + 8
        );
    }

    // An image with one import slot, `write`, and the libraries `names`
    fn dynamic(names: &[&str]) -> Vec<u8> {
        let libraries: Vec<String> = names.iter().map(|&name| name.to_owned()).collect();
        let rt0 = [function("rt0", "got.write")];
        link(Arch::Amd64, &rt0, &[], &[], &["write"], &libraries, None).unwrap()
    }

    #[test]
    fn adapters_follow_libc_and_add_a_runpath() {
        // `.dynamic` opens 0x2000: (tag, value) pairs up to `DT_NULL`
        let entries = |image: &[u8]| -> Vec<(u64, u64)> {
            image[0x2000..]
                .as_chunks::<8>()
                .0
                .iter()
                .map(|word| u64::from_le_bytes(*word))
                .collect::<Vec<_>>()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[tag, value]| (tag, value))
                .take_while(|&(tag, _)| tag != 0)
                .collect()
        };
        let image = dynamic(&["liba.so", "libb.so"]);
        let entries_of = entries(&image);
        let strings = entries_of.iter().find(|(tag, _)| *tag == DT_STRTAB);
        let text = |at: u64| {
            let at = usize::try_from(strings.unwrap().1 - BASE + at).unwrap();
            let end = image[at..].iter().position(|&byte| byte == 0).unwrap();
            std::str::from_utf8(&image[at..at + end]).unwrap()
        };
        let named: Vec<(u64, &str)> = entries_of
            .iter()
            .filter(|(tag, _)| [DT_NEEDED, DT_RUNPATH].contains(tag))
            .map(|&(tag, at)| (tag, text(at)))
            .collect();
        assert_eq!(
            named,
            [
                (DT_NEEDED, "libc.so.6"),
                (DT_NEEDED, "liba.so"),
                (DT_NEEDED, "libb.so"),
                (DT_RUNPATH, "$ORIGIN")
            ]
        );
        assert_eq!(entries_of.len(), 14);
        assert_eq!(entries(&dynamic(&[])).len(), 11);
    }

    // `image` as a shared library that defines `write`
    fn library() -> Vec<u8> {
        let mut image = dynamic(&[]);
        image[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
        let name = image.windows(7).position(|w| w == b"\0write\0").unwrap();
        let strings = image
            .windows(12)
            .position(|w| w == b"\0libc.so.6\0w")
            .unwrap();
        let at = u32::try_from(name + 1 - strings).unwrap().to_le_bytes();
        let symbol = [&at[..], &[STB_GLOBAL_STT_FUNC, 0, 0, 0]].concat();
        let symbol = image.windows(8).position(|w| w == symbol).unwrap();
        image[symbol + 6] = 1; // st_shndx: defined
        image
    }

    #[test]
    fn exports_are_the_defined_symbols_of_a_library_for_the_architecture() {
        let image = library();
        assert_eq!(exports(Arch::Amd64, &image), Some(HashSet::from(["write"])));
        assert_eq!(exports(Arch::Arm64, &image), None);
        assert_eq!(exports(Arch::Wasm32, &image), None);
        // An executable, and a library that only imports `write`
        let mut other = dynamic(&[]);
        assert_eq!(exports(Arch::Amd64, &other), None);
        other[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
        assert_eq!(exports(Arch::Amd64, &other), Some(HashSet::new()));
    }

    // Any file can be named on the command line
    #[test]
    fn a_damaged_library_is_no_panic() {
        let image = library();
        for end in 0..image.len() {
            let _ = exports(Arch::Amd64, &image[..end]);
        }
        for at in 0..image.len() {
            for byte in [0, 0x7f, 0xff] {
                let mut image = image.clone();
                image[at] = byte;
                let _ = exports(Arch::Amd64, &image);
            }
        }
    }
}

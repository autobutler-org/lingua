//! Builds `tests/e2e/hello.lf` into a linux/amd64 ELF, static and `--dynamic`, and checks the
//! container fields. Running it is the end-to-end harness's job (`tests/e2e.rs`).

use lingua::build::{self, Link, lir::text_block};

const BASE: u64 = 0x40_0000;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const PT_GNU_STACK: u32 = 0x6474_e551;
const PT_GNU_RELRO: u32 = 0x6474_e552;

fn image(link: Link) -> Vec<u8> {
    let hello = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e/hello.lf");
    let program = build::check(&[hello], &lingua::check::Options::default()).unwrap();
    build::build_tir(&program, link, build::Profile::Debug).unwrap()
}

fn hello_image() -> Vec<u8> {
    image(Link::Static)
}

fn u16_at(image: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(image[at..at + 2].try_into().unwrap())
}

fn u32_at(image: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(image[at..at + 4].try_into().unwrap())
}

fn u64_at(image: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(image[at..at + 8].try_into().unwrap())
}

struct Phdr {
    kind: u32,
    flags: u32,
    offset: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
}

fn phdrs(image: &[u8]) -> Vec<Phdr> {
    let phoff = usize::try_from(u64_at(image, 0x20)).unwrap();
    assert_eq!(u16_at(image, 0x36), 56, "e_phentsize");
    (0..usize::from(u16_at(image, 0x38)))
        .map(|i| {
            let at = phoff + 56 * i;
            Phdr {
                kind: u32_at(image, at),
                flags: u32_at(image, at + 4),
                offset: u64_at(image, at + 8),
                vaddr: u64_at(image, at + 16),
                filesz: u64_at(image, at + 32),
                memsz: u64_at(image, at + 40),
            }
        })
        .collect()
}

#[test]
fn hello_is_a_static_amd64_exec() {
    let image = hello_image();

    assert_eq!(&image[..4], b"\x7fELF");
    assert_eq!(image[4], 2, "ELFCLASS64");
    assert_eq!(image[5], 1, "ELFDATA2LSB");
    assert_eq!(u16_at(&image, 0x10), 2, "ET_EXEC");
    assert_eq!(u16_at(&image, 0x12), 62, "EM_X86_64");

    let phdrs = phdrs(&image);
    let kinds: Vec<u32> = phdrs.iter().map(|phdr| phdr.kind).collect();
    assert_eq!(kinds, [PT_LOAD, PT_LOAD, PT_LOAD, PT_GNU_STACK]);
    for dynamic in [PT_INTERP, PT_DYNAMIC, PT_GNU_RELRO] {
        assert!(
            !kinds.contains(&dynamic),
            "a static build has no {dynamic:#x}"
        );
    }

    let (text, rodata, data, stack) = (&phdrs[0], &phdrs[1], &phdrs[2], &phdrs[3]);
    assert_eq!(
        (text.flags, text.offset, text.vaddr),
        (5, 0, BASE),
        "text R+X at the base"
    );
    assert_eq!(rodata.flags, 4, "rodata R");
    assert_eq!(stack.flags, 6, "stack R+W, not executable");
    assert_eq!(data.flags, 6, ".bss R+W");
    assert_eq!(
        (data.filesz, data.memsz),
        (0, 32),
        "four .bss words, no file bytes"
    );
    assert_eq!(data.vaddr % 0x1000, 0);
    assert!(rodata.vaddr + rodata.memsz <= data.vaddr);
    for load in [text, rodata] {
        assert_eq!(load.vaddr % 0x1000, load.offset % 0x1000);
        assert_eq!(load.filesz, load.memsz);
    }
    assert!(text.offset + text.filesz <= rodata.offset);

    let entry = u64_at(&image, 0x18);
    assert!((text.vaddr..text.vaddr + text.filesz).contains(&entry));
    assert_eq!(entry % 16, 0, "functions are 16-byte aligned");

    // The message is a Text block (length, then bytes) in rodata
    let rodata_bytes = &image[usize::try_from(rodata.offset).unwrap()..]
        [..usize::try_from(rodata.filesz).unwrap()];
    let block = text_block("str.0", "hello, world").bytes;
    assert!(
        rodata_bytes
            .windows(block.len())
            .any(|window| window == block),
        "rodata holds the hello Text block"
    );
}

#[test]
fn linking_is_reproducible() {
    assert_eq!(hello_image(), hello_image());
    assert_eq!(image(Link::Dynamic), image(Link::Dynamic));
}

const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_STRTAB: u64 = 5;
const DT_SYMTAB: u64 = 6;
const DT_RELA: u64 = 7;
const DT_RELASZ: u64 = 8;
const DT_RELAENT: u64 = 9;
const DT_JMPREL: u64 = 23;
const DT_FLAGS: u64 = 30;
const DT_FLAGS_1: u64 = 0x6fff_fffb;
const DF_BIND_NOW: u64 = 8;
const DF_1_NOW: u64 = 1;
const R_X86_64_GLOB_DAT: u64 = 6;

// The file offset of virtual address `vaddr`, through the PT_LOAD that maps it from the file
fn file_at(phdrs: &[Phdr], vaddr: u64) -> usize {
    let load = phdrs
        .iter()
        .find(|p| p.kind == PT_LOAD && (p.vaddr..p.vaddr + p.filesz).contains(&vaddr))
        .unwrap_or_else(|| panic!("{vaddr:#x} is not in a file-backed PT_LOAD"));
    usize::try_from(load.offset + (vaddr - load.vaddr)).unwrap()
}

fn c_string(image: &[u8], at: usize) -> &str {
    let end = image[at..].iter().position(|&b| b == 0).unwrap();
    std::str::from_utf8(&image[at..at + end]).unwrap()
}

#[test]
fn a_dynamic_build_loads_libc_through_the_got() {
    let image = image(Link::Dynamic);
    assert_eq!(u16_at(&image, 0x10), 2, "still ET_EXEC");
    let phdrs = phdrs(&image);
    let kinds: Vec<u32> = phdrs.iter().map(|phdr| phdr.kind).collect();
    assert_eq!(kinds[0], PT_INTERP, "PT_INTERP precedes every PT_LOAD");
    let one = |kind: u32| {
        let found: Vec<&Phdr> = phdrs.iter().filter(|p| p.kind == kind).collect();
        assert_eq!(found.len(), 1, "one {kind:#x}");
        found[0]
    };

    let interp = one(PT_INTERP);
    let at = usize::try_from(interp.offset).unwrap();
    assert_eq!(
        &image[at..at + usize::try_from(interp.filesz).unwrap()],
        b"/lib64/ld-linux-x86-64.so.2\0"
    );

    // The dynamic table
    let dynamic = one(PT_DYNAMIC);
    let mut entries = Vec::new();
    let mut at = file_at(&phdrs, dynamic.vaddr);
    loop {
        let (tag, value) = (u64_at(&image, at), u64_at(&image, at + 8));
        if tag == DT_NULL {
            break;
        }
        entries.push((tag, value));
        at += 16;
    }
    let value = |tag: u64| {
        entries
            .iter()
            .find(|(t, _)| *t == tag)
            .map_or_else(|| panic!("no dynamic tag {tag}"), |(_, v)| *v)
    };
    let strtab = file_at(&phdrs, value(DT_STRTAB));
    let needed: Vec<&str> = entries
        .iter()
        .filter(|(tag, _)| *tag == DT_NEEDED)
        .map(|(_, name)| c_string(&image, strtab + usize::try_from(*name).unwrap()))
        .collect();
    assert_eq!(needed, ["libc.so.6"]);
    assert_eq!(value(DT_FLAGS) & DF_BIND_NOW, DF_BIND_NOW);
    assert_eq!(value(DT_FLAGS_1) & DF_1_NOW, DF_1_NOW);
    assert!(
        entries.iter().all(|(tag, _)| *tag != DT_JMPREL),
        "no PLT relocations"
    );

    // One GLOB_DAT per import, each naming an undefined global function, each in RELRO
    let relro = one(PT_GNU_RELRO);
    let symtab = file_at(&phdrs, value(DT_SYMTAB));
    let rela = file_at(&phdrs, value(DT_RELA));
    assert_eq!(value(DT_RELAENT), 24);
    let count = usize::try_from(value(DT_RELASZ) / 24).unwrap();
    let mut imported: Vec<&str> = (0..count)
        .map(|i| {
            let at = rela + 24 * i;
            let (offset, info) = (u64_at(&image, at), u64_at(&image, at + 8));
            assert_eq!(info & 0xffff_ffff, R_X86_64_GLOB_DAT);
            assert_eq!(offset % 8, 0, "8-byte slot");
            assert!(
                (relro.vaddr..relro.vaddr + relro.memsz).contains(&offset)
                    && offset + 8 <= relro.vaddr + relro.memsz,
                "slot {offset:#x} is under PT_GNU_RELRO"
            );
            let sym = symtab + 24 * usize::try_from(info >> 32).unwrap();
            assert_eq!(image[sym + 4], 0x12, "STB_GLOBAL STT_FUNC");
            assert_eq!(u16_at(&image, sym + 6), 0, "undefined");
            c_string(
                &image,
                strtab + usize::try_from(u32_at(&image, sym)).unwrap(),
            )
        })
        .collect();
    imported.sort_unstable();
    assert_eq!(
        imported,
        [
            "_exit",
            "clock_gettime",
            "getpid",
            "gettid",
            "mmap",
            "munmap",
            "sched_getaffinity",
            "write"
        ]
    );
    // RELRO ends on a page boundary, because ld.so rounds its end down
    assert_eq!((relro.vaddr + relro.memsz) % 0x1000, 0);
    assert_eq!(relro.vaddr % 0x1000, 0);

    // The static layout's other segments are still there
    assert!(kinds.contains(&PT_GNU_STACK));
    let writable: Vec<&Phdr> = phdrs
        .iter()
        .filter(|p| p.kind == PT_LOAD && p.flags & 2 != 0)
        .collect();
    assert!(
        writable
            .iter()
            .any(|p| p.vaddr <= relro.vaddr && relro.vaddr + relro.memsz <= p.vaddr + p.memsz),
        "RELRO is inside a writable PT_LOAD"
    );
}

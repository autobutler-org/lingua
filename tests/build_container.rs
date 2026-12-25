//! Builds linux/arm64 ELF images, static and `--dynamic`, from any host and parses the
//! container back: `EM_AARCH64`, 64 KiB segment alignment, `PT_INTERP`, the
//! `R_AARCH64_GLOB_DAT` import slots, and resolved `ADRP`/`ADD`/`LDR`/`BL` fields. On a
//! linux/arm64 host the end-to-end fixtures in `tests/e2e` also run, both link modes.

use lingua::build::{self, Link, Target};

const BASE: u64 = 0x40_0000;
const PAGE: u64 = 0x1_0000;
const EM_AARCH64: u16 = 183;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const PT_GNU_STACK: u32 = 0x6474_e551;
const PT_GNU_RELRO: u32 = 0x6474_e552;
const DT_NULL: u64 = 0;
const DT_RELA: u64 = 7;
const DT_RELASZ: u64 = 8;
const R_AARCH64_GLOB_DAT: u64 = 1025;

fn image(link: Link) -> Vec<u8> {
    let hello = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e/hello.lf");
    let program = build::check(&[hello], &lingua::check::Options::default()).unwrap();
    build::build_target(&program, Target::LinuxArm64, link).unwrap()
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
    align: u64,
}

fn phdrs(image: &[u8]) -> Vec<Phdr> {
    let phoff = usize::try_from(u64_at(image, 0x20)).unwrap();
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
                align: u64_at(image, at + 48),
            }
        })
        .collect()
}

// The file offset of virtual address `vaddr`, through the PT_LOAD that maps it from the file
fn file_at(phdrs: &[Phdr], vaddr: u64) -> usize {
    let load = phdrs
        .iter()
        .find(|p| p.kind == PT_LOAD && (p.vaddr..p.vaddr + p.filesz).contains(&vaddr))
        .unwrap_or_else(|| panic!("{vaddr:#x} is not in a file-backed PT_LOAD"));
    usize::try_from(load.offset + (vaddr - load.vaddr)).unwrap()
}

fn sign_extend(value: u32, bits: u32) -> i64 {
    let shift = 64 - bits;
    (i64::from(value) << shift) >> shift
}

fn insn(image: &[u8], phdrs: &[Phdr], pc: u64) -> u32 {
    u32_at(image, file_at(phdrs, pc))
}

// The address an `ADRP` at `pc` and the lo12 instruction after it (ADD or LDR) refer to
fn adrp_target(image: &[u8], phdrs: &[Phdr], pc: u64) -> Option<u64> {
    let adrp = insn(image, phdrs, pc);
    if adrp & 0x9f00_0000 != 0x9000_0000 {
        return None;
    }
    let pages = sign_extend((((adrp >> 5) & 0x7_ffff) << 2) | ((adrp >> 29) & 3), 21);
    let page = (pc & !0xfff).checked_add_signed(pages << 12).unwrap();
    let next = insn(image, phdrs, pc + 4);
    let lo12 = u64::from((next >> 10) & 0xfff);
    match next & 0xffc0_0000 {
        0x9100_0000 => Some(page + lo12),     // ADD Xd, Xn, #imm12
        0xf940_0000 => Some(page + lo12 * 8), // LDR Xt, [Xn, #imm12 * 8]
        _ => None,
    }
}

fn bl_target(word: u32, pc: u64) -> Option<u64> {
    (word & 0xfc00_0000 == 0x9400_0000).then(|| {
        pc.checked_add_signed(sign_extend(word & 0x3ff_ffff, 26) * 4)
            .unwrap()
    })
}

fn text(phdrs: &[Phdr]) -> &Phdr {
    phdrs
        .iter()
        .find(|p| p.kind == PT_LOAD && p.flags == 5)
        .expect("an R+X PT_LOAD")
}

#[test]
fn a_static_arm64_build_is_an_aarch64_exec_with_64_kib_segments() {
    let image = image(Link::Static);
    assert_eq!(&image[..4], b"\x7fELF");
    assert_eq!(u16_at(&image, 0x10), 2, "ET_EXEC");
    assert_eq!(u16_at(&image, 0x12), EM_AARCH64);

    let phdrs = phdrs(&image);
    let kinds: Vec<u32> = phdrs.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, [PT_LOAD, PT_LOAD, PT_LOAD, PT_GNU_STACK]);
    for load in phdrs.iter().filter(|p| p.kind == PT_LOAD) {
        assert_eq!(load.align, PAGE, "64 KiB kernels need 64 KiB segments");
        assert_eq!(load.vaddr % PAGE, load.offset % PAGE);
        assert_eq!(load.vaddr % PAGE, 0);
    }
    let text = text(&phdrs);
    assert_eq!((text.offset, text.vaddr), (0, BASE));
    let entry = u64_at(&image, 0x18);
    assert!((text.vaddr..text.vaddr + text.filesz).contains(&entry));

    // rt0 opens with `MOVD RSP, X9`, then the address of rt.argp, a .bss word
    assert_eq!(insn(&image, &phdrs, entry), 0x9100_03e9, "mov x9, sp");
    let bss = phdrs
        .iter()
        .find(|p| p.kind == PT_LOAD && p.flags == 6)
        .unwrap();
    let argp = adrp_target(&image, &phdrs, entry + 4).expect("ADRP + ADD of rt.argp");
    assert!((bss.vaddr..bss.vaddr + bss.memsz).contains(&argp));
    assert_eq!(argp % 8, 0);

    // rt0's first call is rt.sys_mmap, a raw shim that starts with `MOVD $0, X0`
    let call = (entry..text.vaddr + text.filesz)
        .step_by(4)
        .find_map(|pc| bl_target(insn(&image, &phdrs, pc), pc))
        .expect("a BL in rt0");
    assert_eq!(call % 16, 0, "functions are 16-byte aligned");
    assert_eq!(insn(&image, &phdrs, call), 0xd280_0000, "movz x0, #0");
    assert!(
        (call..call + 64)
            .step_by(4)
            .any(|pc| insn(&image, &phdrs, pc) == 0xd400_0001),
        "the raw shim makes a system call"
    );
}

#[test]
fn a_dynamic_arm64_build_binds_libc_through_glob_dat_slots() {
    let image = image(Link::Dynamic);
    assert_eq!(u16_at(&image, 0x12), EM_AARCH64);
    let phdrs = phdrs(&image);
    assert_eq!(phdrs[0].kind, PT_INTERP, "PT_INTERP precedes every PT_LOAD");
    let one = |kind: u32| {
        let found: Vec<&Phdr> = phdrs.iter().filter(|p| p.kind == kind).collect();
        assert_eq!(found.len(), 1, "one {kind:#x}");
        found[0]
    };
    let interp = one(PT_INTERP);
    let at = usize::try_from(interp.offset).unwrap();
    assert_eq!(
        &image[at..at + usize::try_from(interp.filesz).unwrap()],
        b"/lib/ld-linux-aarch64.so.1\0"
    );
    for load in phdrs.iter().filter(|p| p.kind == PT_LOAD) {
        assert_eq!(load.align, PAGE);
        assert_eq!(load.vaddr % PAGE, load.offset % PAGE);
    }

    let mut entries = Vec::new();
    let mut at = file_at(&phdrs, one(PT_DYNAMIC).vaddr);
    while u64_at(&image, at) != DT_NULL {
        entries.push((u64_at(&image, at), u64_at(&image, at + 8)));
        at += 16;
    }
    let value = |tag: u64| entries.iter().find(|(t, _)| *t == tag).unwrap().1;
    let rela = file_at(&phdrs, value(DT_RELA));
    let mut slots: Vec<u64> = (0..usize::try_from(value(DT_RELASZ) / 24).unwrap())
        .map(|i| {
            let at = rela + 24 * i;
            assert_eq!(u64_at(&image, at + 8) & 0xffff_ffff, R_AARCH64_GLOB_DAT);
            u64_at(&image, at)
        })
        .collect();
    slots.sort_unstable();
    assert_eq!(slots.len(), 7);
    let relro = one(PT_GNU_RELRO);
    assert_eq!(
        (relro.vaddr + relro.memsz) % PAGE,
        0,
        "RELRO ends on a page"
    );
    assert!(
        slots
            .iter()
            .all(|slot| (relro.vaddr..relro.vaddr + relro.memsz).contains(slot))
    );

    // Every C shim loads its slot with ADRP + LDR and calls it with BLR X16
    let text = text(&phdrs);
    let mut loaded: Vec<u64> = (text.vaddr..text.vaddr + text.filesz - 8)
        .step_by(4)
        .filter(|pc| insn(&image, &phdrs, pc + 8) == 0xd63f_0200)
        .filter_map(|pc| adrp_target(&image, &phdrs, pc))
        .collect();
    loaded.sort_unstable();
    assert_eq!(loaded, slots);
}

#[test]
fn arm64_linking_is_reproducible() {
    assert_eq!(image(Link::Static), image(Link::Static));
    assert_eq!(image(Link::Dynamic), image(Link::Dynamic));
}

#[test]
fn every_e2e_fixture_builds_for_arm64() {
    for source in fixtures() {
        let program = build::check(
            std::slice::from_ref(&source),
            &lingua::check::Options::default(),
        )
        .unwrap_or_else(|err| panic!("{}: {err:?}", source.display()));
        for link in [Link::Static, Link::Dynamic] {
            build::build_target(&program, Target::LinuxArm64, link)
                .unwrap_or_else(|err| panic!("{}: {err:?}", source.display()));
        }
    }
}

fn fixtures() -> Vec<std::path::PathBuf> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e");
    let mut found: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "lf"))
        .collect();
    found.sort();
    found
}

/// The end-to-end fixtures, built through the library for linux/arm64 and run natively.
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
#[test]
fn every_e2e_fixture_runs_natively_on_arm64() {
    use std::process::Command;
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("arm64-e2e");
    let mut failures = Vec::new();
    for source in fixtures() {
        let name = source.file_stem().unwrap().to_string_lossy().into_owned();
        let program = build::check(
            std::slice::from_ref(&source),
            &lingua::check::Options::default(),
        )
        .unwrap();
        let expected = |ext: &str| std::fs::read(source.with_extension(ext)).unwrap_or_default();
        let exit: i32 = String::from_utf8_lossy(&expected("exit"))
            .trim()
            .parse()
            .unwrap_or(0);
        for (link, suffix) in [(Link::Static, "static"), (Link::Dynamic, "dynamic")] {
            let image = build::build_target(&program, Target::LinuxArm64, link).unwrap();
            let dir = root.join(suffix).join(&name);
            let _ = std::fs::remove_dir_all(&dir);
            let exe = build::write_output(&dir, &image).unwrap();
            let output = Command::new(&exe).current_dir(&dir).output().unwrap();
            // The fixtures expect linux/amd64's `Process.arch`
            let stderr = String::from_utf8_lossy(&expected("stderr")).replace("x86_64", "aarch64");
            if output.stdout != expected("stdout")
                || output.stderr != stderr.as_bytes()
                || output.status.code() != Some(exit)
            {
                failures.push(format!(
                    "{name} ({suffix}): exit {:?}, stdout {:?}, stderr {:?}",
                    output.status.code(),
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

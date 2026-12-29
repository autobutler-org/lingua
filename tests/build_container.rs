//! Builds linux/arm64 ELF images, static and `--dynamic`, from any host and parses the
//! container back: `EM_AARCH64`, 64 KiB segment alignment, `PT_INTERP`, the
//! `R_AARCH64_GLOB_DAT` import slots, and resolved `ADRP`/`ADD`/`LDR`/`BL` fields. On a
//! linux/arm64 host the end-to-end fixtures in `tests/e2e` also run, both link modes.
//!
//! The darwin/arm64 Mach-O image is parsed back the same way on every host: load commands,
//! import bindings, and the code signature's page hashes. On a darwin/arm64 host the fixtures
//! and `euler/euler.lf` also run and pass `codesign -v`.

use lingua::build::{self, Link, Profile, Target};

const PROFILES: [Profile; 2] = [Profile::Debug, Profile::Release];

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
    hello(Target::LinuxArm64, link)
}

fn hello(target: Target, link: Link) -> Vec<u8> {
    let hello = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e/hello.lf");
    let program = build::check(&[hello], &lingua::check::Options::default()).unwrap();
    build::build_target(&program, target, link, Profile::Debug).unwrap()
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
    assert_eq!(slots.len(), 8);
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
        for (target, link) in [
            (Target::LinuxArm64, Link::Static),
            (Target::LinuxArm64, Link::Dynamic),
            (Target::DarwinArm64, Link::Dynamic),
        ] {
            for profile in PROFILES {
                build::build_target(&program, target, link, profile)
                    .unwrap_or_else(|err| panic!("{} {profile:?}: {err:?}", source.display()));
            }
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

/// The end-to-end fixtures, built through the library for this arm64 host and run natively.
#[cfg(all(any(target_os = "linux", target_os = "macos"), target_arch = "aarch64"))]
#[test]
fn every_e2e_fixture_runs_natively_on_arm64() {
    use std::process::{Command, Stdio};
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("arm64-e2e");
    let builds: &[(Target, Link, &str)] = if cfg!(target_os = "macos") {
        &[(Target::DarwinArm64, Link::Dynamic, "darwin")]
    } else {
        &[
            (Target::LinuxArm64, Link::Static, "static"),
            (Target::LinuxArm64, Link::Dynamic, "dynamic"),
        ]
    };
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
        // The fixtures expect linux/amd64's `Process.os` and `Process.arch`
        let stderr = String::from_utf8_lossy(&expected("stderr"))
            .replace("x86_64", "aarch64")
            .replace("linux", std::env::consts::OS);
        for (&(target, link, suffix), profile) in builds
            .iter()
            .flat_map(|build| PROFILES.map(|profile| (build, profile)))
        {
            let image = build::build_target(&program, target, link, profile).unwrap();
            let dir = root.join(suffix).join(format!("{profile:?}")).join(&name);
            let _ = std::fs::remove_dir_all(&dir);
            let exe = build::write_output(&dir, &image).unwrap();
            let stdin = std::fs::File::open(source.with_extension("stdin"));
            let output = Command::new(&exe)
                .current_dir(&dir)
                .stdin(stdin.map_or(Stdio::null(), Stdio::from))
                .output()
                .unwrap();
            if output.stdout != expected("stdout")
                || output.stderr != stderr.as_bytes()
                || output.status.code() != Some(exit)
            {
                failures.push(format!(
                    "{name} ({suffix}, {profile:?}): {}, stdout {:?}, stderr {:?}",
                    output.status,
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            #[cfg(target_os = "macos")]
            failures.extend(codesign_error(&exe));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn codesign_error(exe: &std::path::Path) -> Option<String> {
    let output = std::process::Command::new("/usr/bin/codesign")
        .args(["-v", "--strict"])
        .arg(exe)
        .output()
        .unwrap();
    (!output.status.success()).then(|| String::from_utf8_lossy(&output.stderr).into_owned())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn euler_runs_natively_on_darwin() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("euler/euler.lf");
    let program = build::check(&[source], &lingua::check::Options::default()).unwrap();
    for profile in PROFILES {
        let image =
            build::build_target(&program, Target::DarwinArm64, Link::Dynamic, profile).unwrap();
        let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("darwin-euler")
            .join(format!("{profile:?}"));
        let exe = build::write_output(&dir, &image).unwrap();
        let output = std::process::Command::new(&exe).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{}: {stderr}", output.status);
        assert!(stderr.contains("233168"), "Problem 1's answer: {stderr}");
        assert_eq!(codesign_error(&exe), None);
    }
}

// `process_fields.lf` only checks that `parallelism` is positive, which its fallback of 1 is too
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn darwin_parallelism_is_the_active_cpu_count() {
    let source = "fn main(process: Process) -> Nothing\n  pure\n\n  log(\"{process.parallelism}\")\n  return nothing\nend fn main\n";
    let mut job = build::Job::memory("cpus", source);
    job.stop = build::Stage::Program;
    let build::Outcome::Program(program) = job.run() else {
        panic!("the program checks");
    };
    let image =
        build::build_target(&program, Target::DarwinArm64, Link::Dynamic, Profile::Debug).unwrap();
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("darwin-cpus");
    let exe = build::write_output(&dir, &image).unwrap();
    let output = std::process::Command::new(&exe).output().unwrap();
    let cpus = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.activecpu"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&cpus.stdout)
    );
}

const IMAGE_BASE: u64 = 0x1_0000_0000;
const DARWIN_PAGE: u64 = 0x4000;
const LC_SYMTAB: u32 = 0x2;
const LC_DYSYMTAB: u32 = 0xb;
const LC_LOAD_DYLIB: u32 = 0xc;
const LC_LOAD_DYLINKER: u32 = 0xe;
const LC_SEGMENT_64: u32 = 0x19;
const LC_CODE_SIGNATURE: u32 = 0x1d;
const LC_BUILD_VERSION: u32 = 0x32;
const LC_DYLD_INFO_ONLY: u32 = 0x8000_0022;
const LC_MAIN: u32 = 0x8000_0028;
const DARWIN_IMPORTS: [&str; 8] = [
    "_write",
    "__exit",
    "_mmap",
    "_munmap",
    "_clock_gettime",
    "_getpid",
    "_pthread_threadid_np",
    "_sysctlbyname",
];

fn darwin_image() -> Vec<u8> {
    hello(Target::DarwinArm64, Link::Dynamic)
}

fn size(value: u32) -> usize {
    usize::try_from(value).unwrap()
}

fn text_at(image: &[u8], at: usize) -> &str {
    let len = image[at..].iter().position(|b| *b == 0).unwrap();
    std::str::from_utf8(&image[at..at + len]).unwrap()
}

// (cmd, file offset) of every load command, checked against ncmds and sizeofcmds
fn load_commands(image: &[u8]) -> Vec<(u32, usize)> {
    let mut at = 32;
    let commands = (0..u32_at(image, 16))
        .map(|_| {
            let command = (u32_at(image, at), at);
            assert_eq!(u32_at(image, at + 4) % 8, 0, "cmdsize is a multiple of 8");
            at += size(u32_at(image, at + 4));
            command
        })
        .collect();
    assert_eq!(at, 32 + size(u32_at(image, 20)), "sizeofcmds");
    commands
}

fn command(image: &[u8], kind: u32) -> usize {
    let found: Vec<usize> = load_commands(image)
        .into_iter()
        .filter(|(cmd, _)| *cmd == kind)
        .map(|(_, at)| at)
        .collect();
    assert_eq!(found.len(), 1, "one {kind:#x}");
    found[0]
}

struct Segment {
    name: String,
    vmaddr: u64,
    vmsize: u64,
    fileoff: u64,
    filesize: u64,
    prot: (u32, u32),
    flags: u32,
    /// Each section's name, address, size, file offset, flags, and `reserved1`.
    sections: Vec<(String, u64, u64, u32, u32, u32)>,
}

fn segments(image: &[u8]) -> Vec<Segment> {
    load_commands(image)
        .into_iter()
        .filter(|(cmd, _)| *cmd == LC_SEGMENT_64)
        .map(|(_, at)| Segment {
            name: text_at(image, at + 8).to_owned(),
            vmaddr: u64_at(image, at + 24),
            vmsize: u64_at(image, at + 32),
            fileoff: u64_at(image, at + 40),
            filesize: u64_at(image, at + 48),
            prot: (u32_at(image, at + 56), u32_at(image, at + 60)),
            flags: u32_at(image, at + 68),
            sections: (0..size(u32_at(image, at + 64)))
                .map(|i| at + 72 + 80 * i)
                .map(|s| {
                    // sectname fills its 16 bytes at most, so no name here runs into segname
                    (
                        text_at(image, s).to_owned(),
                        u64_at(image, s + 32),
                        u64_at(image, s + 40),
                        u32_at(image, s + 48),
                        u32_at(image, s + 64),
                        u32_at(image, s + 68),
                    )
                })
                .collect(),
        })
        .collect()
}

#[test]
fn a_darwin_build_is_a_pie_mach_o_with_every_load_command() {
    let image = darwin_image();
    let header: Vec<u32> = (0..8).map(|i| u32_at(&image, 4 * i)).collect();
    // MH_MAGIC_64, CPU_TYPE_ARM64, CPU_SUBTYPE_ARM64_ALL, MH_EXECUTE
    assert_eq!(header[..4], [0xfeed_facf, 0x0100_000c, 0, 2]);
    // MH_NOUNDEFS | MH_DYLDLINK | MH_TWOLEVEL | MH_PIE
    assert_eq!(header[6..], [0x20_0085, 0]);
    let kinds: Vec<u32> = load_commands(&image).iter().map(|(cmd, _)| *cmd).collect();
    assert_eq!(
        kinds,
        [
            LC_SEGMENT_64,
            LC_SEGMENT_64,
            LC_SEGMENT_64,
            LC_SEGMENT_64,
            LC_SEGMENT_64,
            LC_DYLD_INFO_ONLY,
            LC_SYMTAB,
            LC_DYSYMTAB,
            LC_LOAD_DYLINKER,
            LC_BUILD_VERSION,
            LC_MAIN,
            LC_LOAD_DYLIB,
            LC_CODE_SIGNATURE,
        ]
    );

    let dylinker = command(&image, LC_LOAD_DYLINKER);
    let name = dylinker + size(u32_at(&image, dylinker + 8));
    assert_eq!(text_at(&image, name), "/usr/lib/dyld");
    let dylib = command(&image, LC_LOAD_DYLIB);
    let name = dylib + size(u32_at(&image, dylib + 8));
    assert_eq!(text_at(&image, name), "/usr/lib/libSystem.B.dylib");
    let version = command(&image, LC_BUILD_VERSION);
    let fields: Vec<u32> = (2..6).map(|i| u32_at(&image, version + 4 * i)).collect();
    assert_eq!(fields, [1, 0xb_0000, 0xb_0000, 0], "macOS 11.0, no tools");

    // The entry is _main, the first function: SUB $32, RSP
    let main = command(&image, LC_MAIN);
    let entry = u64_at(&image, main + 8);
    assert_eq!(u64_at(&image, main + 16), 0, "default stack size");
    let text = &segments(&image)[1].sections[0];
    assert_eq!(entry, u64::from(text.3));
    assert_eq!(entry % 16, 0);
    let first = u32_at(&image, usize::try_from(entry).unwrap());
    assert_eq!(first, 0xd100_83ff, "sub sp, sp, #32");
}

#[test]
fn darwin_segments_are_contiguous_16_kib_pages() {
    let image = darwin_image();
    let segments = segments(&image);
    let shape: Vec<_> = segments
        .iter()
        .map(|s| {
            let sections: Vec<&str> = s.sections.iter().map(|s| s.0.as_str()).collect();
            (s.name.as_str(), s.prot, s.flags, sections)
        })
        .collect();
    assert_eq!(
        shape,
        [
            ("__PAGEZERO", (0, 0), 0, vec![]),
            ("__TEXT", (5, 5), 0, vec!["__text", "__const"]),
            ("__DATA_CONST", (3, 3), 0x10, vec!["__got"]), // SG_READ_ONLY
            ("__DATA", (3, 3), 0, vec!["__bss"]),
            ("__LINKEDIT", (1, 1), 0, vec![]),
        ]
    );
    assert_eq!((segments[0].vmaddr, segments[0].vmsize), (0, IMAGE_BASE));
    assert_eq!((segments[1].fileoff, segments[1].vmaddr), (0, IMAGE_BASE));
    for pair in segments.windows(2) {
        assert_eq!(pair[0].vmaddr + pair[0].vmsize, pair[1].vmaddr);
        assert_eq!(pair[0].fileoff + pair[0].filesize, pair[1].fileoff);
        assert_eq!(pair[1].fileoff % DARWIN_PAGE, 0);
        assert_eq!(pair[1].vmsize % DARWIN_PAGE, 0);
    }
    let linkedit = &segments[4];
    assert_eq!(linkedit.fileoff + linkedit.filesize, image.len() as u64);

    for segment in &segments {
        for (name, addr, size, offset, _, _) in &segment.sections {
            assert!(segment.vmaddr <= *addr, "{name}");
            assert!(addr + size <= segment.vmaddr + segment.vmsize, "{name}");
            if name != "__bss" {
                assert_eq!(
                    u64::from(*offset) - segment.fileoff,
                    addr - segment.vmaddr,
                    "{name}"
                );
            }
        }
    }
    let bss = &segments[3].sections[0];
    assert_eq!((bss.2, bss.4), (32, 1), "four words, S_ZEROFILL");
    assert_eq!(segments[3].filesize, 0);
}

fn uleb(image: &[u8], at: &mut usize) -> u64 {
    let mut value = 0;
    for shift in (0..).step_by(7) {
        let byte = image[*at];
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            break;
        }
    }
    value
}

// Runs the bind opcodes: (address, dylib ordinal, symbol) for each slot dyld fills
fn bindings(image: &[u8]) -> Vec<(u64, u8, String)> {
    let info = command(image, LC_DYLD_INFO_ONLY);
    let fields: Vec<usize> = (2..12).map(|i| size(u32_at(image, info + 4 * i))).collect();
    let [rebase, rebase_size, bind, bind_size, rest @ ..] = &fields[..] else {
        unreachable!()
    };
    assert_eq!((*rebase, *rebase_size), (0, 0), "no rebases");
    assert_eq!(rest, [0; 6], "no weak or lazy binds and no exports");
    let segments = segments(image);
    let (mut at, end) = (*bind, bind + bind_size);
    let (mut ordinal, mut symbol, mut address) = (0, String::new(), 0);
    let mut out = Vec::new();
    while at < end {
        let (opcode, imm) = (image[at] & 0xf0, image[at] & 0x0f);
        at += 1;
        match opcode {
            0x00 => break,
            0x10 => ordinal = imm,
            0x40 => {
                symbol = text_at(image, at).to_owned();
                at += symbol.len() + 1;
            }
            0x50 => assert_eq!(imm, 1, "BIND_TYPE_POINTER"),
            0x70 => address = segments[usize::from(imm)].vmaddr + uleb(image, &mut at),
            0x90 => {
                out.push((address, ordinal, symbol.clone()));
                address += 8;
            }
            _ => panic!("bind opcode {opcode:#x}"),
        }
    }
    assert!(image[at..end].iter().all(|b| *b == 0), "BIND_OPCODE_DONE");
    out
}

#[test]
fn a_darwin_build_binds_libsystem_through_got_slots() {
    let image = darwin_image();
    let segments = segments(&image);
    let (_, got, got_size, _, flags, first_indirect) = segments[2].sections[0].clone();
    assert_eq!(flags, 6, "S_NON_LAZY_SYMBOL_POINTERS");
    assert_eq!(got_size, 8 * DARWIN_IMPORTS.len() as u64);
    let expected: Vec<_> = (0u64..)
        .zip(DARWIN_IMPORTS)
        .map(|(i, name)| (got + 8 * i, 1, name.to_owned()))
        .collect();
    assert_eq!(bindings(&image), expected);

    // LC_SYMTAB: the imports, undefined and external, from dylib ordinal 1
    let symtab = command(&image, LC_SYMTAB);
    let [symoff, nsyms, stroff, strsize] =
        [8, 12, 16, 20].map(|at| size(u32_at(&image, symtab + at)));
    let names: Vec<&str> = (0..nsyms)
        .map(|i| {
            let at = symoff + 16 * i;
            let strx = size(u32_at(&image, at));
            assert!(0 < strx && strx < strsize);
            assert_eq!(image[at + 4..at + 6], [1, 0], "N_UNDF | N_EXT, NO_SECT");
            assert_eq!(u16_at(&image, at + 6), 0x100, "library ordinal 1");
            assert_eq!(u64_at(&image, at + 8), 0);
            text_at(&image, stroff + strx)
        })
        .collect();
    assert_eq!(names, DARWIN_IMPORTS);

    // LC_DYSYMTAB: every symbol is undefined, and __got's indirect entries name them in order
    let dysymtab = command(&image, LC_DYSYMTAB);
    let fields: Vec<u32> = (2..20).map(|i| u32_at(&image, dysymtab + 4 * i)).collect();
    assert_eq!(fields[..6], [0, 0, 0, 0, 0, 8]);
    assert_eq!(fields[13], 8, "nindirectsyms");
    let indirect: Vec<u32> = (0..8)
        .map(|i| u32_at(&image, size(fields[12] + 4 * (first_indirect + i))))
        .collect();
    assert_eq!(indirect, [0, 1, 2, 3, 4, 5, 6, 7]);

    // Every C shim loads its slot with ADRP + LDR and calls it with BLR X16
    let load = Phdr {
        kind: PT_LOAD,
        flags: 5,
        offset: 0,
        vaddr: IMAGE_BASE,
        filesz: segments[1].filesize,
        memsz: segments[1].vmsize,
        align: DARWIN_PAGE,
    };
    let phdrs = [load];
    let (_, text, text_size, ..) = segments[1].sections[0];
    let mut called: Vec<u64> = (text..text + text_size - 8)
        .step_by(4)
        .filter(|pc| insn(&image, &phdrs, pc + 8) == 0xd63f_0200)
        .filter_map(|pc| adrp_target(&image, &phdrs, pc))
        .collect();
    called.sort_unstable();
    assert_eq!(called, expected.iter().map(|b| b.0).collect::<Vec<_>>());
    // libSystem is the only kernel interface
    assert!(
        (text..text + text_size)
            .step_by(4)
            .all(|pc| insn(&image, &phdrs, pc) & 0xffe0_001f != 0xd400_0001),
        "no svc"
    );
}

#[test]
fn the_darwin_code_directory_hashes_every_page() {
    let image = darwin_image();
    let be32 = |at: usize| u32::from_be_bytes(image[at..at + 4].try_into().unwrap());
    let be64 = |at: usize| u64::from_be_bytes(image[at..at + 8].try_into().unwrap());
    let signature = command(&image, LC_CODE_SIGNATURE);
    let start = size(u32_at(&image, signature + 8));
    let length = size(u32_at(&image, signature + 12));
    assert_eq!(start % 16, 0);
    assert_eq!(start + length, image.len(), "the signature ends the file");

    // CS_SuperBlob: one CS_BlobIndex, of type CSSLOT_CODEDIRECTORY
    assert_eq!(be32(start), 0xfade_0cc0);
    assert_eq!(size(be32(start + 4)), length);
    assert_eq!([be32(start + 8), be32(start + 12)], [1, 0]);
    let directory = start + size(be32(start + 16));
    assert_eq!(be32(directory), 0xfade_0c02);
    assert_eq!(directory + size(be32(directory + 4)), image.len());
    assert_eq!(be32(directory + 8), 0x20400, "version");
    assert_eq!(be32(directory + 12), 0x20002, "CS_ADHOC | CS_LINKER_SIGNED");
    assert_eq!(
        text_at(&image, directory + size(be32(directory + 20))),
        "lingua-out"
    );
    assert_eq!(be32(directory + 24), 0, "nSpecialSlots");
    assert_eq!(size(be32(directory + 32)), start, "codeLimit");
    // hashSize, CS_HASHTYPE_SHA256, platform, log2(4096)
    assert_eq!(image[directory + 36..directory + 40], [32, 2, 0, 12]);
    let text = &segments(&image)[1];
    assert_eq!(be64(directory + 64), text.fileoff, "execSegBase");
    assert_eq!(be64(directory + 72), text.filesize, "execSegLimit");
    assert_eq!(be64(directory + 80), 1, "CS_EXECSEG_MAIN_BINARY");

    let hashes = directory + size(be32(directory + 16));
    let pages: Vec<&[u8]> = image[..start].chunks(4096).collect();
    assert_eq!(size(be32(directory + 28)), pages.len(), "nCodeSlots");
    assert_eq!(hashes + 32 * pages.len(), image.len());
    for (i, page) in pages.iter().enumerate() {
        assert_eq!(
            image[hashes + 32 * i..][..32],
            lingua::sha256::digest(page),
            "page {i}"
        );
    }
}

#[test]
fn darwin_linking_is_reproducible_and_ignores_the_link_mode() {
    assert_eq!(darwin_image(), darwin_image());
    assert_eq!(darwin_image(), hello(Target::DarwinArm64, Link::Static));
}

/// A section's `sh_type`, `sh_link`, `sh_info`, and `sh_entsize`, its address, and its bytes.
struct Section {
    name: String,
    fields: (u32, u32, u32, u64),
    addr: u64,
    bytes: Vec<u8>,
}

fn sections(image: &[u8]) -> Vec<Section> {
    const SHT_NOBITS: u32 = 8;
    let header = |i: usize| usize::try_from(u64_at(image, 0x28)).unwrap() + 64 * i;
    let range = |at: usize| {
        let start = usize::try_from(u64_at(image, at + 24)).unwrap();
        start..start + usize::try_from(u64_at(image, at + 32)).unwrap()
    };
    let names = range(header(usize::from(u16_at(image, 0x3e)))).start;
    (0..usize::from(u16_at(image, 0x3c)))
        .map(header)
        .map(|at| Section {
            name: text_at(image, names + size(u32_at(image, at))).to_owned(),
            fields: (
                u32_at(image, at + 4),
                u32_at(image, at + 40),
                u32_at(image, at + 44),
                u64_at(image, at + 56),
            ),
            addr: u64_at(image, at + 16),
            bytes: if u32_at(image, at + 4) == SHT_NOBITS {
                Vec::new()
            } else {
                image[range(at)].to_vec()
            },
        })
        .collect()
}

fn sleb(bytes: &[u8], at: &mut usize) -> i64 {
    let start = *at;
    let raw = uleb(bytes, at);
    let unused = 64 - 7 * u32::try_from(*at - start).unwrap();
    raw.cast_signed() << unused >> unused
}

/// The addresses from one line-table row up to the next, and what the row says of them.
struct Row {
    pcs: std::ops::Range<u64>,
    file: String,
    line: u64,
}

// Runs the one v4 line program in `.debug_line`, for the opcodes the writer uses
fn line_rows(bytes: &[u8]) -> Vec<Row> {
    assert_eq!(size(u32_at(bytes, 0)), bytes.len() - 4, "unit_length");
    assert_eq!(u16_at(bytes, 4), 4, "version");
    let program = 10 + size(u32_at(bytes, 6));
    // minimum_instruction_length, maximum_operations_per_instruction, default_is_stmt, then
    // opcode_base after line_base and line_range
    assert_eq!((&bytes[10..13], bytes[15]), (&[1, 1, 1][..], 13));
    assert_eq!(bytes[16..28], [0, 1, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1]);
    assert_eq!(bytes[28], 0, "no include directories");
    let mut at = 29;
    let mut files = Vec::new();
    while bytes[at] != 0 {
        let name = text_at(bytes, at).to_owned();
        at += name.len() + 1;
        files.push(name);
        assert_eq!(bytes[at..at + 3], [0, 0, 0], "directory, mtime, length");
        at += 3;
    }
    assert_eq!(at + 1, program, "header_length");
    at = program;
    let mut rows = Vec::new();
    let (mut pc, mut file, mut line) = (0, 1, 1i64);
    let mut open: Option<(u64, String, u64)> = None;
    while at < bytes.len() {
        let opcode = bytes[at];
        at += 1;
        let mut ends = false;
        match opcode {
            0 => {
                let len = usize::try_from(uleb(bytes, &mut at)).unwrap();
                match bytes[at] {
                    1 => ends = true,
                    2 => pc = u64_at(bytes, at + 1),
                    other => panic!("extended opcode {other}"),
                }
                at += len;
            }
            1 => {}
            2 => pc += uleb(bytes, &mut at),
            3 => line += sleb(bytes, &mut at),
            4 => file = usize::try_from(uleb(bytes, &mut at)).unwrap(),
            other => panic!("opcode {other}"),
        }
        if opcode != 1 && !ends {
            continue;
        }
        if let Some((start, file, line)) = open.take() {
            assert!(start < pc, "rows ascend");
            let pcs = start..pc;
            rows.push(Row { pcs, file, line });
        }
        if ends {
            (pc, file, line) = (0, 1, 1);
        } else {
            open = Some((pc, files[file - 1].clone(), u64::try_from(line).unwrap()));
        }
    }
    assert!(open.is_none(), "the last sequence ends");
    rows
}

const DEBUG_APP: &str = "import add from \"lib\"

fn main() -> Nothing
  pure

  var total = 0
  for i in 0 until 3
    set total = add(a: total, b: i)
  end
  assert total == 3, \"sum\"
  log(\"{total}\")
  return nothing
end fn main
";

const DEBUG_LIB: &str = "// Pushes the header off line 1

fn add(a: Int, b: Int) -> Int
  pure
  example \"adds\"
    a: 1
    b: 2
    -> 3
  end

  return a + b
end fn add
";

#[test]
fn only_a_debug_elf_has_function_symbols_and_line_numbers() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("debug-info");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("lingua.toml"), "version = \"lingua1\"\n").unwrap();
    std::fs::write(dir.join("app.lf"), DEBUG_APP).unwrap();
    std::fs::write(dir.join("lib.lf"), DEBUG_LIB).unwrap();
    let program = build::check(&[dir.join("app.lf")], &lingua::check::Options::default()).unwrap();
    for target in [Target::LinuxAmd64, Target::LinuxArm64] {
        for link in [Link::Static, Link::Dynamic] {
            let image = build::build_target(&program, target, link, Profile::Debug).unwrap();
            check_debug_sections(&program, target, &image);
            let image = build::build_target(&program, target, link, Profile::Release).unwrap();
            for section in sections(&image) {
                let debug = [".symtab", ".strtab", ".debug_line"].contains(&section.name.as_str());
                assert!(!debug, "{} in a release image", section.name);
            }
        }
    }
}

fn check_debug_sections(program: &lingua::tir::TirProgram, target: Target, image: &[u8]) {
    use build::arch::{amd64, arm64};
    let phdrs = phdrs(image);
    let sections = sections(image);
    let index = |name: &str| sections.iter().position(|s| s.name == name).unwrap();
    let find = |name: &str| &sections[index(name)];
    let (symtab, strtab) = (find(".symtab"), find(".strtab"));
    // The null symbol is the only local one, so the first global is symbol 1
    let strtab_index = u32::try_from(index(".strtab")).unwrap();
    assert_eq!(symtab.fields, (2, strtab_index, 1, 24));
    assert_eq!(strtab.fields, (3, 0, 0, 0));
    assert_eq!(find(".debug_line").fields, (1, 0, 0, 0));
    assert_eq!((symtab.addr, strtab.addr), (0, 0), "not loaded");
    assert_eq!(symtab.bytes[..24], [0; 24]);

    let symbols: Vec<(&str, u64, u64)> = (24..symtab.bytes.len())
        .step_by(24)
        .map(|at| {
            assert_eq!(symtab.bytes[at + 4..at + 6], [0x12, 0], "GLOBAL FUNC");
            assert_eq!(
                usize::from(u16_at(&symtab.bytes, at + 6)),
                index(".text"),
                "st_shndx"
            );
            (
                text_at(&strtab.bytes, size(u32_at(&symtab.bytes, at))),
                u64_at(&symtab.bytes, at + 8),
                u64_at(&symtab.bytes, at + 16),
            )
        })
        .collect();
    assert!(symbols[0].0.starts_with("_rt0_linux_"), "{}", symbols[0].0);
    assert_eq!(symbols[0].1, u64_at(image, 0x18), "e_entry");
    for name in ["rt.entry", "rt.alloc", "rt.fault", "rt.sys_write"] {
        assert!(symbols.iter().any(|s| s.0 == name), "{name}");
    }

    let rows = line_rows(&find(".debug_line").bytes);
    let lowered = build::lower(program).unwrap();
    assert_eq!(lowered.functions.len(), 2);
    for function in &lowered.functions {
        let name = function.name.as_str();
        let (_, start, len) = *symbols.iter().find(|s| s.0 == name).unwrap();
        let encoded = match target {
            Target::LinuxAmd64 => amd64::encode(&amd64::select(function)),
            _ => arm64::encode(&arm64::select(function)),
        }
        .unwrap();
        assert_eq!(len, encoded.bytes.len() as u64, "{name}");
        // The image has the function's code at the symbol, but for the fields the linker patches
        let at = file_at(&phdrs, start);
        let code = &image[at..at + encoded.bytes.len()];
        let differ = code.iter().zip(&encoded.bytes).filter(|(a, b)| a != b);
        assert!(differ.count() <= 4 * encoded.relocs.len(), "{name}");

        let own: Vec<&Row> = rows
            .iter()
            .filter(|row| (start..start + len).contains(&row.pcs.start))
            .collect();
        let (file, header, lines) = match name {
            "app.main" => ("app.lf", 3, vec![3, 6, 7, 8, 10, 11, 12]),
            "lib.add" => ("lib.lf", 3, vec![3, 11]),
            other => panic!("{other}"),
        };
        assert_eq!((own[0].pcs.start, own[0].line), (start, header), "{name}");
        assert_eq!(own.last().unwrap().pcs.end, start + len, "{name}");
        assert!(own.iter().all(|row| row.file.ends_with(file)), "{name}");
        let found: std::collections::BTreeSet<u64> = own.iter().map(|row| row.line).collect();
        assert_eq!(found.into_iter().collect::<Vec<_>>(), lines, "{name}");
    }
}

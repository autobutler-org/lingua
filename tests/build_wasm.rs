//! `--target wasm32` modules. A structural validator in Rust reads every module back on every
//! host: header, section order, LEB128 bounds, index ranges, block nesting, imports, and
//! exports. Where `node` is installed, every `tests/e2e` program and every hand-built case
//! also runs, through `wasm/run.mjs`, and must print what the native binary prints.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;

use lingua::build::{self, Link, Profile, Target};
use lingua::{check, playground};

const PROFILES: [Profile; 2] = [Profile::Debug, Profile::Release];
const I32: u8 = 0x7f;
const I64: u8 = 0x7e;

type Parsed<T> = Result<T, String>;

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, at: 0 }
    }

    fn done(&self) -> bool {
        self.at == self.bytes.len()
    }

    fn take(&mut self, n: usize) -> Parsed<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.bytes.len());
        let end = end.ok_or_else(|| format!("{n} bytes at {} run past the end", self.at))?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn byte(&mut self) -> Parsed<u8> {
        Ok(self.take(1)?[0])
    }

    fn expect(&mut self, want: &[u8]) -> Parsed<()> {
        let got = self.take(want.len())?;
        if got == want {
            Ok(())
        } else {
            Err(format!("expected {want:x?}, got {got:x?}"))
        }
    }

    // At most ceil(bits / 7) bytes, with only sign or zero bits past `bits` in the last
    fn leb(&mut self, bits: u32, signed: bool) -> Parsed<i64> {
        let mut value: i128 = 0;
        for shift in (0..bits).step_by(7) {
            let byte = self.byte()?;
            value |= i128::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                if signed && byte & 0x40 != 0 {
                    value -= 1 << (shift + 7);
                }
                let range = if signed {
                    -(1i128 << (bits - 1))..1 << (bits - 1)
                } else {
                    0..1 << bits
                };
                if !range.contains(&value) {
                    return Err(format!("LEB128 {value} is not {bits} bits"));
                }
                return i64::try_from(value).map_err(|err| err.to_string());
            }
        }
        Err(format!("LEB128 of {bits} bits is too long"))
    }

    fn u32(&mut self) -> Parsed<usize> {
        usize::try_from(self.leb(32, false)?).map_err(|err| err.to_string())
    }

    fn below(&mut self, limit: usize, what: &str) -> Parsed<usize> {
        let index = self.u32()?;
        if index < limit {
            Ok(index)
        } else {
            Err(format!("{what} {index} of {limit}"))
        }
    }

    fn sized(&mut self) -> Parsed<Reader<'a>> {
        let len = self.u32()?;
        Ok(Reader::new(self.take(len)?))
    }

    fn name(&mut self) -> Parsed<String> {
        let bytes = self.sized()?.bytes.to_vec();
        String::from_utf8(bytes).map_err(|err| err.to_string())
    }

    fn finish(&self, what: &str) -> Parsed<()> {
        if self.done() {
            Ok(())
        } else {
            Err(format!("{what} has bytes left over"))
        }
    }
}

type Signature = (Vec<u8>, Vec<u8>);

/// What the tests look at once a module has been read.
#[derive(Debug, Default)]
struct Module {
    types: Vec<Signature>,
    imports: Vec<(String, String, Signature)>,
    /// Type indices, imports first.
    functions: Vec<usize>,
    globals: usize,
    pages: usize,
    exports: Vec<(String, u8, usize)>,
    /// Address and bytes.
    data: Vec<(usize, Vec<u8>)>,
}

fn value_types(r: &mut Reader) -> Parsed<Vec<u8>> {
    let types = r.sized()?.bytes.to_vec();
    match types.iter().find(|t| ![I32, I64].contains(t)) {
        None => Ok(types),
        Some(t) => Err(format!("value type {t:#x}")),
    }
}

fn body(module: &Module, r: &mut Reader, params: usize) -> Parsed<()> {
    let mut locals = params;
    for _ in 0..r.u32()? {
        locals += r.u32()?;
        let ty = r.byte()?;
        if ![I32, I64].contains(&ty) {
            return Err(format!("local type {ty:#x}"));
        }
    }
    // The function's own label, then one per open block
    let mut depth = 1;
    while depth > 0 {
        let code = r.byte()?;
        match code {
            0x02..=0x04 => {
                r.expect(&[0x40])?;
                depth += 1;
            }
            0x0b => depth -= 1,
            0x0c | 0x0d => drop(r.below(depth, "label")?),
            0x0e => {
                for _ in 0..=r.u32()? {
                    r.below(depth, "label")?;
                }
            }
            0x10 => drop(r.below(module.functions.len(), "function")?),
            0x20..=0x22 => drop(r.below(locals, "local")?),
            0x23 | 0x24 => drop(r.below(module.globals, "global")?),
            // i32.load, i64.load, i64.load8_u, i64.store, i64.store8: align, then offset
            0x28 | 0x29 | 0x31 | 0x37 | 0x3c => {
                let natural = match code {
                    0x28 => 2,
                    0x29 | 0x37 => 3,
                    _ => 0,
                };
                r.below(natural + 1, "alignment")?;
                r.u32()?;
            }
            0x3f | 0x40 => r.expect(&[0])?,
            0x41 => drop(r.leb(32, true)?),
            0x42 => drop(r.leb(64, true)?),
            // unreachable, return, drop, select, and the integer operators of WebAssembly 1.0
            0x00 | 0x0f | 0x1a | 0x1b | 0x45..=0x5a | 0x67..=0x8a | 0xa7 | 0xac | 0xad => {}
            _ => return Err(format!("opcode {code:#x} at {}", r.at - 1)),
        }
    }
    r.finish("a function body")
}

fn section(module: &mut Module, id: u8, r: &mut Reader, defined: &mut usize) -> Parsed<()> {
    let count = r.u32()?;
    for index in 0..count {
        match id {
            1 => {
                r.expect(&[0x60])?;
                let signature = (value_types(r)?, value_types(r)?);
                module.types.push(signature);
            }
            2 => {
                let (from, name) = (r.name()?, r.name()?);
                r.expect(&[0])?;
                let ty = r.below(module.types.len(), "type")?;
                module.functions.push(ty);
                module.imports.push((from, name, module.types[ty].clone()));
            }
            3 => {
                let ty = r.below(module.types.len(), "type")?;
                module.functions.push(ty);
                *defined += 1;
            }
            5 => {
                r.expect(&[0])?;
                module.pages = r.below(65537, "pages")?;
            }
            6 => {
                r.expect(&[I32, 1, 0x41])?;
                r.leb(32, true)?;
                r.expect(&[0x0b])?;
                module.globals += 1;
            }
            7 => {
                let (name, kind) = (r.name()?, r.byte()?);
                let limit = match kind {
                    0 => module.functions.len(),
                    2 => 1,
                    _ => return Err(format!("export kind {kind}")),
                };
                let export = (name, kind, r.below(limit, "export")?);
                module.exports.push(export);
            }
            10 => {
                let ty = module.functions[module.imports.len() + index];
                let params = module.types[ty].0.len();
                body(module, &mut r.sized()?, params)?;
            }
            11 => {
                r.expect(&[0, 0x41])?;
                let at = usize::try_from(r.leb(32, true)?).map_err(|err| err.to_string())?;
                r.expect(&[0x0b])?;
                let bytes = r.sized()?.bytes.to_vec();
                if at + bytes.len() > module.pages << 16 {
                    return Err("data past the end of memory".to_owned());
                }
                module.data.push((at, bytes));
            }
            _ => return Err(format!("section {id}")),
        }
    }
    if id == 10 && count != *defined {
        return Err(format!("{count} bodies for {defined} functions"));
    }
    r.finish(&format!("section {id}"))
}

fn validate(image: &[u8]) -> Parsed<Module> {
    let mut r = Reader::new(image);
    r.expect(b"\0asm\x01\0\0\0")?;
    let mut module = Module::default();
    let (mut last, mut defined) = (0, 0);
    while !r.done() {
        let id = r.byte()?;
        if id <= last {
            return Err(format!("section {id} after {last}"));
        }
        last = id;
        section(&mut module, id, &mut r.sized()?, &mut defined)?;
    }
    Ok(module)
}

fn e2e() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e")
}

fn image(source: &Path, profile: Profile) -> Vec<u8> {
    let program = build::check(&[source.to_owned()], &check::Options::default()).unwrap();
    build::build_target(&program, Target::Wasm32, Link::Static, profile).unwrap()
}

fn workdir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("build_wasm")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn lingua(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lingua"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn has_node() -> bool {
    let found = Command::new("node").arg("--version").output().is_ok();
    if !found {
        eprintln!("note: `node` is not installed, so no wasm32 module was run");
    }
    found
}

/// One module to run: a name, the module, and the stderr and exit code it must end with.
type Run = (String, Vec<u8>, String, i64);

// Runs every module in `node`, a few at a time
fn run_all(dir: &Path, runs: Vec<Run>) {
    let pending = Mutex::new(runs);
    let failures = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let next = pending.lock().unwrap().pop();
                    let Some((name, image, stderr, exit)) = next else {
                        break;
                    };
                    let path = dir.join(format!("{name}.wasm"));
                    std::fs::write(&path, image).unwrap();
                    let output = Command::new("node")
                        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("wasm/run.mjs"))
                        .arg(&path)
                        .output()
                        .unwrap();
                    let got = String::from_utf8_lossy(&output.stderr);
                    let code = output.status.code().map(i64::from);
                    if got != stderr || code != Some(exit) || !output.stdout.is_empty() {
                        failures.lock().unwrap().push(format!(
                            "{name}: expected exit {exit} and {stderr:?}\n  got {code:?} and {got:?}"
                        ));
                    }
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_cli_writes_a_valid_module() {
    let dir = workdir("cli");
    let source = e2e().join("factorial.lf");
    let source = source.to_str().unwrap();
    for (flags, file, profile) in [
        (&[][..], "lingua-out.wasm", Profile::Debug),
        (
            &["--profile", "release"][..],
            "lingua-out-release.wasm",
            Profile::Release,
        ),
    ] {
        let args = [&["build", "--target", "wasm32"], flags, &[source]].concat();
        let output = lingua(&dir, &args);
        let err = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(0), "{err}");
        assert!(
            err.starts_with(&format!("note: ./{file} is a wasm32 module; ")),
            "{err}"
        );
        let written = std::fs::read(dir.join(file)).unwrap();
        assert!(written == image(Path::new(source), profile), "{file}");
        let module = validate(&written).unwrap();
        let import = |name: &str, params: &[u8], results: &[u8]| {
            let signature = (params.to_vec(), results.to_vec());
            ("env".to_owned(), name.to_owned(), signature)
        };
        assert_eq!(
            module.imports,
            [
                import("log", &[I32, I32], &[]),
                import("fault", &[I32, I32], &[]),
                import("clock_now", &[], &[I64]),
            ]
        );
        let [(memory, 2, 0), (main, 0, index)] = &module.exports[..] else {
            panic!("{:?}", module.exports);
        };
        assert_eq!((memory.as_str(), main.as_str()), ("memory", "main"));
        assert_eq!(module.types[module.functions[*index]], (vec![], vec![]));
        assert_eq!(module.data[0].0, 0x1000);
    }
    assert!(!dir.join("lingua-out").exists());
}

#[test]
fn a_compile_program_submits_a_wasm32_job() {
    let dir = workdir("compile_program");
    std::fs::copy(e2e().join("hello.lf"), dir.join("hello.lf")).unwrap();
    std::fs::write(
        dir.join("build.lf"),
        "fn main() -> Nothing\n  writes build\n\n  build.submit(Job([\"hello.lf\"], Release, Wasm32, \"out/hello.wasm\"))\n  return nothing\nend fn main\n",
    )
    .unwrap();
    let output = lingua(&dir, &["build"]);
    let err = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{err}");
    let written = std::fs::read(dir.join("out/hello.wasm")).unwrap();
    assert!(written == image(&dir.join("hello.lf"), Profile::Release));
}

#[test]
fn asm_prints_wasm_instructions() {
    let source = e2e().join("factorial.lf");
    let args = ["asm", "--target", "wasm32", source.to_str().unwrap()];
    let output = lingua(&workdir("asm"), &args);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.starts_with("func $factorial.factorial "), "{text}");
    assert!(text.contains("  call $factorial.factorial\n"), "{text}");
    assert!(text.contains("func $factorial.main "), "{text}");
    assert!(!text.contains("func $rt."), "{text}");
}

#[test]
fn the_playground_compiles_to_the_release_module_or_a_diagnostic() {
    let source = e2e().join("factorial.lf");
    let text = std::fs::read_to_string(&source).unwrap();
    let module = playground::compile_wasm("factorial", &text).unwrap();
    assert!(module == image(&source, Profile::Release));
    validate(&module).unwrap();

    let failed = |key, text| playground::compile_wasm(key, text).unwrap_err();
    assert!(failed("factorial", "!").contains("L004"));
    assert!(failed("factorial", "fn\n").contains("--> factorial.lf"));
    assert!(failed("not a key", &text).contains("not a module key"));
}

#[test]
fn the_validator_rejects_malformed_modules() {
    let good = image(&e2e().join("hello.lf"), Profile::Release);
    validate(&good).unwrap();
    assert!(validate(&good[..good.len() - 1]).is_err());
    assert!(validate(b"\0asm\x02\0\0\0").is_err());
    // a memory section, then a type section
    assert!(validate(b"\0asm\x01\0\0\0\x05\x01\0\x01\x01\0").is_err());
    // a count of six LEB128 bytes, and one past 32 bits
    assert!(validate(b"\0asm\x01\0\0\0\x01\x06\x80\x80\x80\x80\x80\0").is_err());
    assert!(validate(b"\0asm\x01\0\0\0\x01\x05\xff\xff\xff\xff\x7f").is_err());
}

#[test]
fn every_e2e_program_is_valid_and_prints_its_expected_stderr() {
    let mut runs = Vec::new();
    for entry in std::fs::read_dir(e2e()).unwrap() {
        let source = entry.unwrap().path();
        if source.extension().is_none_or(|ext| ext != "lf") {
            continue;
        }
        // The module's interface has no stdin, stdout, or files yet; the next test covers these
        if source.with_extension("stdin").exists() || source.ends_with("fs_files.lf") {
            continue;
        }
        let expected = |ext| std::fs::read_to_string(source.with_extension(ext));
        // A module has no argv, and names itself `unknown`/`wasm32` as Rust does
        let stderr = expected("stderr")
            .unwrap_or_default()
            .replace("os linux\narch x86_64\n", "os unknown\narch wasm32\n")
            .replace("linux/x86_64\n", "unknown/wasm32\n")
            .replace("program lingua-out\n", "program \n");
        // No import carries `main`'s exit code, so only an exception or a fault is not 0
        let exit = i64::from(expected("exit").is_ok_and(|code| code.trim() == "1"));
        for profile in PROFILES {
            let name = source.file_stem().unwrap().to_string_lossy();
            let name = format!("{name}-{}", profile.output_name());
            let image = image(&source, profile);
            validate(&image).unwrap_or_else(|err| panic!("{name}: {err}"));
            runs.push((name, image, stderr.clone(), exit));
        }
    }
    assert!(runs.len() > 100, "only {} modules", runs.len());
    if has_node() {
        run_all(&workdir("e2e"), runs);
    }
}

#[test]
fn stdio_and_fs_are_a_diagnostic_and_not_a_module() {
    let fs = "fn main() -> Nothing\n  reads fs\n\n  let r = fs.read_text(\"a\")\n  return nothing\nend fn main\n";
    let text = playground::compile_wasm("m", fs).unwrap_err();
    assert!(text.contains("--> m.lf:4:11"), "{text}");
    let source = std::fs::read_to_string(e2e().join("stdio_reads.lf")).unwrap();
    let text = playground::compile_wasm("m", &source).unwrap_err();
    assert!(
        text.contains("`stdio` and runtime `fs` are not supported on wasm32"),
        "{text}"
    );
    assert!(text.contains("--> m.lf:21:16"), "{text}");
    assert!(text.contains("lingua run"), "{text}");
}

#[test]
fn every_hand_built_case_is_valid_and_prints_its_expected_stderr() {
    let mut runs = Vec::new();
    for case in support::cases::all() {
        for profile in PROFILES {
            let name = format!("{}-{}", case.name, profile.output_name());
            let image =
                build::build_target(&case.program, Target::Wasm32, Link::Static, profile).unwrap();
            validate(&image).unwrap_or_else(|err| panic!("{name}: {err}"));
            // A module has no argv
            if case.args.is_empty() {
                let stderr = case
                    .stderr
                    .replace("x86_64", "wasm32")
                    .replace("linux", "unknown");
                runs.push((name, image, stderr, case.exit));
            }
        }
    }
    if has_node() {
        run_all(&workdir("cases"), runs);
    }
}

// `main` with `body`, compiled as the playground does
fn release_module(body: &str) -> Vec<u8> {
    let source = format!("fn main() -> Nothing\n  pure\n\n{body}  return nothing\nend fn main\n");
    playground::compile_wasm("m", &source).unwrap_or_else(|err| panic!("{err}"))
}

#[test]
fn division_by_a_constant_multiplies_and_is_exact() {
    // Release turns these divisions into the high word of a product, `rt.smulh`
    let dividends = [
        0,
        1,
        -1,
        6,
        -7,
        99,
        i64::from(i32::MAX),
        i64::from(i32::MIN),
        1 << 32,
        -(1 << 32) - 1,
        0x1234_5678_9abc_def0,
        i64::MAX,
        i64::MIN + 1,
        i64::MIN,
    ];
    let divisors = [3, -3, 7, 10, 641, 1_000_000_007, -4_294_967_297, i64::MAX];
    let list: Vec<String> = dividends
        .iter()
        .map(|n| match *n {
            i64::MIN => format!("{} - 1", i64::MIN + 1),
            n => n.to_string(),
        })
        .collect();
    let logs = divisors.map(|d| format!("    log(\"{{n / {d}}} {{n % {d}}}\")\n"));
    let body = format!(
        "  let ns: List<Int> = [{}]\n  for n in ns\n{}  end\n",
        list.join(", "),
        logs.concat()
    );
    let image = release_module(&body);
    validate(&image).unwrap();
    let expected: String = dividends
        .iter()
        .flat_map(|n| divisors.map(|d| format!("{} {}\n", n / d, n % d)))
        .collect();
    if has_node() {
        run_all(
            &workdir("division"),
            vec![("division".to_owned(), image, expected, 0)],
        );
    }
}

#[test]
fn a_release_loop_reuses_the_large_blocks_it_frees() {
    // 100000 texts of 5000 bytes, each a region of 64 KiB: 6 GiB if none were reused
    let piece = "x".repeat(2500);
    let body = format!(
        "  var last: Text = \"\"\n  for i in 0 until 100000\n    set last = \"{piece}{{i}}{piece}\"\n  end\n  log(\"{{length(split(text: last, separator: \"99999\"))}}\")\n"
    );
    let image = release_module(&body);
    validate(&image).unwrap();
    if has_node() {
        run_all(
            &workdir("reuse"),
            vec![("reuse".to_owned(), image, "2\n".to_owned(), 0)],
        );
    }
}

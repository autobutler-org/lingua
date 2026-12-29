//! `lingua build --adapter` through the real binary (docs/runtime-resources.md, Linking an adapter
//! and Host ABI). The tests that run an adapter need a host that is a target,
//! and a C compiler, `cc`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const LINUX: &str = if cfg!(target_arch = "aarch64") {
    "linux/arm64"
} else {
    "linux/amd64"
};

fn read(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

// The first code block in `language` after `lead` in the design
fn block(lead: &str, language: &str) -> String {
    let doc = read("docs/runtime-resources.md");
    let (_, rest) = doc.split_once(lead).unwrap();
    let (_, rest) = rest.split_once(&format!("```{language}\n")).unwrap();
    rest.split_once("```").unwrap().0.to_owned()
}

// The design's worked example: the corpus file, then its `main`
fn fulfillment() -> String {
    let main = block("#### `fulfillment.lf` with a host adapter", "lingua");
    format!("{}\n{main}", read("tests/corpus/fulfillment.lf"))
}

// A fresh source root holding `files` as (name, text)
fn workdir(name: &str, files: &[(&str, &str)]) -> PathBuf {
    fill(
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("build_adapter")
            .join(name),
        files,
    )
}

fn fill(dir: PathBuf, files: &[(&str, &str)]) -> PathBuf {
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    std::fs::canonicalize(dir).unwrap()
}

fn lingua(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lingua"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

// Runs lingua, which fails with `code` and writes no executable; its stderr
fn fails(dir: &Path, args: &[&str], code: i32) -> String {
    let output = lingua(dir, args);
    let text = stderr(&output);
    assert_eq!(output.status.code(), Some(code), "{args:?}: {text}");
    assert_eq!(output.stdout, b"", "{args:?}");
    for name in ["lingua-out", "lingua-out-release"] {
        assert!(!dir.join(name).exists(), "{args:?}");
    }
    text
}

#[test]
fn a_call_with_no_adapter_is_l072() {
    let dir = workdir("missing", &[("fulfillment.lf", &fulfillment())]);
    let report = "\
L072: `db.open_orders` has no host adapter
  --> fulfillment.lf:42:16
   |
42 |     let page = db.open_orders(customer, after: cursor) or return
   |                ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   |
   = help: ";
    let add =
        "add --adapter fulfillment.db=PATH; lingua header fulfillment.lf prints the interface";
    for target in ["linux/amd64", "linux/arm64", "darwin/arm64", "wasm32"] {
        assert_eq!(
            fails(&dir, &["build", "--target", target, "fulfillment.lf"], 1),
            format!("{report}{add}\n")
        );
    }
    let run = "lingua run cannot load a host adapter; use lingua build --adapter";
    assert_eq!(
        fails(&dir, &["run", "fulfillment.lf", "--", "c1"], 1),
        format!("{report}{run}\n")
    );
}

#[test]
fn the_views_show_the_stub_with_no_adapter() {
    let dir = workdir("views", &[("fulfillment.lf", &fulfillment())]);
    for args in [
        &["lir", "fulfillment.lf"][..],
        &["lir", "--profile", "release", "fulfillment.lf"],
        &["asm", "--target", "linux/amd64", "fulfillment.lf"],
        &["asm", "--target", "linux/arm64", "fulfillment.lf"],
    ] {
        let output = lingua(&dir, args);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let text = String::from_utf8(output.stdout).unwrap();
        for name in [
            "host.fulfillment.db.open_orders",
            "got.lingua_fulfillment_db_open_orders_274f5b65fc424ba5",
            "got.lingua_fulfillment_db_open_orders_274f5b65fc424ba5_release",
        ] {
            assert!(text.contains(name), "{args:?}: {name}\n{text}");
        }
    }
    let output = lingua(&dir, &["asm", "--target", "wasm32", "fulfillment.lf"]);
    let text = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("a host adapter is not supported on wasm32 yet"),
        "{text}"
    );
}

#[test]
fn usage_errors() {
    let files = [
        ("fulfillment.lf", &*fulfillment()),
        (
            "plain.lf",
            "fn main() -> Nothing\n  pure\n\n  return nothing\nend fn main\n",
        ),
        ("lib.so", "not a library"),
    ];
    let dir = workdir("usage", &files);
    let db = "fulfillment.db=./lib.so";
    for (args, message) in [
        (&["--adapter"][..], "`--adapter` needs MODULE.RESOURCE=PATH"),
        (
            &["--adapter", "db=./lib.so"],
            "`--adapter` needs MODULE.RESOURCE=PATH",
        ),
        (
            &["--adapter", "fulfillment.db"],
            "`--adapter` needs MODULE.RESOURCE=PATH",
        ),
        (
            &["--adapter", "fulfillment.db="],
            "`--adapter` needs MODULE.RESOURCE=PATH",
        ),
        (
            &["--adapter", db, "--adapter", db, "fulfillment.lf"],
            "`--adapter fulfillment.db` was given twice",
        ),
        (
            &["--serve", "--adapter", db],
            "`--serve` does not take `--adapter`",
        ),
        (
            &["--stop", "--adapter", db],
            "`--stop` does not take `--adapter`",
        ),
        (
            &["--target", LINUX, "--adapter", db, "fulfillment.lf"],
            "an adapter is a shared library; add --dynamic",
        ),
        (
            &["--target", "wasm32", "--adapter", db, "fulfillment.lf"],
            "a host adapter does not link for wasm32 yet",
        ),
        (
            &[
                "--dynamic",
                "--target",
                LINUX,
                "--adapter",
                db,
                "--adapter",
                "a.b=./lib.so",
                "fulfillment.lf",
            ],
            "nothing calls `a.b`; the resources called are `fulfillment.db`",
        ),
        (
            &["--dynamic", "--target", LINUX, "--adapter", db, "plain.lf"],
            "nothing calls `fulfillment.db`, or any other resource",
        ),
        (
            &[
                "--dynamic",
                "--target",
                LINUX,
                "--adapter",
                "fulfillment.db=./none.so",
                "fulfillment.lf",
            ],
            "cannot read the adapter `./none.so`",
        ),
    ] {
        let text = fails(&dir, &[&["build"], args].concat(), 2);
        assert!(text.contains(message), "{args:?}: {text}");
    }
}

#[test]
fn a_file_that_is_not_a_library_is_l081() {
    let source = fulfillment();
    // An ELF image, but an executable
    let hello = read("tests/e2e/hello.lf");
    let files = [
        ("fulfillment.lf", &*source),
        ("hello.lf", &hello),
        ("empty.so", ""),
        ("text.so", "not a library"),
    ];
    let dir = workdir("not_a_library", &files);
    for target in ["linux/amd64", "linux/arm64", "darwin/arm64"] {
        let output = lingua(
            &dir,
            &["build", "--dynamic", "--target", target, "hello.lf"],
        );
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        std::fs::rename(dir.join("lingua-out"), dir.join("exe.so")).unwrap();
        for library in ["empty.so", "text.so", "exe.so"] {
            let adapter = format!("fulfillment.db={library}");
            let text = fails(
                &dir,
                &[
                    "build",
                    "--dynamic",
                    "--target",
                    target,
                    "--adapter",
                    &adapter,
                    "fulfillment.lf",
                ],
                1,
            );
            assert!(
                text.starts_with(&format!(
                    "L081: `{library}` is not a {target} shared library\n  --> fulfillment.lf:23:1\n"
                )),
                "{text}"
            );
            assert!(
                text.contains("rebuild the adapter with the header from lingua header"),
                "{text}"
            );
        }
    }
}

#[test]
fn a_signature_with_no_finite_layout_is_l081() {
    let source = "\
type Outer
  inner: List<Int>
  again: Again
end type Outer

type Again
  outer: Outer
end type Again

resource store
  fn load(id: Int) -> List<Outer>
    reads
end resource store

fn main() -> Nothing
  reads store

  log(\"{length(store.load(1))}\")
  return nothing
end fn main
";
    let dir = workdir("infinite", &[("m.lf", source)]);
    let text = fails(&dir, &["build", "m.lf"], 1);
    assert!(
        text.starts_with(
            "L081: `store.load` has no finite layout: `Outer` contains itself\n  --> m.lf:10:1\n"
        ),
        "{text}"
    );
}

#[cfg(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(target_os = "macos", target_arch = "aarch64")
))]
mod native {
    use super::*;

    const DARWIN: bool = cfg!(target_os = "macos");

    const PROFILES: [(&str, &str); 2] =
        [("debug", "lingua-out"), ("release", "lingua-out-release")];

    fn file(name: &str) -> String {
        format!("lib{name}.{}", if DARWIN { "dylib" } else { "so" })
    }

    // The `--adapter` value
    fn adapter(resource: &str, name: &str) -> String {
        format!("{resource}={}", file(name))
    }

    // Compiles `dir`'s `{name}.c`, which includes the header of `module`, to `file(name)`
    fn library(dir: &Path, module: &str, name: &str) {
        let shared: &[&str] = if DARWIN {
            &["-dynamiclib"]
        } else {
            &["-shared", "-fPIC", "-pthread"]
        };
        let header = lingua(dir, &["header", &format!("{module}.lf")]);
        assert_eq!(header.status.code(), Some(0), "{}", stderr(&header));
        std::fs::write(dir.join(format!("{module}.h")), header.stdout).unwrap();
        let output = Command::new("cc")
            .args(["-std=gnu11", "-Wall", "-Wextra", "-Werror", "-O1"])
            .args(shared)
            .args(["-o".to_owned(), file(name), format!("{name}.c")])
            .current_dir(dir)
            .output()
            .expect("a C compiler is needed: install one that runs as `cc`");
        assert!(output.status.success(), "{}", stderr(&output));
    }

    // Builds `file` in both profiles with `adapters`. Only linux needs `--dynamic`
    fn build(dir: &Path, file: &str, adapters: &[String]) {
        let mut args = vec!["build"];
        args.extend((!DARWIN).then_some("--dynamic"));
        args.extend(["--profile", "debug", "--profile", "release"]);
        for adapter in adapters {
            args.extend(["--adapter", adapter]);
        }
        args.push(file);
        let output = lingua(dir, &args);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    }

    fn run(
        dir: &Path,
        exe: &str,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> (Option<i32>, String, String) {
        // From another directory: the library is found next to the executable
        let output = Command::new(dir.join(exe))
            .args(args)
            .envs(env.iter().copied())
            .current_dir("/")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        (output.status.code(), stdout, stderr(&output))
    }

    #[test]
    fn the_worked_example_runs() {
        let source_c = block("An adapter, `shop_db.c`.", "c");
        let files = [
            ("fulfillment.lf", &*fulfillment()),
            ("shop_db.c", &source_c),
        ];
        let dir = workdir("fulfillment", &files);
        library(&dir, "fulfillment", "shop_db");
        build(
            &dir,
            "fulfillment.lf",
            &[format!("fulfillment.db=./{}", file("shop_db"))],
        );
        for (_, exe) in PROFILES {
            assert_eq!(
                run(&dir, exe, &["c1"], &[("SHOP_DB", "1")]),
                (Some(0), "a\nb\n".to_owned(), String::new())
            );
            assert_eq!(
                run(&dir, exe, &["c1"], &[]),
                (
                    Some(1),
                    String::new(),
                    "order database unavailable\n".to_owned()
                )
            );
            assert_eq!(
                run(&dir, exe, &[], &[]),
                (
                    Some(2),
                    String::new(),
                    "usage: fulfillment CUSTOMER\n".to_owned()
                )
            );
        }
        // The library is named and not its path
        let image = std::fs::read(dir.join("lingua-out")).unwrap();
        let holds = |text: &str| image.windows(text.len()).any(|w| w == text.as_bytes());
        if DARWIN {
            assert!(holds("@executable_path/libshop_db.dylib\0"));
        } else {
            assert!(holds("\0libshop_db.so\0$ORIGIN\0"));
        }
        assert!(!holds(&format!("./{}", file("shop_db"))));
    }

    #[test]
    fn a_library_without_the_symbols_is_l081() {
        let source_c = block("An adapter, `shop_db.c`.", "c");
        let (operation, _) = source_c
            .split_once("void fulfillment_db_open_orders_release(")
            .unwrap();
        let source = fulfillment();
        let files = [
            ("fulfillment.lf", &*source),
            ("shop_db.c", &source_c),
            ("half.c", operation),
        ];
        let dir = workdir("stale", &files);
        library(&dir, "fulfillment", "half");
        library(&dir, "fulfillment", "shop_db");
        let build = |adapter: &str| {
            fails(
                &dir,
                &["build", "--dynamic", "--adapter", adapter, "fulfillment.lf"],
                1,
            )
        };
        let text = build(&adapter("fulfillment.db", "half"));
        assert!(
            text.starts_with(&format!(
                "L081: `{}` does not implement `db.open_orders`\n  --> fulfillment.lf:23:1\n",
                file("half")
            )),
            "{text}"
        );
        assert!(
            text.contains("= help: it does not export `lingua_fulfillment_db_open_orders_274f5b65fc424ba5_release`; rebuild the adapter with the header from lingua header"),
            "{text}"
        );
        // A type changes after the adapter was built
        let changed = source.replace("  id: Text\n", "  id: CustomerId\n");
        assert_ne!(changed, source);
        let changed = changed.replace("Order(\"a\")", "Order(CustomerId(\"a\"))");
        let changed = changed.replace("Order(\"b\")", "Order(CustomerId(\"b\"))");
        std::fs::write(dir.join("fulfillment.lf"), changed).unwrap();
        let text = build(&adapter("fulfillment.db", "shop_db"));
        assert!(
            text.contains(&format!(
                "L081: `{}` does not implement `db.open_orders`",
                file("shop_db")
            )),
            "{text}"
        );
        assert!(text.contains("_release`; rebuild"), "{text}");
    }

    // `dyld` binds from the exports trie, which `strip` keeps, and picks this architecture's slice
    #[cfg(target_os = "macos")]
    #[test]
    fn a_stripped_or_universal_library_links() {
        let source_c = block("An adapter, `shop_db.c`.", "c");
        let files = [
            ("fulfillment.lf", &*fulfillment()),
            ("shop_db.c", &source_c),
        ];
        let dir = workdir("universal", &files);
        library(&dir, "fulfillment", "shop_db");
        let tool = |name: &str, args: &[&str]| {
            let output = Command::new(name).args(args).current_dir(&dir).output();
            let output = output.unwrap();
            assert!(output.status.success(), "{name}: {}", stderr(&output));
        };
        let dylib = &*file("shop_db");
        tool("strip", &["-u", "-r", dylib]);
        let runs = || {
            build(
                &dir,
                "fulfillment.lf",
                &[adapter("fulfillment.db", "shop_db")],
            );
            let ran = run(&dir, "lingua-out", &["c1"], &[("SHOP_DB", "1")]);
            assert_eq!(ran, (Some(0), "a\nb\n".to_owned(), String::new()));
        };
        runs();
        let arch = |names: &[&str]| {
            let mut args = vec!["-dynamiclib", "-o", dylib, "shop_db.c"];
            args.extend(names.iter().flat_map(|name| ["-arch", name]));
            tool("cc", &args);
        };
        arch(&["x86_64", "arm64"]);
        runs();
        arch(&["x86_64"]);
        for name in ["lingua-out", "lingua-out-release"] {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        let shop_db = adapter("fulfillment.db", "shop_db");
        let args = ["build", "--adapter", &shop_db, "fulfillment.lf"];
        let text = fails(&dir, &args, 1);
        assert!(
            text.starts_with(&format!(
                "L081: `{dylib}` is not a darwin/arm64 shared library\n"
            )),
            "{text}"
        );
        assert!(text.contains("`cc -dynamiclib` for darwin/arm64"), "{text}");
    }

    const BROKEN: &str = "\
type Small = Int in 1 through 9

type Name = Text

type Shape
  Dot
  Named(Name)
  Sized(Small)
end type Shape

type Pair
  name: Name
  small: Small
end type Pair

resource bound
  fn get() -> Int in 0 through 5
    reads
end resource bound

resource small
  fn get() -> Small
    reads
end resource small

resource truth
  fn get() -> Bool
    reads
end resource truth

resource unit
  fn get() -> Nothing
    reads
end resource unit

resource text
  fn get() -> Text
    reads
end resource text

resource name
  fn get() -> Name
    reads
end resource name

resource list
  fn get() -> List<Name>
    reads
end resource list

resource shape
  fn get() -> Shape
    reads
end resource shape

resource result
  fn get() -> Result<Small, Shape>
    reads
end resource result

resource pair
  fn get() -> Pair
    reads
end resource pair

resource unwritten
  fn get() -> Result<Pair, Shape>
    reads
end resource unwritten

fn yes(answer: Bool) -> Text
  pure
  example \"true\"
    answer: true
    -> \"true\"
  end

  if answer
    return \"true\"
  end
  return \"false\"
end fn yes

fn main(process: Process) -> Int in 0 through 255
  reads bound
  reads small
  reads truth
  reads unit
  reads text
  reads name
  reads list
  reads shape
  reads result
  reads pair
  reads unwritten

  match process.args
    [\"bound\"] ->
      log(\"{bound.get()}\")
      return 0
    [\"small\"] ->
      let kept = small.get()
      log(\"small\")
      return 0
    [\"truth\"] ->
      log(yes(truth.get()))
      return 0
    [\"unit\"] ->
      unit.get()
      log(\"unit\")
      return 0
    [\"text\"] ->
      log(\"{text.get()}\")
      return 0
    [\"name\"] ->
      log(\"{name.get()}\")
      return 0
    [\"list\"] ->
      log(\"{length(list.get())}\")
      return 0
    [\"shape\"] ->
      let kept = shape.get()
      log(\"shape\")
      return 0
    [\"result\"] ->
      let kept = result.get()
      log(\"result\")
      return 0
    [\"pair\"] ->
      log(\"{pair.get().name}\")
      return 0
    [\"unwritten\"] ->
      let kept = unwritten.get()
      log(\"unwritten\")
      return 0
    _ -> return 2
  end
end fn main
";

    /// `CASE` picks what each operation returns: 0 is valid.
    const BROKEN_C: &str = r#"
#include "m.h"
#include <stdlib.h>

#define OP(name) \
  void m_##name##_get_release(m_##name##_get_out *out) { (void)out; } \
  void m_##name##_get(const void *in, m_##name##_get_out *out)
#define COUNT(a) ((int64_t)(sizeof(a) / sizeof *(a)))

static int which(void) { return atoi(getenv("CASE")); }

static const lf_text texts[] = {
  {"ok", 2}, {"ok", -1}, {0, 2}, {"\xff", 1}, {"\xed\xa0\x80", 3}, {"\xc3", 1}, {0, 0},
};
static const m_Name names[] = {{{"ok", 2}}, {{"\xff", 1}}};
static const m_Small nine = {9}, ten = {10};
static const m_Shape bad = {2, {.Sized = &ten}};

OP(bound) { (void)in; *out = (const int64_t[]){5, 6, -1, INT64_MIN}[which()]; }
OP(small) { (void)in; out->value = (const int64_t[]){9, 0, 10, INT64_MAX}[which()]; }
OP(truth) { (void)in; *out = (const int64_t[]){1, 2, -1}[which()]; }
OP(unit) { (void)in; *out = which(); }
OP(text) { (void)in; *out = texts[which()]; }
OP(name) { (void)in; out->value = texts[which()]; }
OP(list) {
  (void)in;
  static const m_list_get_out lists[] = {
    {names, 1}, {names, -1}, {0, 1}, {names, 2}, {names, INT64_MAX}, {0, 0},
  };
  *out = lists[which()];
}
OP(shape) {
  (void)in;
  static const m_Shape shapes[] = {
    {2, {.Sized = &nine}}, {3, {.Sized = &nine}}, {-1, {.Sized = &nine}}, {1, {0}},
    {1, {.Named = &names[1]}}, {2, {.Sized = &ten}}, {0, {0}},
  };
  *out = shapes[which()];
}
OP(result) {
  (void)in;
  static const m_result_get_out results[] = {
    {0, {.Ok = &nine}}, {2, {.Ok = &nine}}, {0, {.Ok = &ten}}, {1, {.Err = &bad}}, {1, {0}},
  };
  *out = results[which()];
}
OP(pair) {
  (void)in;
  static const m_Pair pairs[] = {{{{"ok", 2}}, {9}}, {{{"\xff", 1}}, {9}}, {{{"ok", 2}}, {0}}};
  *out = pairs[which()];
}
OP(unwritten) { (void)in; (void)out; }
"#;

    #[test]
    fn a_malformed_value_is_l080() {
        let dir = workdir("broken", &[("m.lf", BROKEN), ("broken.c", BROKEN_C)]);
        library(&dir, "m", "broken");
        let adapters: Vec<String> = BROKEN
            .lines()
            .filter_map(|line| line.strip_prefix("resource "))
            .map(|name| adapter(&format!("m.{name}"), "broken"))
            .collect();
        build(&dir, "m.lf", &adapters);
        for (operation, returns, valid, bad, log) in [
            ("bound", "Int in 0 through 5", &[0][..], &[1, 2, 3][..], "5"),
            ("small", "Small", &[0], &[1, 2, 3], "small"),
            ("truth", "Bool", &[0], &[1, 2], "true"),
            ("unit", "Nothing", &[0], &[1], "unit"),
            ("text", "Text", &[0], &[1, 2, 3, 4, 5], "ok"),
            ("text", "Text", &[6], &[], ""),
            ("name", "Name", &[0], &[1, 2, 3, 4, 5], "ok"),
            ("list", "List<Name>", &[0], &[1, 2, 3, 4], "1"),
            ("list", "List<Name>", &[5], &[], "0"),
            ("shape", "Shape", &[0, 6], &[1, 2, 3, 4, 5], "shape"),
            (
                "result",
                "Result<Small, Shape>",
                &[0],
                &[1, 2, 3, 4],
                "result",
            ),
            ("pair", "Pair", &[0], &[1, 2], "ok"),
            ("unwritten", "Result<Pair, Shape>", &[], &[0], ""),
        ] {
            let call = format!("{operation}.get()");
            let (n, line) = (1..)
                .zip(BROKEN.lines())
                .find(|(_, line)| line.contains(&call))
                .unwrap();
            let column = line.find(&call).unwrap();
            let report = format!(
                "fault L080: host adapter returned a value that is not a `{returns}`\n  --> m.lf:{n}:{1}\n{0} |\n{n} | {line}\n{0} | {2}{3}\n",
                " ".repeat(n.to_string().len()),
                column + 1,
                " ".repeat(column),
                "^".repeat(call.len()),
            );
            let expected = valid
                .iter()
                .map(|case| (case, 0, format!("{log}\n")))
                .chain(bad.iter().map(|case| (case, 1, report.clone())));
            for (case, code, text) in expected {
                for (_, exe) in PROFILES {
                    assert_eq!(
                        run(&dir, exe, &[operation], &[("CASE", &case.to_string())]),
                        (Some(code), String::new(), text.clone()),
                        "{exe} {operation} {case}"
                    );
                }
            }
        }
    }

    const ECHO: &str = "\
type Id = Int in 0 through 1000

type Tree
  Leaf(Int)
  Node(List<Tree>)
  Bare
end type Tree

type Item
  name: Text
  rest: Chain
  flags: List<Bool>
end type Item

type Chain
  Link(Item)
  Last
end type Chain

resource a
  fn tree(tree: Tree) -> Tree
    reads
end resource a

resource c
  fn chain(id: Id, chain: Chain, last: Text) -> Result<Chain, List<Result<Id, Text>>>
    reads
end resource c

resource b
  fn balance() -> Int
    reads
end resource b

fn drawn(tree: Tree) -> Text
  pure
  example \"leaf\"
    tree: Leaf(1)
    -> \"1\"
  end

  match tree
    Leaf(n) -> return \"{n}\"
    Bare -> return \"-\"
    Node(trees) ->
      var out = \"(\"
      for each in trees
        set out = \"{out} {drawn(each)}\"
      end
      return \"{out} )\"
  end
end fn drawn

fn spelled(chain: Chain) -> Text
  pure
  example \"last\"
    chain: Last
    -> \".\"
  end

  match chain
    Last -> return \".\"
    Link(item) -> return \"{item.name}/{length(item.flags)} {spelled(item.rest)}\"
  end
end fn spelled

fn called(id: Id, chain: Chain) -> Text
  reads c
  example \"given back\"
    c: [Ok(Last)]
    id: 1
    chain: Last
    -> \".\"
  end

  match c.chain(id, chain, last: \"é{id}\")
    Ok(back) -> return spelled(back)
    Err(errors) ->
      var out = \"err\"
      for error in errors
        let shown = match error
          Ok(_) -> \"ok\"
          Err(text) -> text
        end
        set out = \"{out} {shown}\"
      end
      return out
  end
end fn called

fn main() -> Nothing
  reads a
  reads b
  reads c

  let tree = Node([Leaf(-7), Bare, Node([]), Node([Leaf(1), Leaf(2)])])
  let chain = Link(Item(name: \"héllo\", rest: Link(Item(name: \"\", rest: Last, flags: [])), flags: [true, false]))
  log(drawn(a.tree(tree)))
  log(drawn(tree))
  log(called(1, chain))
  log(called(2, chain))
  log(spelled(chain))
  for n in 0 until 60000
    let back = a.tree(tree)
    let same = called(1, chain)
    let failed = called(2, chain)
  end
  log(\"{b.balance()}\")
  return nothing
end fn main
";

    /// Each operation returns what `in` points to, which lives until `release` returns because
    /// Lingua frees both structs together. An adapter may not count on it.
    const ECHO_C: &str = r#"
#include "m.h"

static int64_t calls, releases;

void m_a_tree(const m_a_tree_in *in, m_a_tree_out *out) { calls++; *out = in->tree; }
void m_a_tree_release(m_a_tree_out *out) { (void)out; releases++; }

static const m_Id one = {1};
static lf_text last;
static m_Result_Id_Text errors[2];
static m_List_Result_Id_Text list;

void m_c_chain(const m_c_chain_in *in, m_c_chain_out *out) {
  calls++;
  if (in->id.value % 2) {
    out->tag = 0;
    out->as.Ok = &in->chain;
    return;
  }
  last = in->last;
  errors[0] = (m_Result_Id_Text){0, {.Ok = &one}};
  errors[1] = (m_Result_Id_Text){1, {.Err = &last}};
  list = (m_List_Result_Id_Text){errors, 2};
  out->tag = 1;
  out->as.Err = &list;
}
void m_c_chain_release(m_c_chain_out *out) { (void)out; releases++; }

void m_b_balance(const void *in, m_b_balance_out *out) { (void)in; *out = calls * 1000 + calls - releases; }
void m_b_balance_release(m_b_balance_out *out) { (void)out; }
"#;

    // Both resources are in one library. Each call is released once, and 180,000 of them leave
    // nothing on the release heap
    #[test]
    fn every_shape_crosses_both_ways_and_is_released_once() {
        let dir = workdir("echo", &[("m.lf", ECHO), ("echo.c", ECHO_C)]);
        library(&dir, "m", "echo");
        build(
            &dir,
            "m.lf",
            &["m.a", "m.b", "m.c"].map(|resource| adapter(resource, "echo")),
        );
        let log = "( -7 - ( ) ( 1 2 ) )\n( -7 - ( ) ( 1 2 ) )\nhéllo/2 /0 .\nerr ok é2\nhéllo/2 /0 .\n180003000\n";
        for (_, exe) in PROFILES {
            assert_eq!(
                run(&dir, exe, &[], &[]),
                (Some(0), String::new(), log.to_owned()),
                "{exe}"
            );
        }
        // darwin does not enforce `ulimit -v`, so there `time` reports the peak
        let limited = if DARWIN {
            "exec /usr/bin/time -l ./lingua-out-release"
        } else {
            "ulimit -v 150000 && exec ./lingua-out-release"
        };
        let limited = Command::new("sh")
            .args(["-c", limited])
            .current_dir(&dir)
            .output()
            .unwrap();
        let text = stderr(&limited);
        let usage = text.strip_prefix(log).unwrap();
        if DARWIN {
            let (peak, _) = usage.split_once("  maximum resident set size").unwrap();
            let peak: u64 = peak.lines().last().unwrap().trim().parse().unwrap();
            assert!(peak < 150_000 << 10, "{peak} bytes");
        } else {
            assert_eq!(usage, "");
        }
    }

    const LIBC: &str = "\
resource c
  fn work(n: Int) -> Int
    writes
end resource c

fn deep(n: Int) -> Int
  writes c
  example \"one call\"
    c: [5]
    n: 1
    -> 5
  end

  if n == 0
    return 0
  end
  return c.work(n) + deep(n - 1)
end fn deep

fn main(process: Process) -> Int in 0 through 255
  writes c
  writes stdio

  match process.args
    [\"deep\"] ->
      log(\"{deep(10000000)}\")
      return 0
    _ ->
      stdio.write_stdout(\"lingua \") or return 1
      log(\"{c.work(20)}\")
      return 7
  end
end fn main
";

    /// 960 KiB of stack, a thread, the C heap, a buffered `printf`, and a `write` that is not
    /// the runtime's.
    const LIBC_C: &str = r#"
#include "m.h"
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>

long write(int fd, const void *bytes, unsigned long len) { (void)fd; (void)bytes; (void)len; abort(); }

static void *twice(void *n) { *(int64_t *)n *= 2; return n; }

void m_c_work(const m_c_work_in *in, m_c_work_out *out) {
  volatile char stack[960 << 10];
  for (unsigned long i = 0; i < sizeof stack; i += 4096) stack[i] = 1;
  int64_t *n = malloc(sizeof *n);
  *n = in->n;
  pthread_t thread;
  if (in->n != 20) *n *= 2;
  else if (pthread_create(&thread, 0, twice, n) || pthread_join(thread, 0)) abort();
  *out = *n + stack[0];
  free(n);
  if (in->n == 20) printf("adapter");
}
void m_c_work_release(m_c_work_out *out) { (void)out; }
"#;

    #[test]
    fn an_adapter_has_its_c_library_and_a_mebibyte_of_stack() {
        let dir = workdir("libc", &[("m.lf", LIBC), ("work.c", LIBC_C)]);
        library(&dir, "m", "work");
        build(&dir, "m.lf", &[adapter("m.c", "work")]);
        for (_, exe) in PROFILES {
            assert_eq!(
                run(&dir, exe, &[], &[]),
                (Some(7), "lingua adapter".to_owned(), "41\n".to_owned()),
                "{exe}"
            );
            let (code, stdout, text) = run(&dir, exe, &["deep"], &[]);
            assert_eq!((code, &*stdout), (Some(1), ""), "{exe}: {text}");
            assert!(text.starts_with("fault L077: "), "{exe}: {text}");
        }
    }

    // The job crosses the socket with its adapters, and the runner reads the library again
    #[test]
    fn a_standing_runner_links_an_adapter() {
        let source_c = block("An adapter, `shop_db.c`.", "c");
        let files = [
            ("fulfillment.lf", &*fulfillment()),
            ("shop_db.c", &source_c),
        ];
        // Short, because the path of a socket has a limit
        let dir = PathBuf::from(format!("/tmp/lingua-serve-{}-adapter", std::process::id()));
        let dir = fill(dir, &files);
        library(&dir, "fulfillment", "shop_db");
        let mut served = Command::new(env!("CARGO_BIN_EXE_lingua"))
            .args(["build", "--serve"])
            .current_dir(&dir)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        while !dir.join(".lingua/runner.sock").exists() {
            assert!(served.try_wait().unwrap().is_none(), "the runner stopped");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let shop_db = adapter("fulfillment.db", "shop_db");
        build(&dir, "fulfillment.lf", std::slice::from_ref(&shop_db));
        std::fs::write(dir.join(file("shop_db")), "gone").unwrap();
        let args = [
            "build",
            "--dynamic",
            "--adapter",
            &shop_db,
            "fulfillment.lf",
        ];
        let second = lingua(&dir, &args);
        let stopped = lingua(&dir, &["build", "--stop"]);
        assert_eq!(stopped.status.code(), Some(0), "{}", stderr(&stopped));
        assert!(served.wait().unwrap().success());
        assert_eq!(second.status.code(), Some(1));
        assert!(stderr(&second).contains("L081: "), "{}", stderr(&second));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

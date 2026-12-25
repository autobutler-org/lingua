//! `lingua probe` through the real binary: it finds a fault or an exception in a `pure`
//! function from its types alone and prints an example that reproduces it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

// A fresh source root holding `files` as (name, text)
fn workdir(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("probe_cli")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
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

// Probes, expecting exit `code`, and returns stdout
fn probe(dir: &Path, args: &[&str], code: i32) -> String {
    let output = lingua(dir, &[&["probe"], args].concat());
    let out = String::from_utf8(output.stdout.clone()).unwrap();
    assert_eq!(output.status.code(), Some(code), "{out}{}", stderr(&output));
    out
}

// The example blocks in a probe's output
fn examples(out: &str) -> Vec<String> {
    out.split("\n  example ")
        .skip(1)
        .map(|rest| {
            let end = rest.find("\n  end\n").unwrap();
            format!("  example {}\n  end\n", &rest[..end])
        })
        .collect()
}

// `source` with `example` pasted before its first example
fn pasted(source: &str, example: &str) -> String {
    let at = source.find("  example ").unwrap();
    format!("{}{example}{}", &source[..at], &source[at..])
}

const BAD_PERCENT: &str = "type Cents = Int at least 0

fn bad_percent(part: Int in 1 through 100, of: Cents) -> Cents
  pure
  example \"ten percent\"
    part: 10
    of: 1200
    -> 120
  end

  return part * of / 100
end fn bad_percent
";

#[test]
fn it_finds_an_overflow_and_prints_a_pasteable_example() {
    let dir = workdir("bad_percent", &[("bad.lf", BAD_PERCENT)]);
    let out = probe(&dir, &["bad.lf"], 1);
    assert!(
        out.contains("fault L040: arithmetic overflow\n  --> bad.lf:11:"),
        "{out}"
    );
    assert!(
        out.contains("    part: 2\n    of: 9223372036854775807\n    -> 0\n  end\n"),
        "{out}"
    );
    let examples = examples(&out);
    assert_eq!(examples.len(), 1, "one report per fault site: {out}");
    std::fs::write(dir.join("bad.lf"), pasted(BAD_PERCENT, &examples[0])).unwrap();
    let check = lingua(&dir, &["check", "bad.lf"]);
    assert_eq!(check.status.code(), Some(1));
    assert!(stderr(&check).contains("fault L040"), "{}", stderr(&check));
}

// Every example of every finding reproduces its fault when pasted, whatever its types
#[test]
fn every_reproducer_checks_as_source_and_fails() {
    let source = |name: &str, params: &str, binds: &str, body: &str| {
        format!(
            "type Name = Text\n\ntype Any = Int\n\ntype Tree\n  Leaf(Any)\n  Node(List<Tree>)\nend type Tree\n\ntype Row\n  id: Int\n  name: Name\n  tree: Tree\nend type Row\n\nfn {name}({params}) -> Result<Row, Text>\n  pure\n  example \"seed\"\n{binds}    -> Err(\"ok\")\n  end\n\n{body}  return Err(\"ok\")\nend fn {name}\n"
        )
    };
    for (name, code, source) in [
        (
            "negate",
            "fault L040",
            source(
                "f",
                "n: Any, m: Int",
                "    n: 1\n    m: 1\n",
                "  let k = -n\n  let j = -m\n",
            ),
        ),
        (
            "divide",
            "fault L076",
            source("f", "n: Int", "    n: 1\n", "  let k = 10 / n\n"),
        ),
        (
            "split",
            "fault L046",
            source(
                "f",
                "t: Name",
                "    t: \"a\"\n",
                "  let k = split(text: \"a,b\", separator: t)\n",
            ),
        ),
        (
            "fuel",
            "fault L042",
            source(
                "f",
                "n: Int",
                "    n: 1\n",
                "  var k = 0\n  for i in 0 until n\n    set k = i\n  end\n",
            ),
        ),
        (
            "record",
            "L057",
            source(
                "f",
                "row: Row",
                "    row: Row(1, \"b\", Leaf(1))\n",
                "  assert row.id > 0, \"id must be positive\"\n  if row.name == \"a\"\n    fail \"no a\"\n  end\n",
            ),
        ),
    ] {
        let dir = workdir(&format!("reproduce_{name}"), &[("m.lf", &source)]);
        let out = probe(&dir, &["m.lf"], 1);
        let examples = examples(&out);
        assert!(!examples.is_empty(), "{out}");
        for example in examples {
            std::fs::write(dir.join("m.lf"), pasted(&source, &example)).unwrap();
            let check = lingua(&dir, &["check", "m.lf"]);
            let err = stderr(&check);
            assert_eq!(err.matches("  --> ").count(), 1, "{example}{err}");
            assert!(err.starts_with(code), "{name}: {example}{err}");
        }
    }
}

#[test]
fn an_err_value_is_not_a_finding() {
    let source = "fn parse(raw: Text) -> Result<Int in 1 through 9, BoundsError>
  pure
  example \"three\"
    raw: \"3\"
    -> Ok(3)
  end

  return int_in(raw, 1 through 9)
end fn parse
";
    let dir = workdir("err_value", &[("m.lf", source)]);
    let out = probe(&dir, &[], 0);
    assert!(out.contains("0 findings"), "{out}");
}

#[test]
fn the_corpus_is_deterministic_for_a_seed() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let out = probe(&corpus, &["money.lf", "--fn", "percent"], 0);
    assert!(out.contains("percent"), "{out}");
    let seven = probe(&corpus, &["--seed", "7", "order.lf"], 1);
    assert_eq!(seven, probe(&corpus, &["--seed", "7", "order.lf"], 1));
    assert!(seven.contains("order_total"), "{seven}");
    let parse = probe(&corpus, &["--fn", "parse_discount", "order.lf"], 0);
    assert!(parse.contains("parse_discount"), "{parse}");
    assert!(!parse.contains("order_total"), "{parse}");
}

#[test]
fn recursive_types_end_and_main_is_not_probed() {
    let source = "type Tree
  Leaf(Int)
  Node(Branch)
end type Tree

type Branch
  left: Tree
  right: Tree
end type Branch

fn leaf(t: Tree) -> Int
  pure
  example \"leaf\"
    t: Leaf(1)
    -> 1
  end

  return match t
    Leaf(n) -> n
    Node(_) -> 0
  end
end fn leaf

fn main() -> Nothing
  pure

  fail \"main is not probed\"
end fn main
";
    let dir = workdir("recursive", &[("m.lf", source)]);
    let out = probe(&dir, &["m.lf"], 0);
    assert!(out.contains("`leaf`"), "{out}");
    assert!(!out.contains("`main`"), "{out}");
}

#[test]
fn a_constructor_the_module_does_not_import_is_named() {
    let kind = "type Kind
  Good
  Bad
end type Kind

type Item
  kind: Kind
end type Item
";
    let user = "import Item from \"kind\"

fn first(items: List<Item>) -> Int
  pure
  example \"none\"
    items: []
    -> 0
  end

  for item in items
    fail \"always\"
  end
  return 0
end fn first
";
    let dir = workdir("imports", &[("kind.lf", kind), ("user.lf", user)]);
    let out = probe(&dir, &["user.lf"], 1);
    assert!(out.contains("Item(kind: Good)"), "{out}");
    assert!(out.contains("import Good from \"kind\""), "{out}");
}

#[test]
fn a_failed_check_and_bad_flags_stop_before_probing() {
    let dir = workdir(
        "flags",
        &[
            ("ok.lf", BAD_PERCENT),
            ("bad.lf", &BAD_PERCENT.replace("120\n", "121\n")),
        ],
    );
    let failed = lingua(&dir, &["probe", "bad.lf"]);
    assert_eq!(failed.status.code(), Some(1));
    assert_eq!(failed.stdout, [] as [u8; 0]);
    assert!(stderr(&failed).starts_with("L043"), "{}", stderr(&failed));
    for (args, message) in [
        (&["--budget", "0"][..], "`--budget` needs"),
        (&["--budget"], "`--budget` needs"),
        (&["--seed", "x"], "`--seed` needs"),
        (&["--fn"], "--fn needs"),
        (
            &["--fn", "nope", "ok.lf"],
            "no `pure` runtime function `nope`",
        ),
        (&["--what"], "unknown flag `--what` for probe"),
    ] {
        let output = lingua(&dir, &[&["probe"], args].concat());
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(stderr(&output).contains(message), "{}", stderr(&output));
    }
    let one = probe(&dir, &["--budget", "1", "ok.lf"], 0);
    assert!(one.contains("1 trial"), "{one}");
}

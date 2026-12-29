//! `lingua header` through the real binary (docs/runtime-resources.md, `lingua header` and
//! Host ABI). Every header printed here also compiles with the C compiler, warnings as errors.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn read(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

// A fresh source root holding `files` as (name, text)
fn workdir(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("header_cli")
        .join(name);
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

// The C source `text`, written to `dir`, compiles with no warning
fn compiles(dir: &Path, text: &str) {
    std::fs::write(dir.join("adapter.c"), text).unwrap();
    let output = Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-pedantic"])
        .args(["-c", "-o", "adapter.o", "adapter.c"])
        .current_dir(dir)
        .output()
        .expect("a C compiler is needed: install one that runs as `cc`");
    assert!(output.status.success(), "{}\n{text}", stderr(&output));
}

// The header of `file` in a source root of `files`, once it has compiled with `uses` after it
fn header(name: &str, files: &[(&str, &str)], file: &str, uses: &str) -> String {
    let dir = workdir(name, files);
    let output = lingua(&dir, &["header", file]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stderr(&output), "");
    let text = String::from_utf8(output.stdout).unwrap();
    compiles(&dir, &format!("{text}\n{uses}"));
    text
}

// The first code block in `language` after `lead` in the design
fn block(lead: &str, language: &str) -> String {
    let doc = read("docs/runtime-resources.md");
    let (_, rest) = doc.split_once(lead).unwrap();
    let (_, rest) = rest.split_once(&format!("```{language}\n")).unwrap();
    rest.split_once("```").unwrap().0.to_owned()
}

// The hash at the end of the one symbol `text` gives the operation `named`
fn fingerprint<'a>(text: &'a str, named: &str) -> &'a str {
    let (_, rest) = text
        .split_once(&format!("#define {named} lingua_"))
        .unwrap();
    rest.lines().next().unwrap().rsplit_once('_').unwrap().1
}

#[test]
fn fulfillment_matches_the_design_and_its_adapter_compiles() {
    let source = read("tests/corpus/fulfillment.lf");
    let files = [("fulfillment.lf", source.as_str())];
    let text = header("fulfillment", &files, "fulfillment.lf", "");
    assert_eq!(text, block("`lingua header fulfillment.lf` prints:", "c"));

    let dir = workdir("adapter", &[("fulfillment.h", &text)]);
    compiles(&dir, &block("An adapter, `shop_db.c`.", "c"));
}

#[test]
fn a_recursive_type_is_declared_before_it_is_used() {
    let source = "\
type Tree
  Leaf(Int)
  Node(List<Tree>)
end type Tree

type Chain
  Link(Item)
  Last
end type Chain

type Item
  name: Text
  rest: Chain
end type Item

resource store
  fn load(chain: Chain) -> Tree
    reads
end resource store
";
    let text = header(
        "recursive",
        &[("m.lf", source)],
        "m.lf",
        "_Static_assert(sizeof(m_Tree) == 16 && sizeof(m_Chain) == 16, \"a sum\");
_Static_assert(sizeof(m_Item) == 32 && sizeof(m_List_Tree) == 16, \"inline\");
int64_t first(const m_store_load_out *out);
int64_t first(const m_store_load_out *out) { return *out->as.Node->ptr->as.Leaf; }
",
    );
    let (_, types) = text.split_once("#endif\n\n").unwrap();
    assert!(
        types.starts_with(
            "\
typedef struct m_Item m_Item;
typedef struct m_List_Tree m_List_Tree;
typedef struct m_Tree m_Tree;

enum { m_Chain_Link = 0, m_Chain_Last = 1 };
typedef struct {
  int64_t tag;
  union { const void *none; const m_Item *Link; } as;
} m_Chain;

struct m_Item {
  lf_text name;
  m_Chain rest;
};

enum { m_Tree_Leaf = 0, m_Tree_Node = 1 };
struct m_Tree {
  int64_t tag;
  union { const int64_t *Leaf; const m_List_Tree *Node; } as;
};

struct m_List_Tree { const m_Tree *ptr; int64_t len; };

/* resource store: fn load(chain: Chain) -> Tree */
"
        ),
        "{text}"
    );
}

#[test]
fn a_product_that_contains_itself_has_no_layout() {
    let source = "\
type Outer
  inner: Inner
end type Outer

type Inner
  outer: Outer
end type Inner

resource store
  fn load(id: Int) -> List<Outer>
    reads
end resource store
";
    let dir = workdir("infinite", &[("m.lf", source)]);
    assert_eq!(lingua(&dir, &["check", "m.lf"]).status.code(), Some(0));
    let output = lingua(&dir, &["header", "m.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, b"");
    let text = stderr(&output);
    assert!(
        text.starts_with(
            "L081: `store.load` has no finite layout: `Outer` contains itself\n  --> m.lf:9:1\n"
        ),
        "{text}"
    );
    assert!(text.contains("= help: "), "{text}");
}

#[test]
fn scalars_lists_results_and_no_parameters() {
    let source = "\
type Port = Int in 1 through 65535

resource a
  fn ping() -> Bool
    reads
end resource a

resource b
  fn scan(ports: List<Port>, sizes: List<Int in 1 through 9>, more: List<Int>) -> List<Result<Text, List<Int>>>
    writes
end resource b

resource c
  fn find(port: Port) -> Port
    reads
end resource c
";
    let text = header("shapes", &[("m.lf", source)], "m.lf", "");
    assert!(
        text.contains(
            "/* resource a: fn ping() -> Bool */\ntypedef int64_t m_a_ping_out;\n\n#define m_a_ping lingua_m_a_ping_"
        ),
        "{text}"
    );
    assert!(
        text.contains("void m_a_ping(const void *in,\n              m_a_ping_out *out);\n"),
        "{text}"
    );
    // A bound is an `int64_t`, so both lists are one C type
    assert!(
        text.contains("  m_List_Port ports;\n  m_List_Int sizes;\n  m_List_Int more;\n"),
        "{text}"
    );
    assert!(
        text.contains("typedef struct { const int64_t *ptr; int64_t len; } m_List_Int;\n"),
        "{text}"
    );
    assert!(
        text.contains("  int64_t tag; /* 0 Ok, 1 Err */\n  union { const lf_text *Ok; const m_List_Int *Err; } as;\n} m_Result_Text_List_Int;\n"),
        "{text}"
    );
    assert!(
        text.contains("typedef m_List_Result_Text_List_Int m_b_scan_out;\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "typedef struct { m_Port port; } m_c_find_in;\ntypedef m_Port m_c_find_out;\n"
        ),
        "{text}"
    );
}

#[test]
fn a_taken_name_gets_a_suffix_and_a_keyword_an_underscore() {
    let other = "\
type Id = Int

type Pair
  id: Id
end type Pair
";
    let source = "\
import Pair from \"other\"

type Id = Text

type List_Id = Int

type Kind
  int
  class(Id)
  none(List<Id>)
end type Kind

type Kind_int = Text

type db_get_in = Int

resource db
  fn get(int: Id, int_: List_Id, new: Kind, pair: Pair, k: Kind_int) -> db_get_in
    reads
end resource db
";
    let files = [("m.lf", source), ("other.lf", other)];
    let text = header("names", &files, "m.lf", "");
    for line in [
        "typedef struct { lf_text value; } m_Id;",
        "typedef struct { int64_t value; } m_Id_2;",
        "typedef struct { m_Id_2 id; } m_Pair;",
        "typedef struct { int64_t value; } m_List_Id;",
        "typedef struct { const m_Id *ptr; int64_t len; } m_List_Id_2;",
        "enum { m_Kind_int_2 = 0, m_Kind_class = 1, m_Kind_none = 2 };",
        "  union { const void *none; const m_Id *class_; const m_List_Id_2 *none_2; } as;",
        "  m_Id int_;",
        "  m_List_Id int__2;",
        "  m_Kind new_;",
        "typedef struct { int64_t value; } m_db_get_in_2;",
        "typedef m_db_get_in_2 m_db_get_out;",
    ] {
        assert!(text.lines().any(|l| l == line), "{line}\n{text}");
    }
}

#[test]
fn the_fingerprint_follows_every_type_and_bound_it_reaches() {
    let types = |max: &str, field: &str| {
        format!(
            "const max_size: Int = {max}\n\ntype Size = Int in 1 through max_size\n\ntype Item\n  {field}: Size\nend type Item\n"
        )
    };
    let source = |limit: &str| {
        format!(
            "import Item from \"items\"\n\nconst limit: Int = {limit}\n\nresource db\n  fn get(n: Int in 1 through limit) -> List<Item>\n    reads\nend resource db\n"
        )
    };
    let of = |name: &str, limit: &str, max: &str, field: &str| {
        let (m, items) = (source(limit), types(max, field));
        let files = [("m.lf", m.as_str()), ("items.lf", items.as_str())];
        let text = header(name, &files, "m.lf", "");
        fingerprint(&text, "m_db_get").to_owned()
    };
    let base = of("print_base", "5", "9", "size");
    assert_eq!(base, of("print_same", "2 + 3", "9", "size"));
    assert_ne!(base, of("print_limit", "6", "9", "size"));
    assert_ne!(base, of("print_max", "5", "8", "size"));
    assert_ne!(base, of("print_field", "5", "9", "length_of"));

    // FNV-1a of the design's text, spelled out for one operation
    let hashed = "lingua host-abi 1\nm.db.get\nfn get(n: Int in 1 through 5) -> List<Item>\nfrom \"items\"\ntype Item\n  size: Size\nend type Item\nfrom \"items\"\ntype Size = Int in 1 through 9\n";
    let hash = hashed
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    assert_eq!(base, format!("{hash:016x}"));
}

// A generated type hashes as what it expands to, and a prelude type is not hashed
#[test]
fn generated_and_prelude_types() {
    let source = "\
type Row
  pure
  comptime
    return record_from_fields([RecordField(name: \"total\", field_type: type(Int in 1 through 9))])
  end
end type Row

resource db
  fn get(process: Process) -> Result<Row, BoundsError>
    reads
end resource db
";
    let generated = header("generated", &[("m.lf", source)], "m.lf", "");
    assert!(
        generated
            .contains("enum { m_BoundsError_OutOfRange = 0, m_BoundsError_NotAnInteger = 1 };"),
        "{generated}"
    );
    let (_, resource) = source.split_once("end type Row\n").unwrap();
    let written = format!("type Row\n  total: Int in 1 through 9\nend type Row\n{resource}");
    assert_eq!(
        generated,
        header("written", &[("m.lf", &written)], "m.lf", "")
    );
}

#[test]
fn a_file_that_does_not_check_prints_its_diagnostics() {
    // A type with no runtime value has no layout either
    let source = "resource db\n  fn get(e: Expr) -> List<TypeExpr>\n    reads\nend resource db\n";
    let dir = workdir("unchecked", &[("m.lf", source)]);
    let output = lingua(&dir, &["header", "m.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, b"");
    assert_eq!(stderr(&output).matches("L063: ").count(), 2);
}

#[test]
fn usage_errors() {
    let dir = workdir("usage", &[("m.lf", "type Id = Int\n")]);
    for (args, message) in [
        (&["header"][..], "header needs one `.lf` file"),
        (
            &["header", "."],
            "header takes one `.lf` file, not a directory",
        ),
        (&["header", "m.lf", "m.lf"], "header takes one file"),
        (&["header", "m.lf"], "`m.lf` declares no resource"),
        (&["header", "none.lf"], "none.lf"),
        (&["header", "--dynamic", "m.lf"], "unknown flag `--dynamic`"),
    ] {
        let output = lingua(&dir, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(output.stdout, b"", "{args:?}");
        assert!(stderr(&output).contains(message), "{}", stderr(&output));
    }
}

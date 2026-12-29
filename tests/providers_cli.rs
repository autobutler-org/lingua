//! Generative types, package `comptime` blocks, and the `provided/` cache through the real
//! binary: `lingua expand`, and the `--offline` / `--refresh` policy `check` shares with it.
//! Fixtures and the expected expanded text live in `tests/providers/`; every test copies them
//! into a fresh source root, so no cache file is left in the repository.

#[path = "support/server.rs"]
mod server;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use lingua::pg;
use server::{End, Reply, Server};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/providers")
            .join(name),
    )
    .unwrap()
}

// A fresh source root holding the named fixtures
fn workdir(name: &str, fixtures: &[&str]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("providers_cli")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("lingua.toml"), "version = \"lingua1\"\n").unwrap();
    for f in fixtures {
        std::fs::write(dir.join(f), fixture(f)).unwrap();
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

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn cache(dir: &Path, key: &str) -> Option<String> {
    std::fs::read_to_string(dir.join("provided").join(format!("{key}.lf"))).ok()
}

#[test]
fn expand_prints_a_generated_record_and_writes_the_cache() {
    let dir = workdir("orders", &["orders.lf"]);
    let output = lingua(&dir, &["expand", "orders.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), fixture("orders.expanded"));
    assert_eq!(stderr(&output), "");
    assert_eq!(
        cache(&dir, "orders").as_deref(),
        Some(&*fixture("orders.expanded"))
    );
}

#[test]
fn provide_writes_each_name_in_source_order() {
    let dir = workdir("shapes", &["shapes.lf"]);
    let output = lingua(&dir, &["expand", "shapes.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), fixture("shapes.expanded"));
    assert_eq!(
        cache(&dir, "shapes").as_deref(),
        Some(&*fixture("shapes.expanded"))
    );
}

#[test]
fn expand_prints_the_promo_and_offer_fixtures_and_their_cache() {
    let dir = workdir("promo", &["money.lf", "promo.lf"]);
    // The residue: the import, then each generated type where its generative one stood
    let residue = format!(
        "import Cents from \"money\"\n\n{}",
        fixture("promo.expanded")
    );
    let output = lingua(&dir, &["expand", "promo.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), residue);
    assert_eq!(
        cache(&dir, "promo").as_deref(),
        Some(&*fixture("promo.expanded"))
    );
    // The cache re-parses to the same declarations: offline, an importer sees the sum's
    // constructors and the record's fields
    std::fs::write(
        dir.join("use.lf"),
        "import Offer, Promo from \"promo\"\n\nconst o = Offer(id: 1, price: 250, quantity: 3, promo: PercentOff(10))\n",
    )
    .unwrap();
    let output = lingua(&dir, &["check", "--offline"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let output = lingua(&dir, &["expand", "--offline", "promo.lf"]);
    assert_eq!(stdout(&output), residue);
}

#[test]
fn generated_types_may_name_each_other() {
    let dir = workdir("mutual", &["money.lf", "mutual.lf"]);
    let output = lingua(&dir, &["expand", "mutual.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        format!(
            "import Cents from \"money\"\n\n{}",
            fixture("mutual.expanded")
        )
    );
    assert_eq!(
        cache(&dir, "mutual").as_deref(),
        Some(&*fixture("mutual.expanded"))
    );
}

#[test]
fn a_helper_built_type_the_module_cannot_see_is_l079() {
    let dir = workdir("helper", &["money.lf", "promos.lf", "shop.lf"]);
    let output = lingua(&dir, &["check", "shop.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr(&output),
        "L079: `type Promo` names `Cents`, which shop.lf cannot see\n  --> shop.lf:3:6\n   |\n 3 | type Promo\n   |      ^^^^^\n   |\n   = help: import Cents from \"money\"\n"
    );
    assert_eq!(cache(&dir, "shop"), None);
    // With the import added, `Promo` expands to `NoPromo` and `AmountOff(Cents)`
    let shop = format!("import Cents from \"money\"\n{}", fixture("shop.lf"));
    std::fs::write(dir.join("shop.lf"), shop).unwrap();
    let output = lingua(&dir, &["expand", "shop.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        cache(&dir, "shop").as_deref(),
        Some("type Promo\n  NoPromo\n  AmountOff(Cents)\nend type Promo\n")
    );
}

#[test]
fn type_from_text_resolves_where_the_type_is_generated() {
    let dir = workdir("offer", &["money.lf", "offer.lf", "max_quantity.txt"]);
    let output = lingua(&dir, &["expand", "offer.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        format!(
            "import Cents from \"money\"\n\n{}",
            fixture("offer.expanded")
        )
    );
    assert_eq!(
        cache(&dir, "offer").as_deref(),
        Some(&*fixture("offer.expanded"))
    );
    // Text that is not one `type-expr` fails at the call
    std::fs::write(dir.join("max_quantity.txt"), "100 crates\n").unwrap();
    let output = lingua(&dir, &["check", "--refresh", "offer.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).starts_with(
            "L058: exception \"bad type text\" aborted the comptime evaluation of `type Offer` at offer.lf:9:49\n  --> offer.lf:3:6\n"
        ),
        "{}",
        stderr(&output)
    );
    // A name in the text resolves in the declaring module, at the generated name
    std::fs::write(dir.join("max_quantity.txt"), "100\n").unwrap();
    let offer =
        fixture("offer.lf").replace("field_type: Cents", "field_type: type_from_text(\"Cnets\")");
    std::fs::write(dir.join("offer.lf"), offer).unwrap();
    let output = lingua(&dir, &["check", "--refresh", "offer.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).starts_with("L011: unknown type `Cnets`\n  --> offer.lf:3:6\n"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn the_openapi_fixtures_expand_and_are_cached() {
    for (name, spec) in [("customer", "openapi.json"), ("store", "store.json")] {
        let source = format!("{name}.lf");
        let expanded = fixture(&format!("{name}.expanded"));
        let dir = workdir(name, &[&source, spec]);
        let output = lingua(&dir, &["expand", &source]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(stdout(&output), expanded);
        assert_eq!(cache(&dir, name).as_ref(), Some(&expanded));
        let output = lingua(&dir, &["expand", "--offline", &source]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(stdout(&output), expanded);
    }
}

#[test]
fn a_module_type_as_a_declaration_is_l073() {
    let dir = workdir("module_type", &["customer.lf", "openapi.json"]);
    let source = fixture("customer.lf").replace(
        "schema(types_from_openapi(spec), \"Customer\")",
        "types_from_openapi(spec)",
    );
    std::fs::write(dir.join("customer.lf"), source).unwrap();
    let output = lingua(&dir, &["check", "customer.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr(&output),
        "L073: `Customer` is a module `Type` from `types_from_openapi`, where one record or sum is required\n  --> customer.lf:1:6\n   |\n 1 | type Customer\n   |      ^^^^^^^^\n   |\n   = help: take one of its types with `schema(module_type, name)`; legal alternatives: Customer\n"
    );
    assert_eq!(cache(&dir, "customer"), None);
}

#[test]
fn a_document_outside_the_openapi_subset_is_l058_and_says_where() {
    let dir = workdir("bad_openapi", &["customer.lf", "openapi.json"]);
    let spec = fixture("openapi.json");
    for (spec, message) in [
        (
            spec.replace("\"string\"", "\"number\""),
            "unsupported schema at Customer.id: a field is a `string`, `integer`, `boolean`, `array`, or `$ref`",
        ),
        (
            spec.replace("[\"id\", \"name\"]", "[\"id\"]"),
            "optional property Customer.name",
        ),
        (spec.replace("Customer", "Client"), "unknown schema"),
        (
            spec.replacen('{', "", 1),
            "invalid JSON at 2:15: expected the end of the document",
        ),
    ] {
        std::fs::write(dir.join("openapi.json"), spec).unwrap();
        let output = lingua(&dir, &["check", "customer.lf"]);
        assert_eq!(output.status.code(), Some(1), "{message}");
        let expected = format!(
            "L058: exception \"{message}\" aborted the comptime evaluation of `type Customer` at customer.lf:5:"
        );
        assert!(
            stderr(&output).starts_with(&expected),
            "{}",
            stderr(&output)
        );
        assert_eq!(cache(&dir, "customer"), None);
    }
}

// What a cache hit stands for: the body's result, here a different record than the body
// builds, so a hit is visible
const EDITED: &str = "type OrderRow\n  id: Int\n  note: Text\nend type OrderRow\n";

#[test]
fn check_writes_the_cache_and_reuses_it_without_running_the_body() {
    let dir = workdir("reuse", &["orders.lf"]);
    let output = lingua(&dir, &["check", "orders.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        cache(&dir, "orders").as_deref(),
        Some(&*fixture("orders.expanded"))
    );
    std::fs::write(dir.join("provided/orders.lf"), EDITED).unwrap();
    for args in [
        &["expand", "orders.lf"][..],
        &["expand", "--offline", "orders.lf"],
    ] {
        let output = lingua(&dir, args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{args:?}: {}",
            stderr(&output)
        );
        assert_eq!(stdout(&output), EDITED, "{args:?}");
    }
    assert_eq!(cache(&dir, "orders").as_deref(), Some(EDITED));
}

#[test]
fn a_bound_broken_over_lines_round_trips_through_the_cache() {
    let dir = workdir("multiline", &["orders.lf"]);
    let broken = "type OrderRow\n  id: Int at least max(\n    a: 1,\n    b: 2,\n  )\n  lines: List<Int in 1 through max(\n    a: 3,\n    b: 4,\n  )>\nend type OrderRow\n";
    std::fs::create_dir_all(dir.join("provided")).unwrap();
    std::fs::write(dir.join("provided/orders.lf"), broken).unwrap();
    for args in [
        &["expand", "orders.lf"][..],
        &["expand", "--offline", "orders.lf"],
    ] {
        let output = lingua(&dir, args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{args:?}: {}",
            stderr(&output)
        );
        assert_eq!(stdout(&output), broken, "{args:?}");
        assert_eq!(cache(&dir, "orders").as_deref(), Some(broken));
    }
}

#[test]
fn a_cache_file_that_does_not_parse_is_reported_and_kept() {
    for (name, corrupt, start) in [
        (
            "corrupt",
            "type OrderRow\n  id: \nend type OrderRow\n",
            "L001: ",
        ),
        (
            "corrupt_kind",
            "type OrderRow = Int\n",
            "L001: provided/orders.lf holds a declaration that is not a record or a sum\n  --> provided/orders.lf:1:1\n",
        ),
        (
            "corrupt_field",
            "type OrderRow\n  id: Int\n  id: Int\nend type OrderRow\n",
            "L001: duplicate field in `type OrderRow`\n  --> provided/orders.lf:1:1\n",
        ),
    ] {
        let dir = workdir(name, &["orders.lf"]);
        std::fs::create_dir_all(dir.join("provided")).unwrap();
        std::fs::write(dir.join("provided/orders.lf"), corrupt).unwrap();
        // Neither a miss that reruns the effect over the edit, nor an `L071`
        for args in [
            &["check", "orders.lf"][..],
            &["check", "--offline", "orders.lf"],
        ] {
            let output = lingua(&dir, args);
            let err = stderr(&output);
            assert_eq!(output.status.code(), Some(1), "{args:?}: {err}");
            assert!(err.starts_with(start), "{args:?}: {err}");
            assert_eq!(err.matches("-->").count(), 1, "{args:?}: {err}");
            assert!(err.contains("--> provided/orders.lf:"), "{args:?}: {err}");
            assert!(
                err.contains("= help: ") && err.contains("--refresh"),
                "{err}"
            );
            assert_eq!(cache(&dir, "orders").as_deref(), Some(corrupt));
        }
        // An importer's pack header says so too
        std::fs::write(
            dir.join("use.lf"),
            "import OrderRow from \"orders\"\n\nconst n = 1\n",
        )
        .unwrap();
        let output = lingua(&dir, &["pack", "use.lf"]);
        assert_eq!(output.status.code(), Some(1));
        assert!(stdout(&output).contains("# L001: "), "{}", stdout(&output));
        let output = lingua(&dir, &["check", "--refresh", "orders.lf"]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(
            cache(&dir, "orders").as_deref(),
            Some(&*fixture("orders.expanded"))
        );
    }
}

#[test]
fn a_block_builds_only_the_names_the_cache_lacks() {
    let dir = workdir("partial", &["shapes.lf"]);
    let expanded = fixture("shapes.expanded");
    let (_, second) = expanded.split_at(expanded.find("\ntype ").unwrap() + 1);
    let edited = "type Point\n  edited: Text\nend type Point\n";
    std::fs::create_dir_all(dir.join("provided")).unwrap();
    std::fs::write(dir.join("provided/shapes.lf"), edited).unwrap();
    // Offline, only the missing name is `L071`
    let output = lingua(&dir, &["check", "--offline", "shapes.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stderr(&output).matches("L071").count(), 1);
    // The cached one is kept as it is and the other is built beside it
    let output = lingua(&dir, &["check", "shapes.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(cache(&dir, "shapes"), Some(format!("{edited}\n{second}")));
}

#[test]
fn offline_without_a_cache_entry_is_l071_and_writes_nothing() {
    let dir = workdir("offline", &["orders.lf"]);
    let output = lingua(&dir, &["check", "--offline", "orders.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr(&output),
        "L071: `--offline` and `OrderRow` has no entry in provided/orders.lf\n  --> orders.lf:1:6\n   |\n 1 | type OrderRow\n   |      ^^^^^^^^\n   |\n   = help: run without `--offline` once to expand it and write the cache\n"
    );
    assert_eq!(cache(&dir, "orders"), None);
}

#[test]
fn refresh_reruns_the_body_and_replaces_the_cache() {
    let dir = workdir("refresh", &["orders.lf"]);
    std::fs::create_dir_all(dir.join("provided")).unwrap();
    std::fs::write(dir.join("provided/orders.lf"), EDITED).unwrap();
    let output = lingua(&dir, &["expand", "--refresh"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), fixture("orders.expanded"));
    assert_eq!(
        cache(&dir, "orders").as_deref(),
        Some(&*fixture("orders.expanded"))
    );
}

#[test]
fn a_generated_type_is_an_ordinary_type_to_importers() {
    let dir = workdir("importer", &["shapes.lf"]);
    std::fs::write(
        dir.join("use.lf"),
        "import Point from \"shapes\"\n\nfn sum(p: Point) -> Int\n  pure\n  example \"e\"\n    p: Point(x: 1, y: 2)\n    -> 3\n  end\n\n  return p.x + p.y\nend fn sum\n",
    )
    .unwrap();
    let output = lingua(&dir, &["check", "use.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    // A wrong field is the usual diagnostic, at the use
    std::fs::write(
        dir.join("bad.lf"),
        "import Point from \"shapes\"\n\nconst p: Point = Point(x: 1, z: 2)\n",
    )
    .unwrap();
    let output = lingua(&dir, &["check", "bad.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).starts_with("L028"), "{}", stderr(&output));
}

#[test]
fn expand_usage_is_self_guiding() {
    let dir = workdir("usage", &[]);
    let output = lingua(&dir, &["expand", "-h"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(
        stdout(&output).contains("expand [PATH ...]"),
        "{}",
        stdout(&output)
    );
    for (args, message) in [
        (
            &["expand", "--refresh", "--offline"][..],
            "error: --refresh and --offline cannot be used together; pick one\n",
        ),
        (
            &["expand", "--dynamic"][..],
            "error: unknown flag `--dynamic` for expand\n",
        ),
    ] {
        let output = lingua(&dir, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(stderr(&output).starts_with(message), "{}", stderr(&output));
    }
    // A package with no generative type still prints its residue, the const folded and typed
    std::fs::write(dir.join("plain.lf"), "const one = 1 + 2\n").unwrap();
    let output = lingua(&dir, &["expand"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "const one: Int at least 0 = 3\n");
}

// `lingua expand` prints each requested module after the fixed point: consts and `comptime`
// as literals, comptime bounds folded, and each splice in place of its call. That residue
// re-parses, checks clean, and expands to itself; a splice writes no cache
#[test]
fn expand_prints_the_residue_as_source() {
    for (from, name) in [
        ("tests/corpus", "assert"),
        ("tests/e2e", "splice"),
        ("tests/e2e", "comptime_const"),
    ] {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join(from);
        let dir = workdir(name, &[]);
        let source = format!("{name}.lf");
        std::fs::copy(from.join(&source), dir.join(&source)).unwrap();
        let output = lingua(&dir, &["expand", &source]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let golden = std::fs::read_to_string(from.join(format!("{name}.expanded"))).unwrap();
        assert_eq!(stdout(&output), golden);
        assert!(cache(&dir, name).is_none());
        assert_fixed_point(&format!("{name}_residue"), &[(name.to_owned(), golden)]);
    }
}

// Expands `user.lf` beside `lib.lf`, and checks that the two residues are a fixed point
fn expand_user(name: &str, lib: &str, user: &str) -> String {
    let dir = workdir(name, &[]);
    std::fs::write(dir.join("lib.lf"), lib).unwrap();
    std::fs::write(dir.join("user.lf"), user).unwrap();
    let output = lingua(&dir, &["check"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let residues = ["lib", "user"].map(|m| {
        let output = lingua(&dir, &["expand", &format!("{m}.lf")]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        (m.to_owned(), stdout(&output))
    });
    assert_fixed_point(&format!("{name}_residue"), &residues);
    residues[1].1.clone()
}

const MACROS: &str = "fn helper(n: Int) -> Int
  pure
  example \"adds\"
    n: 1
    -> 2
  end

  return n + 1
end fn helper

fn helped(value: Expr) -> Expr
  pure
  example \"calls\"
    value: quote(1)
    -> quote(helper(1))
  end

  return quote(helper(unquote(value)))
end fn helped

fn twice(value: Expr) -> Expr
  pure
  example \"nests\"
    value: quote(1)
    -> quote(comptime helped(1) + comptime helped(1 + 1))
  end

  return quote(comptime helped(unquote(value)) + comptime helped(unquote(value) + 1))
end fn twice

fn shout(value: Expr) -> Expr
  pure
  example \"loops\"
    value: quote(1)
    -> quote(
      for t in 0 until 1
        log(\"{t}\")
      end
    )
  end

  return quote(
    for t in 0 until unquote(value)
      log(\"{t}\")
    end
  )
end fn shout

fn shout_twice(value: Expr) -> Expr
  pure
  example \"nests\"
    value: quote(1)
    -> quote(
      if true
        comptime shout(1)
        comptime shout(1)
      end
    )
  end

  return quote(
    if true
      comptime shout(unquote(value))
      comptime shout(unquote(value))
    end
  )
end fn shout_twice
";

fn user_main(imports: &str, body: &str) -> String {
    format!(
        "import {imports} from \"lib\"\n\nfn main() -> Nothing\n  pure\n\n{body}  return nothing\nend fn main\n"
    )
}

// A spliced name the caller does not import gets its import in the residue
#[test]
fn expand_imports_what_a_splice_names() {
    let user = user_main("helped", "  let n = comptime helped(3)\n  log(\"{n}\")\n");
    assert_eq!(
        expand_user("splice_import", MACROS, &user),
        user.replace("\n\nfn main", "\nimport helper from \"lib\"\n\nfn main")
            .replace("comptime helped(3)", "helper(3)")
    );
    // One the caller already imports needs nothing
    let user = user_main(
        "helped, helper",
        "  let n = comptime helped(3)\n  log(\"{n}\")\n",
    );
    assert_eq!(
        expand_user("splice_imported", MACROS, &user),
        user.replace("comptime helped(3)", "helper(3)")
    );
    // A caller's own `helper` would clash with that import, so the call stays as written
    let user = user_main(
        "helped",
        "  let helper = 3\n  let n = comptime helped(helper)\n  log(\"{n}\")\n",
    );
    assert_eq!(expand_user("splice_clash", MACROS, &user), user);
}

// A macro call inside a splice prints as its own splice, not as the call
#[test]
fn expand_prints_nested_splices() {
    let user = user_main("twice", "  let n = comptime twice(3)\n  log(\"{n}\")\n");
    assert_eq!(
        expand_user("splice_nested", MACROS, &user),
        user.replace("\n\nfn main", "\nimport helper from \"lib\"\n\nfn main")
            .replace("comptime twice(3)", "helper(3) + helper(3 + 1)")
    );
    // Each nested splice keeps its own fresh binder, clear of the caller's spelling
    let user = user_main(
        "shout_twice",
        "  let t_1 = 2\n  comptime shout_twice(t_1)\n",
    );
    assert_eq!(
        expand_user("splice_nested_stmt", MACROS, &user),
        user.replace(
            "  comptime shout_twice(t_1)\n",
            "  if true\n    for t_1_ in 0 until t_1\n      log(\"{t_1_}\")\n    end\n    for t_2 in 0 until t_1\n      log(\"{t_2}\")\n    end\n  end\n",
        )
    );
}

// Every end-to-end program, one file or a source root of several: each module's residue
// re-parses, the residues check clean together, and each expands to itself
#[test]
fn every_e2e_residue_rechecks_and_is_a_fixed_point() {
    let e2e = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e");
    let mut programs: Vec<PathBuf> = std::fs::read_dir(&e2e)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "lf"))
        .collect();
    programs.sort();
    for program in programs {
        let label = program.file_stem().unwrap().to_string_lossy().into_owned();
        // A source root expands where it is, offline on its committed cache; a lone file
        // expands in a fresh root, so no cache lands in the repository
        let (dir, names) = if program.is_dir() {
            let names = modules(&program);
            (program.clone(), names)
        } else {
            let dir = workdir(&format!("e2e_{label}"), &[]);
            std::fs::copy(&program, dir.join(format!("{label}.lf"))).unwrap();
            (dir, vec![label.clone()])
        };
        let residues: Vec<(String, String)> = names
            .iter()
            .map(|name| {
                let output = lingua(&dir, &["expand", "--offline", &format!("{name}.lf")]);
                assert_eq!(
                    output.status.code(),
                    Some(0),
                    "{label}/{name}: {}",
                    stderr(&output)
                );
                (name.clone(), stdout(&output))
            })
            .collect();
        assert_fixed_point(&format!("e2e_{label}_residue"), &residues);
    }
}

// The module keys of the `.lf` files directly in `dir`
fn modules(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "lf"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

// Each `(name, residue)` re-parses; written as modules of a fresh root they check clean, and
// each expands to itself
fn assert_fixed_point(root: &str, residues: &[(String, String)]) {
    let dir = workdir(root, &[]);
    for (name, residue) in residues {
        assert!(
            lingua::parse::parse_source(residue.as_bytes(), name).is_ok(),
            "{name}:\n{residue}"
        );
        std::fs::write(dir.join(format!("{name}.lf")), residue).unwrap();
    }
    let output = lingua(&dir, &["check"]);
    assert_eq!(output.status.code(), Some(0), "{root}: {}", stderr(&output));
    for (name, residue) in residues {
        let output = lingua(&dir, &["expand", &format!("{name}.lf")]);
        assert_eq!(stdout(&output), *residue, "{root}: {name}");
    }
}

// ---- `catalog.columns` against an in-process PostgreSQL v3 server

// The generative type of docs/lingua1.md, Type providers, in the module `orders`
const CATALOG_ORDERS: &str = "type OrderRow\n  reads catalog\n  comptime\n    const cols = catalog.columns(\"orders\") or fail \"schema unavailable\"\n    return record_from_columns(cols)\n  end\nend type OrderRow\n";

const PASSWORD: &str = "s3cr3t/pw";

#[derive(Clone, Copy, PartialEq)]
enum Auth {
    Trust,
    Cleartext,
    Scram,
    /// SCRAM from a server that does not know the password.
    Impostor,
    /// SCRAM that is declared done before the server proved itself.
    Unproven,
    Md5,
}

// What the server was asked: the startup parameters, the query text, and `$1`
#[derive(Debug, PartialEq)]
struct Asked {
    startup: Vec<String>,
    query: String,
    table: String,
}

fn message(tag: u8, body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len() + 4).unwrap().to_be_bytes();
    [&[tag][..], &len, body].concat()
}

fn auth_message(code: u32, data: &[u8]) -> Vec<u8> {
    message(b'R', &[&code.to_be_bytes()[..], data].concat())
}

fn receive(stream: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut head = [0; 5];
    stream.read_exact(&mut head).ok()?;
    let len = u32::from_be_bytes(head[1..].try_into().unwrap());
    let mut body = vec![0; len as usize - 4];
    stream.read_exact(&mut body).ok()?;
    Some((head[0], body))
}

// The server's half of SCRAM-SHA-256: whether the client's proof is right
fn scram_server(stream: &mut TcpStream, auth: Auth) -> Option<bool> {
    let mechanisms = b"SCRAM-SHA-256-PLUS\0SCRAM-SHA-256\0\0";
    stream.write_all(&auth_message(10, mechanisms)).ok()?;
    let (_, initial) = receive(stream)?;
    let initial =
        String::from_utf8(initial.strip_prefix(b"SCRAM-SHA-256\0")?[4..].to_vec()).ok()?;
    let first = initial.strip_prefix("n,,")?;
    let nonce = format!("{}server", first.strip_prefix("n=,r=")?);
    let salt = b"0123456789abcdef";
    let server_first = format!("r={nonce},s={},i=4096", pg::base64(salt));
    stream
        .write_all(&auth_message(11, server_first.as_bytes()))
        .ok()?;
    let (_, last) = receive(stream)?;
    let last = String::from_utf8(last).ok()?;
    let (bare, proof) = last.split_once(",p=")?;
    assert_eq!(bare, format!("c=biws,r={nonce}"));
    let signed = format!("{first},{server_first},{bare}");
    let password = if auth == Auth::Impostor {
        "guess"
    } else {
        PASSWORD
    };
    let far = Instant::now() + Duration::from_secs(60);
    let keys = pg::scram(password.as_bytes(), salt, 4096, signed.as_bytes(), far).unwrap();
    if auth == Auth::Scram && proof != pg::base64(&keys.proof) {
        return Some(false);
    }
    if auth != Auth::Unproven {
        let signature = format!("v={}", pg::base64(&keys.server_signature));
        stream
            .write_all(&auth_message(12, signature.as_bytes()))
            .ok()?;
    }
    Some(true)
}

// One connection, up to the client's Terminate. `None` when the client hung up first.
fn serve(stream: &mut TcpStream, auth: Auth, columns: &[(&str, &str)]) -> Option<Asked> {
    let mut len = [0; 4];
    stream.read_exact(&mut len).ok()?;
    let mut startup = vec![0; u32::from_be_bytes(len) as usize - 4];
    stream.read_exact(&mut startup).ok()?;
    assert_eq!(startup[..4], 196_608_u32.to_be_bytes());
    let startup = String::from_utf8(startup[4..].to_vec()).unwrap();
    let accepted = match auth {
        Auth::Trust => true,
        Auth::Cleartext => {
            stream.write_all(&auth_message(3, b"")).ok()?;
            receive(stream)? == (b'p', format!("{PASSWORD}\0").into_bytes())
        }
        Auth::Md5 => {
            stream.write_all(&auth_message(5, b"salt")).ok()?;
            receive(stream)?;
            false
        }
        Auth::Scram | Auth::Impostor | Auth::Unproven => scram_server(stream, auth)?,
    };
    if !accepted {
        // A server may echo what it was sent; none of it may reach a diagnostic
        let error = format!("SFATAL\0C28P01\0Mbad password {PASSWORD} for shop_user\0\0");
        stream.write_all(&message(b'E', error.as_bytes())).ok()?;
        return None;
    }
    let ready = message(b'Z', b"I");
    let notice = message(b'N', b"SNOTICE\0C00000\0Mhello\0\0");
    let status = message(b'S', b"server_version\x0017\0");
    let key = message(b'K', &[0; 8]);
    let greeting = [auth_message(0, b""), notice, status, key, ready.clone()].concat();
    stream.write_all(&greeting).ok()?;
    let (mut query, mut table) = (String::new(), String::new());
    loop {
        let (tag, body) = receive(stream)?;
        match tag {
            // Statement name, the query, then one parameter of type text
            b'P' => {
                let text = body
                    .strip_prefix(b"\0")?
                    .strip_suffix(b"\0\x01\0\0\0\x19")?;
                query =
                    String::from_utf8(text.strip_suffix(b"\0").unwrap_or(text).to_vec()).ok()?;
            }
            // Portal, statement, no formats, one parameter with its length, no formats
            b'B' => {
                let text = body
                    .strip_prefix(b"\0\0\0\0\0\x01")?
                    .strip_suffix(b"\0\0")?;
                table = String::from_utf8(text[4..].to_vec()).ok()?;
            }
            b'S' => break,
            _ => {}
        }
    }
    let mut reply = [message(b'1', b""), message(b'2', b"")].concat();
    for (name, sql_type) in columns {
        let mut row = vec![0, 2];
        for value in [name, sql_type] {
            row.extend(u32::try_from(value.len()).unwrap().to_be_bytes());
            row.extend(value.as_bytes());
        }
        reply.extend(message(b'D', &row));
    }
    reply.extend(message(b'C', b"SELECT 3\0"));
    reply.extend(ready);
    stream.write_all(&reply).ok()?;
    Some(Asked {
        startup: startup.split('\0').map(str::to_owned).collect(),
        query,
        table,
    })
}

const ORDERS: [(&str, &str); 3] = [("id", "integer"), ("name", "text"), ("active", "boolean")];

// A server on a free port, and what each connection asked
fn postgres(auth: Auth, columns: &'static [(&str, &str)]) -> (u16, Receiver<Option<Asked>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (send, asked) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            if send.send(serve(&mut stream, auth, columns)).is_err() {
                break;
            }
        }
    });
    (port, asked)
}

fn catalog_dir(name: &str, port: u16) -> PathBuf {
    let dir = workdir(name, &[]);
    std::fs::write(dir.join("orders.lf"), CATALOG_ORDERS).unwrap();
    let password = PASSWORD.replace('/', "%2F");
    let toml = format!("[db]\nurl = \"postgres://shop_user:{password}@127.0.0.1:{port}/shop\"\n");
    std::fs::write(dir.join("lingua.toml"), toml).unwrap();
    dir
}

// Checks that `catalog.columns` in `dir` is `Err(error)`, that the generative
// type is then `L058`, and that neither output holds a part of the URL
fn assert_unavailable(dir: &Path, error: &str) {
    let why = format!(
        "const why: Bool\n  reads catalog\n  = match catalog.columns(\"orders\")\n    Err({error}) -> true\n    Ok(_) -> false\n    Err(_) -> false\n  end\n\nexample \"why\"\n  -> why\nend\n"
    );
    std::fs::write(dir.join("why.lf"), why).unwrap();
    let output = lingua(dir, &["check", "why.lf"]);
    let shown = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{error}: {shown}");
    let output = lingua(dir, &["check", "orders.lf"]);
    let shown = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{shown}");
    assert!(shown.starts_with("L058"), "{shown}");
    assert!(shown.contains("schema unavailable"), "{shown}");
    for secret in [PASSWORD, "s3cr3t", "shop_user", "postgres://"] {
        assert!(!shown.contains(secret), "{shown}");
    }
    assert_eq!(cache(dir, "orders"), None);
}

#[test]
fn catalog_columns_expands_a_table_and_offline_reuses_it() {
    for (name, auth) in [
        ("pg_trust", Auth::Trust),
        ("pg_cleartext", Auth::Cleartext),
        ("pg_scram", Auth::Scram),
    ] {
        let (port, asked) = postgres(auth, &ORDERS);
        let dir = catalog_dir(name, port);
        let output = lingua(&dir, &["expand", "orders.lf"]);
        assert_eq!(output.status.code(), Some(0), "{name}: {}", stderr(&output));
        assert_eq!(stdout(&output), fixture("orders.expanded"), "{name}");
        assert_eq!(
            cache(&dir, "orders").as_deref(),
            Some(&*fixture("orders.expanded"))
        );
        let one = asked.recv().unwrap().expect("a whole session");
        assert_eq!(
            one.startup[..4],
            ["user", "shop_user", "database", "shop"],
            "{name}"
        );
        assert_eq!(one.table, "orders");
        // The cache answers from here on, offline or not
        for args in [
            &["expand", "--offline", "orders.lf"][..],
            &["expand", "orders.lf"],
        ] {
            let output = lingua(&dir, args);
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            assert!(stdout(&output).contains("  active: Bool\n"), "{args:?}");
            assert!(!stdout(&output).contains("shop_user"), "{args:?}");
        }
        assert!(asked.try_recv().is_err(), "{name}: a second connection");
    }
}

#[test]
fn offline_opens_no_connection() {
    let (port, asked) = postgres(Auth::Trust, &ORDERS);
    let dir = catalog_dir("pg_offline", port);
    let output = lingua(&dir, &["check", "--offline", "orders.lf"]);
    assert!(stderr(&output).starts_with("L071"), "{}", stderr(&output));
    assert!(asked.try_recv().is_err());
}

#[test]
fn a_table_name_is_a_parameter_and_never_sql() {
    let (port, asked) = postgres(Auth::Trust, &ORDERS);
    let dir = catalog_dir("pg_injection", port);
    let table = "x'; drop table orders; --";
    let source = CATALOG_ORDERS.replace("\"orders\"", &format!("table: \"{table}\""));
    std::fs::write(dir.join("orders.lf"), source).unwrap();
    let output = lingua(&dir, &["check", "orders.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let one = asked.recv().unwrap().unwrap();
    assert_eq!(one.table, table);
    assert!(one.query.contains("table_name = $1"), "{}", one.query);
    assert!(!one.query.contains("drop"), "{}", one.query);
}

#[test]
fn a_missing_db_url_is_not_configured() {
    let dir = workdir("pg_unset", &[]);
    std::fs::write(dir.join("orders.lf"), CATALOG_ORDERS).unwrap();
    assert_unavailable(&dir, "NotConfigured");
}

#[test]
fn a_failure_is_db_unavailable_with_a_reason_that_hides_the_url() {
    for (name, auth, columns, reason) in [
        ("pg_empty", Auth::Trust, &[][..], "no such table"),
        (
            "pg_impostor",
            Auth::Impostor,
            &ORDERS,
            "authentication failed",
        ),
        (
            "pg_unproven",
            Auth::Unproven,
            &ORDERS,
            "authentication failed",
        ),
        (
            "pg_md5",
            Auth::Md5,
            &ORDERS,
            "unsupported authentication method",
        ),
    ] {
        let (port, _asked) = postgres(auth, columns);
        assert_unavailable(
            &catalog_dir(name, port),
            &format!("DbUnavailable(\"{reason}\")"),
        );
    }
    // The wrong password, which this server quotes back
    for (name, auth) in [
        ("pg_wrong", Auth::Cleartext),
        ("pg_wrong_scram", Auth::Scram),
    ] {
        let (port, _asked) = postgres(auth, &ORDERS);
        let dir = catalog_dir(name, port);
        let toml = std::fs::read_to_string(dir.join("lingua.toml")).unwrap();
        std::fs::write(dir.join("lingua.toml"), toml.replace("%2Fpw", "")).unwrap();
        assert_unavailable(&dir, "DbUnavailable(\"authentication failed\")");
    }
}

#[test]
fn a_refused_connection_is_db_unavailable() {
    // Bound and closed, so nothing listens there
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert_unavailable(
        &catalog_dir("pg_refused", port),
        "DbUnavailable(\"connection refused\")",
    );
}

#[test]
fn a_malformed_db_url_line_is_l050_without_its_value() {
    let dir = catalog_dir("pg_toml", 1);
    for toml in [
        "[db]\nurl = \"postgres://shop_user:s3cr3t@h/shop\n",
        "[db]\nurl = postgres://shop_user:s3cr3t@h/shop\n",
        "[db]\nuri = \"postgres://shop_user:s3cr3t@h/shop\"\n",
        "[db]\npostgres://shop_user:s3cr3t@h/shop?sslmode=disable\n",
        "[db]\npassword = \"s3cr3t\"\n",
        "db_url = \"postgres://shop_user:s3cr3t@h/shop\"\n",
    ] {
        std::fs::write(dir.join("lingua.toml"), toml).unwrap();
        for args in [
            &["check", "orders.lf"][..],
            &["check", "--format", "json", "orders.lf"],
        ] {
            let output = lingua(&dir, args);
            let shown = stdout(&output) + &stderr(&output);
            assert!(shown.contains("L050"), "{toml}: {shown}");
            assert!(!shown.contains("s3cr3t"), "{toml}: {shown}");
            assert!(!shown.contains("shop_user"), "{toml}: {shown}");
        }
    }
}

#[test]
fn a_cache_hit_runs_no_effect_but_still_checks_the_body() {
    let (port, asked) = postgres(Auth::Trust, &ORDERS);
    let dir = catalog_dir("pg_dry", port);
    // Each use of the skipped value: a const made from it, a bound, a block's `provide`
    let type_row = "type OrderRow\n  reads catalog\n  comptime\n    const cols = catalog.columns(\"orders\") or fail \"down\"\n    const count = length(cols)\n    const bound = type(Int in 1 through count)\n    return record_from_fields([RecordField(\"count\", bound)])\n  end\nend type OrderRow\n";
    let block = "\ncomptime\n  reads catalog\n  const cols = catalog.columns(\"orders\") or fail \"down\"\n  provide Copy = record_from_columns(cols)\nend\n";
    std::fs::write(dir.join("orders.lf"), format!("{type_row}{block}")).unwrap();
    let missing = lingua(&dir, &["check", "--offline", "orders.lf"]);
    let shown = stderr(&missing);
    assert_eq!(shown.matches("L071").count(), 2, "{shown}");
    assert!(asked.try_recv().is_err());
    let first = lingua(&dir, &["expand", "orders.lf"]);
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    assert!(stdout(&first).contains("  count: Int in 1 through 3\n"));
    assert_eq!(asked.iter().take(2).flatten().count(), 2);
    for args in [
        &["expand", "orders.lf"][..],
        &["expand", "--offline", "orders.lf"],
    ] {
        let again = lingua(&dir, args);
        assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
        assert_eq!(stdout(&again), stdout(&first), "{args:?}");
    }
    assert!(asked.try_recv().is_err());
    // A misuse of the skipped value is still a diagnostic
    let wrong = type_row.replace("length(cols)", "trim(cols)");
    std::fs::write(dir.join("orders.lf"), wrong).unwrap();
    let output = lingua(&dir, &["check", "--offline", "orders.lf"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(!stderr(&output).contains("L071"), "{}", stderr(&output));
    // A const the body names is its own root, and still runs under the default policy
    let shared = "const cols: List<Column>\n  reads catalog\n  = catalog.columns(\"orders\") or fail \"down\"\n\ntype OrderRow\n  pure\n  comptime\n    return record_from_columns(cols)\n  end\nend type OrderRow\n";
    std::fs::write(dir.join("orders.lf"), shared).unwrap();
    let output = lingua(&dir, &["check", "orders.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(asked.iter().take(1).flatten().count(), 1);
}

// `Customer` of tests/providers/openapi.json, over HTTPS as in lingua1.md, Type providers
fn customer(server: &Server) -> String {
    let url = format!("https://{}/openapi.json", server.address);
    format!(
        "type Customer\n  reads net\n  comptime\n    const body = http_get(\"{url}\") or fail \"schema unavailable\"\n    return schema(types_from_openapi(body), \"Customer\")\n  end\nend type Customer\n"
    )
}

// A source root that may reach loopback, holding `source` as net.lf
fn net_dir(name: &str, source: &str) -> PathBuf {
    let dir = workdir(name, &[]);
    std::fs::write(dir.join("lingua.toml"), "[net]\nallow_non_public = true\n").unwrap();
    std::fs::write(dir.join("net.lf"), source).unwrap();
    dir
}

// `lingua`, trusting the test CA
fn lingua_net(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lingua"))
        .args(args)
        .current_dir(dir)
        .env("SSL_CERT_FILE", server::CA)
        .output()
        .unwrap()
}

#[test]
fn http_get_expands_a_document_and_the_cache_outlives_the_server() {
    let edited = fixture("openapi.json").replace("\"name\"", "\"label\"");
    let server = Server::start(
        "localhost",
        vec![Reply::ok(&fixture("openapi.json")), Reply::ok(&edited)],
    );
    let dir = net_dir("net_customer", &customer(&server));
    let expanded = fixture("customer.expanded");

    let missing = lingua_net(&dir, &["check", "--offline", "net.lf"]);
    assert_eq!(missing.status.code(), Some(1));
    let shown = stderr(&missing);
    assert!(
        shown.starts_with("L071: `--offline` and `Customer` has no entry in provided/net.lf\n"),
        "{shown}"
    );
    assert_eq!(server.requests(), []);

    let first = lingua_net(&dir, &["expand", "net.lf"]);
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    assert_eq!(stdout(&first), expanded);
    assert_eq!(cache(&dir, "net").as_ref(), Some(&expanded));
    let request = &server.requests()[0].text;
    assert!(
        request.starts_with("GET /openapi.json HTTP/1.1\r\n"),
        "{request}"
    );

    // `--refresh` fetches again, which is the last reply: the server is gone afterwards
    let refreshed = lingua_net(&dir, &["expand", "--refresh", "net.lf"]);
    assert_eq!(refreshed.status.code(), Some(0), "{}", stderr(&refreshed));
    let label = expanded.replace("name:", "label:");
    assert_eq!(stdout(&refreshed), label);
    assert_eq!(server.requests().len(), 2);
    for args in [
        &["check", "net.lf"][..],
        &["check", "--offline", "net.lf"],
        &["expand", "net.lf"],
    ] {
        let output = lingua_net(&dir, args);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    }
    assert_eq!(cache(&dir, "net"), Some(label));
    // With no server, a refresh fails and leaves the cache
    let output = lingua_net(&dir, &["check", "--refresh", "net.lf"]);
    let shown = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{shown}");
    assert!(
        shown.contains("= help: http_get: connection failed: 127.0.0.1: "),
        "{shown}"
    );
    assert!(cache(&dir, "net").is_some());
}

#[test]
fn http_get_refuses_loopback_without_allow_non_public() {
    let server = Server::start("localhost", vec![Reply::ok("{}")]);
    let dir = net_dir("net_refused", &customer(&server));
    for toml in ["", "[net]\nallow_non_public = false\n"] {
        std::fs::write(dir.join("lingua.toml"), toml).unwrap();
        let output = lingua_net(&dir, &["check", "net.lf"]);
        assert_eq!(output.status.code(), Some(1));
        let shown = stderr(&output);
        assert!(
            shown.starts_with("L058: exception \"schema unavailable\" aborted"),
            "{shown}"
        );
        assert!(
            shown.ends_with("= help: http_get: non-public address: 127.0.0.1: 127.0.0.1\n"),
            "{shown}"
        );
    }
    assert_eq!(server.requests(), []);
    assert_eq!(cache(&dir, "net"), None);
}

#[test]
fn http_get_failures_are_values_and_the_l058_help() {
    let missing = "HTTP/1.1 404 Not Found\r\n\r\n";
    let garbage = "HTTP/9.9 200 \u{1b}[2J\r\n\r\n";
    for (name, certificate, reply, error, help) in [
        (
            "status",
            "localhost",
            missing,
            "BadStatus(404)",
            "http_get: status 404\n",
        ),
        (
            "expired",
            "expired",
            missing,
            "NetUnavailable(\"bad certificate\")",
            "http_get: bad certificate: 127.0.0.1: ",
        ),
        (
            "garbage",
            "localhost",
            garbage,
            "NetUnavailable(\"bad response\")",
            "http_get: bad response: 127.0.0.1: ",
        ),
    ] {
        let server = Server::start(
            certificate,
            vec![Reply::new(reply, End::Close), Reply::new(reply, End::Close)],
        );
        let dir = net_dir(&format!("net_{name}"), &customer(&server));
        let url = format!("https://{}/", server.address);
        let why = format!(
            "const why: Bool\n  reads net\n  = match http_get(\"{url}\")\n    Err({error}) -> true\n    Err(_) -> false\n    Ok(_) -> false\n  end\n\nexample \"why\"\n  -> why\nend\n"
        );
        std::fs::write(dir.join("why.lf"), why).unwrap();
        let output = lingua_net(&dir, &["check", "why.lf"]);
        assert_eq!(output.status.code(), Some(0), "{name}: {}", stderr(&output));
        let output = lingua_net(&dir, &["check", "net.lf"]);
        let shown = stderr(&output);
        assert_eq!(output.status.code(), Some(1), "{name}: {shown}");
        assert!(shown.contains(&format!("= help: {help}")), "{shown}");
        assert!(!shown.contains('\u{1b}'), "{shown}");
    }
}

#[test]
fn http_get_limits_are_l047() {
    let server = Server::start("localhost", vec![Reply::ok(&"x".repeat((1 << 20) + 1))]);
    let dir = net_dir("net_limits", &customer(&server));
    let output = lingua_net(&dir, &["check", "net.lf"]);
    let shown = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{shown}");
    let summary = format!(
        "L047: `http_get(\"https://{}/openapi.json\")`: the body is over the 1 MiB limit\n",
        server.address
    );
    assert!(shown.starts_with(&summary), "{shown}");
    // One root makes 100 calls, whatever their results
    for (calls, code) in [(100, 0), (101, 1)] {
        let items = vec!["1"; calls].join(", ");
        let source = format!(
            "comptime\n  reads net\n  for i in [{items}]\n    match http_get(\"http://x\")\n      Ok(_) -> log(\"up\")\n      Err(_) -> log(\"down\")\n    end\n  end\nend\n"
        );
        std::fs::write(dir.join("net.lf"), source).unwrap();
        let output = lingua_net(&dir, &["check", "net.lf"]);
        let shown = stderr(&output);
        assert_eq!(output.status.code(), Some(code), "{shown}");
        assert_eq!(
            shown.starts_with(
                "L047: `http_get(\"http://x\")`: more than 100 calls in one comptime root\n"
            ),
            code == 1,
            "{shown}"
        );
    }
}

// A root runs again when it reaches a function nothing has checked yet
#[test]
fn a_root_that_starts_over_does_not_fetch_again() {
    let server = Server::start("localhost", vec![Reply::ok(" hi ")]);
    let url = format!("https://{}/", server.address);
    let source = format!(
        "const greeting: Text\n  reads net\n  = clean(http_get(\"{url}\") or fail \"down\")\n\nfn clean(text: Text) -> Text\n  pure\n  example \"e\"\n    text: \" a \"\n    -> \"a\"\n  end\n\n  return trim(text)\nend fn clean\n\nexample \"greeting\"\n  -> greeting == \"hi\"\nend\n"
    );
    let dir = net_dir("net_replay", &source);
    let output = lingua_net(&dir, &["check", "net.lf"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(server.requests().len(), 1);
}

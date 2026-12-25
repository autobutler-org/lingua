//! Generative types, package `comptime` blocks, and the `provided/` cache through the real
//! binary: `lingua expand`, and the `--offline` / `--refresh` policy `check` shares with it.
//! Fixtures and the expected expanded text live in `tests/providers/`; every test copies them
//! into a fresh source root, so no cache file is left in the repository.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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

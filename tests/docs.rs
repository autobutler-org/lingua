//! Every relative link in `docs/*.md` and `README.md` names a file that exists, and every
//! `#anchor` names a heading of the page it points at, by GitHub's slug rule.

use std::fs;
use std::path::{Path, PathBuf};

// The lines outside ``` fences
fn prose(text: &str) -> impl Iterator<Item = &str> {
    let mut fenced = false;
    text.lines().filter(move |line| {
        let fence = line.trim_start().starts_with("```");
        fenced ^= fence;
        !fenced && !fence
    })
}

fn slug(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

// A repeated heading gets `-1`, `-2`, ...
fn anchors(text: &str) -> Vec<String> {
    let mut slugs: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for line in prose(text) {
        let heading = line.trim_start_matches('#');
        if heading.len() == line.len() || !heading.starts_with(' ') {
            continue;
        }
        let slug = slug(heading);
        let seen = slugs.iter().filter(|s| **s == slug).count();
        out.push(match seen {
            0 => slug.clone(),
            n => format!("{slug}-{n}"),
        });
        slugs.push(slug);
    }
    out
}

fn links(text: &str) -> Vec<&str> {
    prose(text)
        .flat_map(|line| line.split("](").skip(1))
        .filter_map(|rest| rest.split_once(')').map(|(target, _)| target))
        .filter(|target| !target.contains("://"))
        .collect()
}

fn broken(page: &Path) -> Vec<String> {
    let text = fs::read_to_string(page).unwrap();
    links(&text)
        .into_iter()
        .filter(|link| {
            let (file, anchor) = link.split_once('#').unwrap_or((link, ""));
            let target = if file.is_empty() {
                page.to_path_buf()
            } else {
                page.with_file_name(file)
            };
            !target.exists()
                || (!anchor.is_empty()
                    && !anchors(&fs::read_to_string(&target).unwrap())
                        .iter()
                        .any(|a| a == anchor))
        })
        .map(|link| format!("{}: {link}", page.display()))
        .collect()
}

#[test]
fn slugs_follow_github() {
    let text = "# `L077` versus *x*\n## PR 18.1 — LIR\n## Same\n## Same\n```\n# code\n```\n";
    assert_eq!(
        anchors(text),
        ["l077-versus-x", "pr-181--lir", "same", "same-1"]
    );
}

#[test]
fn links_and_anchors_resolve() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut pages: Vec<PathBuf> = fs::read_dir(root.join("docs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    pages.push(root.join("README.md"));
    let broken: Vec<String> = pages.iter().flat_map(|page| broken(page)).collect();
    assert!(broken.is_empty(), "broken links:\n{}", broken.join("\n"));
}

fn doc(name: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fs::read_to_string(root.join("docs").join(name)).unwrap()
}

// Every `L` and three digits in `text`, in order
fn codes(text: &str) -> Vec<&str> {
    text.match_indices('L')
        .filter_map(|(at, _)| text.get(at..at + 4))
        .filter(|code| code[1..].bytes().all(|b| b.is_ascii_digit()))
        .collect()
}

#[test]
fn runtime_resource_codes_are_in_the_catalog() {
    let spec = doc("lingua1.md");
    let mut missing: Vec<String> = Vec::new();
    for name in ["lingua1.md", "build.md", "runtime-resources.md"] {
        let text = doc(name);
        for code in codes(&text) {
            let row = format!("\n| `{code}` | ");
            let reserved = ["L019", "L036", "L039", "L048", "L051", "L054", "L070"];
            if !spec.contains(&row) && !reserved.contains(&code) {
                missing.push(format!("{name}: {code}"));
            }
        }
    }
    missing.dedup();
    assert!(
        missing.is_empty(),
        "no catalog row:\n{}",
        missing.join("\n")
    );
}

// Goals, Key Decisions, and Diagnostics each list the codes that have `help:`
#[test]
fn help_lists_agree() {
    let spec = doc("lingua1.md");
    let lists: Vec<Vec<&str>> = [
        "and `help:` on ",
        "span, and `help:` on ",
        "`help:` is required for ",
    ]
    .iter()
    .map(|lead| {
        let (_, rest) = spec.split_once(lead).unwrap();
        codes(rest.split_once(". ").unwrap().0)
    })
    .collect();
    assert!(lists[0].contains(&"L072") && lists[0].contains(&"L081"));
    assert_eq!(lists[0], lists[1]);
    assert_eq!(lists[0], lists[2]);
}

// The host ABI fixture: the header's symbols end in the FNV-1a hash of the text shown under it
#[test]
fn host_abi_fingerprint_matches_its_text() {
    let text = doc("runtime-resources.md");
    let (_, rest) = text.split_once("The text under the fingerprint `").unwrap();
    let (expected, rest) = rest.split_once('`').unwrap();
    let (_, rest) = rest.split_once("```text\n").unwrap();
    let (hashed, _) = rest.split_once("```").unwrap();
    let hash = hashed
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    assert_eq!(format!("{hash:016x}"), expected);
    assert_eq!(text.matches(&format!("open_orders_{expected}")).count(), 2);
}

// The text from `start` up to the next `end`
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let (_, rest) = text.split_once(start).unwrap();
    rest.split_once(end).unwrap().0
}

// Every reason in a `NetUnavailable("...")`, sorted
fn net_reasons(text: &str) -> Vec<&str> {
    let mut reasons: Vec<&str> = text
        .split("NetUnavailable(\"")
        .skip(1)
        .map(|rest| rest.split_once('"').unwrap().0)
        .collect();
    reasons.sort_unstable();
    reasons.dedup();
    reasons
}

// A program can compare the reason, so the spec, the design, and the client have the same ones
#[test]
fn http_get_reasons_agree() {
    let spec = doc("lingua1.md");
    let design = doc("http-provider.md");
    let listed = net_reasons(between(&spec, "\n**`http_get`.**", "\n**`fs.read`.**"));
    assert_eq!(listed.len(), 13, "{listed:?}");
    assert_eq!(
        listed,
        net_reasons(between(&design, "\n### Results", "\n### "))
    );

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source: String = ["src/http.rs", "src/http/client.rs", "src/tls.rs"]
        .iter()
        .map(|file| fs::read_to_string(root.join(file)).unwrap())
        .collect();
    for reason in listed {
        assert!(source.contains(&format!("\"{reason}\"")), "{reason}");
    }
}

// Prelude and Security & Privacy both state the limits of `http_get`
#[test]
fn http_get_limits_are_in_both_sections() {
    let spec = doc("lingua1.md");
    for section in [
        between(&spec, "\n**`http_get`.**", "\n**`fs.read`.**"),
        between(&spec, "\n- `reads net`: `http_get`.", "\n- `reads fs`"),
    ] {
        for rule in [
            "globally reachable unicast",
            "(http-provider.md#addresses)",
            "`SSL_CERT_FILE`",
            "at most 100 calls",
        ] {
            assert!(section.contains(rule), "missing {rule:?} in:\n{section}");
        }
    }
}

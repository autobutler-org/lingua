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

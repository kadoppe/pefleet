//! What the documents of the repository say about each other.

mod common;

use common::{read, root};

/// The anchor that GitHub gives a heading
fn anchor(heading: &str) -> String {
    let kept = heading.trim().to_lowercase();
    let kept = kept
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    kept.map(|c| if c == ' ' { '-' } else { c }).collect()
}

/// SECURITY.md says what counts by pointing at what the README promises, so these places have to be there.
#[test]
fn the_links_in_security_md_lead_somewhere() {
    let text = read(&root().join("SECURITY.md"));
    let targets = text.split("](").skip(1);
    let targets = targets.filter_map(|rest| rest.split(')').next());
    let inside: Vec<_> = targets.filter(|to| !to.starts_with("https://")).collect();
    assert!(!inside.is_empty(), "no links found in SECURITY.md");
    for target in inside {
        let (file, wanted) = target.split_once('#').unwrap_or((target, ""));
        assert!(root().join(file).is_file(), "there is no {file}");
        let page = read(&root().join(file));
        // A line with # in a block of code is no heading.
        let mut code = false;
        let mut headings = page.lines().filter(|line| {
            code ^= line.trim_start().starts_with("```");
            !code && line.starts_with('#')
        });
        assert!(
            wanted.is_empty()
                || headings.any(|line| anchor(line.trim_start_matches('#')) == wanted),
            "{file} has no heading for #{wanted}"
        );
    }
}

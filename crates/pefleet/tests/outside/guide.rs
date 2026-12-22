//! Read the guide as a host would. Check its routes against the installed
//! help and the matching pages without asking a model to interpret prose.
use crate::common::{read, root};
use crate::scene::play_on_one_terminal;
use serde_json::Value;
use std::path::PathBuf;

fn layouts() -> [PathBuf; 2] {
    [".claude-plugin", ".agents/plugins"].map(|dir| {
        let catalog: Value =
            serde_json::from_str(&read(&root().join(dir).join("marketplace.json"))).unwrap();
        let source = &catalog["plugins"][0]["source"];
        let package = root().join(
            source
                .as_str()
                .unwrap_or_else(|| source["path"].as_str().unwrap()),
        );
        if dir == ".claude-plugin" {
            package.join("skills")
        } else {
            let manifest: Value =
                serde_json::from_str(&read(&package.join(".codex-plugin/plugin.json"))).unwrap();
            package.join(manifest["skills"].as_str().unwrap())
        }
    })
}

fn listed(help: &str, capability: &str) -> bool {
    let (command, option) = capability.split_once(' ').unwrap_or((capability, ""));
    let mut current = "";
    for line in help.lines() {
        if let Some(call) = line.strip_prefix("  ").filter(|s| !s.starts_with(' ')) {
            current = call.split_whitespace().next().unwrap_or_default();
        }
        if current == command
            && (option.is_empty()
                || line
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                    .any(|word| word == option))
        {
            return true;
        }
    }
    false
}

#[test]
fn both_hosts_can_find_the_guide_and_follow_each_route() {
    play_on_one_terminal(|s| {
        let help = s.run("help");
        for skills in layouts() {
            let guide = read(&skills.join("guide/SKILL.md"));
            let description = guide
                .lines()
                .find(|l| l.starts_with("description:"))
                .unwrap();
            for phrase in [
                "too many reviews",
                "parallel",
                "configure",
                "Not for a worker",
            ] {
                assert!(description.contains(phrase), "{description}");
            }
            for file in [
                "setup/SKILL.md",
                "add-goals/SKILL.md",
                "operate/SKILL.md",
                "operate/update.md",
            ] {
                assert!(read(&skills.join(file)).contains("pefleet:guide"), "{file}");
            }
            for situation in [
                "No queue",
                "First goal",
                "Pipeline",
                "Parallel",
                "Reviews",
                "Monitoring",
                "Individual issues",
                "Planned",
                "Feedback",
            ] {
                let row = guide
                    .lines()
                    .find(|l| l.starts_with(&format!("| {situation} |")))
                    .unwrap_or_else(|| panic!("missing {situation}"));
                let cells: Vec<_> = row
                    .trim_matches('|')
                    .split('|')
                    .map(|v| v.trim().trim_matches('`'))
                    .collect();
                let [_, _, capability, skill, pointer] = cells[..] else {
                    panic!("{row}")
                };
                assert!(listed(&help, capability), "{row}");
                let target = read(&skills.join(skill).join("SKILL.md"));
                assert!(
                    target.lines().any(|l| l == format!("name: {skill}")),
                    "{row}"
                );
                let (file, title) = pointer.split_once(" / ").unwrap();
                assert!(
                    read(&root().join(file))
                        .lines()
                        .any(|l| l.starts_with('#') && l.trim_start_matches('#').trim() == title),
                    "{row}"
                );
            }
        }
    });
}

#[test]
fn advice_before_setup_and_at_review_leaves_the_queue_alone() {
    play_on_one_terminal(|s| {
        let queue = s.home().join("queue.json");
        std::fs::remove_file(&queue).unwrap();
        assert!(s.refused("check").contains("no queue"));
        assert!(!queue.exists());
        s.run("init");
        crate::follow::at_gate(s);
        let before = read(&queue);
        s.run("check");
        assert!(s.run("list").contains("review"));
        assert_eq!(read(&queue), before);
        for skills in layouts() {
            let guide = read(&skills.join("guide/SKILL.md"));
            for (topic, handoff) in [
                ("No queue", "`doctor` | `setup`"),
                ("Reviews", "`inbox` | `operate`"),
            ] {
                assert!(
                    guide.lines().any(
                        |row| row.starts_with(&format!("| {topic} |")) && row.contains(handoff)
                    ),
                    "{topic}"
                );
            }
            for rule in [
                "Advice is read-only",
                "Wait for explicit approval",
                "Recheck the target",
                "Verify with a fresh read",
                "how to undo it",
                "cards.md",
            ] {
                assert!(guide.contains(rule), "{rule}");
            }
            assert!(skills.join("operate/cards.md").is_file());
        }
    });
}

#[test]
fn parallel_issue_work_has_a_manual_route_on_older_versions() {
    let older = "  wait   monitor the queue\n  add <id> <prompt>\n        --from URL\n        --resources r,s\n  list\n  check";
    for skills in layouts() {
        let guide = read(&skills.join("guide/SKILL.md"));
        let available = |topic: &str| {
            let row = guide
                .lines()
                .find(|l| l.starts_with(&format!("| {topic} |")))
                .unwrap();
            let capability = row.split('|').nth(3).unwrap().trim().trim_matches('`');
            listed(older, capability)
        };
        assert!(available("Parallel") && available("Individual issues"));
        assert!(!available("Planned") && !available("Monitoring"));
        assert!(guide.contains("Without `--planned`") && guide.contains("owner"));
    }
}

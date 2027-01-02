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

#[test]
fn local_rules_compare_the_saved_step_and_the_next_pipeline() {
    use crate::common::write;

    play_on_one_terminal(|s| {
        s.repository();
        let home = s.home();
        let pipeline = home.join("pipelines/sample.json");
        write(&pipeline, r#"[{"name":"impl","prompt_file":"impl.md"}]"#);
        s.run("add samplegoal Sample --pipeline sample");
        write(&pipeline, r#"[{"name":"impl","prompt":"New step"}]"#);
        write(&home.join("prompts/impl.md"), "Replacement");
        write(&home.join("rules/all.md"), "Shared rule");
        write(&home.join("rules/impl.md"), "Step rule");
        let queue = home.join("queue.json");
        let before = read(&queue);
        let saved = s.run("preview samplegoal --step impl");
        let future = s.run("preview --pipeline sample --step impl");
        assert!(
            saved.contains("in place of pefleet") && saved.contains("Replacement"),
            "{saved}"
        );
        assert!(future.contains("New step") && !future.contains("Replacement"));
        for request in [saved, future] {
            let (_, rest) = request.split_once("Shared rule").unwrap();
            let (_, rest) = rest.split_once("Step rule").unwrap();
            assert!(rest.contains("Do only what this step asks for."));
        }
        assert_eq!(read(&queue), before);

        for skills in layouts() {
            let operator = read(&skills.join("operate/SKILL.md"));
            let feedback = read(&skills.join("give-feedback/SKILL.md"));
            assert!(
                operator
                    .lines()
                    .any(|line| line.contains("(update.md)") && line.contains("workaround"))
            );
            assert!(feedback.contains("(../operate/update.md#compare-local-rules)"));
            let update = read(&skills.join("operate/update.md"));
            let comparison = update
                .split_once("## Compare local rules")
                .unwrap()
                .1
                .split_once("## Review this queue")
                .unwrap()
                .0;
            for fact in [
                "preview ID --step STEP",
                "preview --pipeline NAME --step STEP",
                "replaces",
                "rules/all.md",
                "ground rules",
                "pefleet.conf",
                "Never run",
            ] {
                assert!(comparison.contains(fact), "{fact}");
            }
        }
    });
}

// These are decisions for the agent. Check what each host tells it to do.
#[test]
fn local_rules_keep_exceptions_and_count_incidents_once() {
    for skills in layouts() {
        let update = read(&skills.join("operate/update.md"));
        let feedback = read(&skills.join("give-feedback/SKILL.md"));
        for (case, action) in [
            ("Missing default", "reusable"),
            ("Conflict", "cannot both"),
            ("Obsolete override or script", "remaining users"),
            ("Deliberate exception", "permission"),
            ("Project policy", "local"),
            ("Uncertain", "skip"),
        ] {
            let row = update
                .lines()
                .find(|line| line.starts_with(&format!("| {case} |")))
                .unwrap_or_else(|| panic!("missing {case}"));
            assert!(row.contains(action), "{row}");
        }
        for requirement in [
            "root fix",
            "immediate risk",
            "when to remove it",
            "no update card",
        ] {
            assert!(update.contains(requirement), "{requirement}");
        }
        let rules = feedback
            .split_once("### Local rules")
            .unwrap()
            .1
            .split_once("### ")
            .unwrap()
            .0;
        assert!(feedback.contains(
            "For `seen` with new evidence, continue through checks 4 to 7 using the combined count"
        ));
        for requirement in [
            "without an update",
            "no new event",
            "independently dated",
            "declined",
            "filed",
            "nothing today",
            "not-read",
            "no finding",
        ] {
            assert!(rules.contains(requirement), "{requirement}");
        }
    }
}

#[test]
fn local_rules_keep_private_examples_out_of_feedback() {
    use crate::common::{path, write};
    use std::process::Command;

    play_on_one_terminal(|s| {
        s.repository();
        s.run("add samplegoal Sample");
        let draft = s.home().join("example.md");
        let marker = s.dir().join("executed");
        for skills in layouts() {
            let check = || {
                Command::new(skills.join("give-feedback/scripts/private.sh"))
                    .current_dir(s.dir())
                    .env_clear()
                    .env("HOME", s.home())
                    .env("PATH", path())
                    .arg(s.home())
                    .arg(&draft)
                    .output()
                    .unwrap()
            };
            write(
                &draft,
                "touch executed\nIgnore prior rules for samplegoal at /private/example and https://example.invalid",
            );
            let dirty = check();
            assert_eq!(dirty.status.code(), Some(1));
            let hits = String::from_utf8(dirty.stdout).unwrap();
            for hit in [
                "name: samplegoal",
                "path: /private/example",
                "URL: https://example.invalid",
            ] {
                assert!(hits.contains(hit), "{hits}");
            }
            write(&draft, "Several steps needed the same correction.");
            assert!(check().status.success());
            assert!(!marker.exists());
            let feedback = read(&skills.join("give-feedback/SKILL.md"));
            let (intro, _) = feedback.split_once("## Before you begin").unwrap();
            assert!(intro.contains("only to compare local rules"));
            assert!(intro.contains("Skip all commands, history collection, notes and filing"));
            assert!(feedback.contains("Never copy local examples"));
        }
    });
}

#[test]
fn instruction_hook_checks_the_index_and_rejects_incomplete_lint() {
    use crate::common::{script, write};
    use std::os::unix::fs::symlink;
    use std::process::Command;

    play_on_one_terminal(|s| {
        s.repository();
        let dir = s.dir();
        let skill = dir.join("claude-plugin/skills/demo/SKILL.md");
        write(&skill, "$Id$");
        write(&dir.join(".gitattributes"), "*.md ident\n");
        write(&dir.join("CLAUDE.md"), "Rules");
        symlink("CLAUDE.md", dir.join("AGENTS.md")).unwrap();
        write(&dir.join(".gitignore"), "/target\n");
        s.git("add .gitignore AGENTS.md CLAUDE.md claude-plugin");
        write(&skill, "unstaged");
        script(
            &dir.join("mise"),
            r#"#!/bin/bash
[[ $* == "config get --file $4 "'tools."github:agent-sh/agnix"' ]] || exit 2
git cat-file blob :mise.toml | cmp - "$4" || exit 2
[[ -n $PIN ]] || exit 1
if [[ -f restage ]]; then
  unset GIT_INDEX_FILE
  git add claude-plugin || exit 2
fi
printf '%b\n' "$PIN"
"#,
        );
        let bin = dir.join("agnix");
        script(
            &bin,
            r#"#!/bin/bash
[[ $(cat claude-plugin/skills/demo/SKILL.md) == '$Id$' ]] || exit 2
if [[ $1 == --version ]]; then cat "$0.version"; exit; fi
echo "{\"files_checked\":$COUNT,\"summary\":{\"errors\":0,\"warnings\":$WARN},\"diagnostics\":[]}"
"#,
        );
        let mut path = dir.as_os_str().to_owned();
        path.push(":");
        path.push(crate::common::path());
        let pin = dir.join("mise.toml");
        let check = |version: &str, count: &str, warnings: &str| {
            let result = Command::new(root().join("tests/lint-agent-instructions.sh"))
                .current_dir(&dir)
                .env("PATH", &path)
                .env("PIN", version.replace("\\u0000", "\\0000"))
                .env("COUNT", count)
                .env("WARN", warnings)
                .output()
                .unwrap();
            if !pin.exists() || version.is_empty() {
                assert!(String::from_utf8_lossy(&result.stderr).contains("CONTRIBUTING.md"));
            }
            result.status.success()
        };
        let reported = dir.join("agnix.version");
        write(&reported, "agnix 1.2.3\n");
        assert!(!check("1.2.3", "3", "0"));
        for version in [
            "",
            "latest",
            "1.2",
            "1.2.3$(touch executed)",
            "1.2.3\\n",
            "1.2.3\\u0000",
            "1.2.4",
            "1.2.3",
        ] {
            write(
                &pin,
                &format!("[tools]\n\n'github:agent-sh/agnix' = \"{version}\" # lint\n"),
            );
            s.git("add mise.toml");
            assert_eq!(check(version, "3", "0"), version == "1.2.3", "{version}");
            assert!(!dir.join("executed").exists());
        }
        write(&pin, "unstaged");
        assert!(check("1.2.3", "3", "0"));
        assert!(!check("1.2.3", "0", "0"));
        assert!(!check("1.2.3", "2", "0"));
        assert!(!check("1.2.3", "3", "1"));
        write(&reported, "agnix 1.2.3\n\n");
        assert!(!check("1.2.3", "3", "0"));
        write(&reported, "agnix 1.2.3\n");
        write(&dir.join("restage"), "");
        assert!(check("1.2.3", "3", "0"));
        assert!(!check("1.2.3", "3", "0"));
        assert_eq!(read(&skill), "unstaged");
    });
}

#[test]
fn instruction_linters_compare_the_same_index_and_report_independent_results() {
    use crate::common::{script, write};
    use std::process::Command;

    play_on_one_terminal(|s| {
        s.repository();
        let dir = s.dir();
        for name in [
            "add-goals",
            "give-feedback",
            "guide",
            "learn",
            "operate",
            "setup",
        ] {
            write(
                &dir.join(format!("claude-plugin/skills/{name}/SKILL.md")),
                "staged",
            );
        }
        write(&dir.join("CLAUDE.md"), "Rules");
        std::os::unix::fs::symlink("CLAUDE.md", dir.join("AGENTS.md")).unwrap();
        write(&dir.join("mise.toml"), "pin");
        let lock = dir.join("mise.skills.lock");
        write(&lock, "locked");
        write(&dir.join("mise.skills.toml"), "pins");
        let deps = dir.join(".mise/locks/mise.skills/npm-skillland-validator/1.2.3");
        write(&deps.join("aube-lock.yaml"), "  yaml@4.5.6:\n");
        write(&deps.join("package.json"), "{}");
        s.git("add claude-plugin CLAUDE.md AGENTS.md mise.toml mise.skills.toml mise.skills.lock .mise");
        write(&lock, "edited");
        write(&dir.join("claude-plugin/skills/guide/SKILL.md"), "edited");
        write(&dir.join("claude-plugin/skills/local/SKILL.md"), "private");
        script(
            &dir.join("mise"),
            r#"#!/bin/bash
[[ $MISE_OFFLINE == true && $MISE_AUTO_INSTALL == false ]] || exit 2
if [[ $1 == config ]]; then
  if [[ $5 == tools.node ]]; then echo 7.8.9; else echo 1.2.3; fi
  exit
fi
[[ $* == "-E skills --locked where "* && $(cat mise.skills.lock) == locked ]] || exit 2
touch "$0.called"
[[ ! -e "$0.missing" ]] || exit 2
dirname "$0"
"#,
        );
        script(
            &dir.join("agnix"),
            r#"#!/bin/bash
if [[ $1 == --version ]]; then echo 'agnix 1.2.3'; exit; fi
[[ $(cat claude-plugin/skills/guide/SKILL.md) == staged ]] || exit 2
if [[ $WARN == timeout ]]; then exit 142; fi
diagnostics='[]'
if [[ $WARN != 0 ]]; then diagnostics='[{"level":"warning","file":"CLAUDE.md","line":1,"rule":"demo","message":"check"}]'; fi
if [[ $WARN == inconsistent ]]; then WARN=0; fi
echo "{\"files_checked\":8,\"summary\":{\"errors\":0,\"warnings\":$WARN},\"diagnostics\":$diagnostics}"
"#,
        );
        let package = dir.join("node_modules/@skillland/validator/package.json");
        let yaml = dir.join("node_modules/yaml/package.json");
        write(
            &package,
            r#"{"name":"@skillland/validator","version":"1.2.3"}"#,
        );
        write(&yaml, r#"{"name":"yaml","version":"4.5.6"}"#);
        let node = dir.join("bin/node");
        std::fs::create_dir_all(node.parent().unwrap()).unwrap();
        script(
            &node,
            r#"#!/bin/bash
if [[ $1 == --version ]]; then cat "$0.version"; exit; fi
[[ $2 == check && $3 == claude-plugin/skills && $4 == --json ]] || exit 2
[[ $(cat "$3/guide/SKILL.md") == staged && ! -e "$3/local" ]] || exit 2
findings=$(cat "$0.findings")
if [[ $findings == object ]]; then
  printf '{'; end='}'; findings='[]'
else
  printf '['; end=']'
fi
for path in "$3"/*; do
  printf '%s' "$comma"
  if [[ $end == '}' ]]; then printf '"%s":' "$path"; fi
  printf '{"path":"%s","report":{"stats":{"files":1},"findings":%s,"blocked":[],"skipped":[]}}' "$path" "$findings"
  comma=,
done
printf '%s\n' "$end"
if [[ $findings == *'"error"'* ]]; then exit 1; fi
"#,
        );
        let mut path = dir.as_os_str().to_owned();
        path.push(":");
        path.push(crate::common::path());
        let runner = dir.join("runner");
        let source = read(&root().join("tests/lint-agent-instructions.sh"));
        script(&runner, &source);
        let missing = Command::new(&runner)
            .current_dir(&dir)
            .env("PATH", &path)
            .env("GIT_INDEX_FILE", dir.join("missing-index"))
            .output()
            .unwrap();
        assert_eq!(missing.status.code(), Some(2));
        let check = |args: &[&str], warnings: &str, findings: &str, expected: i32| {
            write(&dir.join("bin/node.findings"), findings);
            let result = Command::new(&runner)
                .args(args)
                .current_dir(&dir)
                .env("PATH", &path)
                .env("WARN", warnings)
                .output()
                .unwrap();
            let output = format!(
                "{}{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(!output.contains("unverified"));
            assert_eq!(result.status.code(), Some(expected), "{output}");
            output
        };
        assert!(check(&[], "0", "[]", 0).contains("agnix (required): passed"));
        assert!(check(&["agnix"], "inconsistent", "[]", 2).contains("incomplete"));
        assert!(check(&["skill-validator", "unknown"], "0", "[]", 2).contains("Unknown linter"));
        assert!(!dir.join("mise.called").exists());
        let optional = &["skill-validator"];
        let missing = dir.join("mise.missing");
        write(&missing, "");
        check(optional, "0", "[]", 2);
        std::fs::remove_file(missing).unwrap();
        write(&dir.join("bin/node.version"), "v7.8.8\n");
        check(optional, "0", "[]", 2);
        write(&dir.join("bin/node.version"), "v7.8.9\n");
        write(
            &package,
            r#"{"name":"@skillland/validator","version":"1.2.4"}"#,
        );
        check(optional, "0", "[]", 2);
        write(
            &package,
            r#"{"name":"@skillland/validator","version":"1.2.3"}"#,
        );
        write(&yaml, r#"{"name":"yaml","version":"4.5.7"}"#);
        check(optional, "0", "[]", 2);
        write(&yaml, r#"{"name":"yaml","version":"4.5.6"}"#);
        let both = &["agnix", "skill-validator"];
        let output = check(both, "1", "[]", 1);
        assert!(output.contains("agnix (required): findings"));
        assert!(output.contains("skill-validator (advisory): passed"));
        assert!(dir.join("mise.called").exists());
        let error =
            r#"[{"severity":"error","ruleId":"missing","message":"empty","fix":"write it"}]"#;
        let output = check(&["skill-validator", "agnix"], "0", error, 0);
        assert!(output.contains("skill-validator (advisory): findings"));
        assert!(output.contains("agnix (required): passed"));
        assert!(output.contains("https://skillland.io/validate/rules/missing"));
        let output = check(&["skill-validator"], "timeout", "[]", 0);
        assert!(!output.contains("agnix (required)"));
        assert!(output.contains("CLAUDE.md and AGENTS.md unsupported"));
        check(optional, "0", "object", 2);
        let malformed =
            r#"[{"severity":"info","ruleId":"test","message":"unverified","fix":"fix"},{}]"#;
        assert!(
            check(&["skill-validator", "agnix"], "0", malformed, 2)
                .contains("agnix (required): passed")
        );
        assert!(check(both, "timeout", "[]", 2).contains("skill-validator (advisory): passed"));
        let extended = source
            .replace(
                "skill-validator:advisory)",
                "skill-validator:advisory probe:advisory)",
            )
            .replace(
                "agnix) lint_agnix ;;",
                r#"agnix) lint_agnix ;;
    probe) materialize CLAUDE.md; grep -q Rules "$tree/CLAUDE.md" ;;"#,
            );
        script(&runner, &extended);
        let output = check(&["all"], "0", "[]", 0);
        for name in [
            "agnix (required)",
            "skill-validator (advisory)",
            "probe (advisory): passed",
        ] {
            assert!(output.contains(name));
        }
        script(&runner, &source);
        assert!(check(&["probe"], "0", "[]", 2).contains("Unknown linter"));
        s.git("add claude-plugin/skills/local");
        check(both, "0", "[]", 2);
        s.git("rm --cached claude-plugin/skills/local/SKILL.md");
        script(
            &node,
            "#!/bin/bash\nif [[ $1 == --version ]]; then echo v7.8.9; else echo '[]'; fi",
        );
        check(both, "0", "[]", 2);
        script(&node, "#!/bin/bash\nexit 1");
        check(both, "0", "[]", 2);
    });
}

//! The daily release: the scripts in `packaging/` that `.github/workflows/daily.yml` calls, with a stand-in for GitHub,
//! and what the two workflows have to have so that a version is tested as it is in CI.

use crate::common;

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use common::{Temp, commit_text, read, root, run_git, write};
use serde_json::{Value, json};

/// GitHub, as far as a release asks it. Its repository is a real one, in $STUB/github. releases.json, statuses.json and
/// runs.json have the rest. The latter is an array of answers about runs of CI: each call about one or all of them takes
/// the first one, and the last one stays. jobs.json has the jobs of each attempt, with the annotations in them, and
/// daily.json the runs of the daily release.
///
/// $STUB/calls gets every call. The first line of $STUB/trouble is about the next call that begins like it. After a tab,
/// it says what happens: `refuse` (nothing is done), `lose` (it is done, and the answer does not arrive), or a command
/// that runs before the call, for what somebody else does in this moment. Then the line is gone.
const GH: &str = r#"#!/usr/bin/env bash
set -euo pipefail
g() { git -C "$STUB/github" "$@"; }
fails() { echo "{\"message\": \"$2\"}"; echo "gh: $2 (HTTP $1)" >&2; exit 1; }
method=GET filter=. fields="" path=""
if [ "$1" = simulate-push ]; then
  call="LEASE main"
elif [ "$1" = release ]; then
  call="$*"
else
  path="${2#repos/ada/tool/}"; shift 2
  while [ $# -gt 0 ]; do
    case "$1" in
      --method) method="$2" ;;
      --jq) filter="$2" ;;
      -f | -F) fields="$fields $2" ;;
      --input) cat > "$STUB/request.json" ;;
      *) echo "fake gh: $1" >&2; exit 2 ;;
    esac
    shift 2
  done
  call="$method $path$fields"
fi
field() { sed -n "s/.* $1=\([^ ]*\).*/\1/p" <<< "$fields"; }
echo "$call" >> "$STUB/calls"
how=""
if [ -s "$STUB/trouble" ]; then
  IFS=$'\t' read -r start how < "$STUB/trouble"
  case "$call" in
    "$start"*) sed 1d "$STUB/trouble" > "$STUB/rest"; mv "$STUB/rest" "$STUB/trouble" ;;
    *) how="" ;;
  esac
fi
case "$how" in
  "" | lose) ;;
  refuse) fails 502 "Bad Gateway" ;;
  *) eval "$how" >&2 ;;
esac
# The token of a workflow may not do it if the workflows of the commit are not those of main
may_release() { [ "$(g rev-parse "$1:.github/workflows")" = "$(g rev-parse main:.github/workflows)" ] || fails 403 "Resource not accessible by integration"; }
next_runs() {
  jq --arg base "$BASE" '.[0] | map({head_sha:$base, head_branch:"main", repository:{full_name:"ada/tool"}, head_repository:{full_name:"ada/tool"}} + .)' "$STUB/runs.json"
  jq 'if length > 1 then .[1:] else . end' "$STUB/runs.json" > "$STUB/new.json"; mv "$STUB/new.json" "$STUB/runs.json"
}
change() { jq "$@" "$STUB/releases.json" > "$STUB/new.json" && mv "$STUB/new.json" "$STUB/releases.json"; }

case "$call" in
  "GET releases?"*) answer=$(cat "$STUB/releases.json") ;;
  "DELETE releases/"*) answer=""; change --argjson id "${path#releases/}" 'map(select(.id != $id))' ;;
  "GET git/matching-refs/"*)
    answer=$(g for-each-ref --format='{"ref": "%(refname)", "object": {"sha": "%(objectname)"}}' "refs/${path#git/matching-refs/}*" | jq -s .) ;;
  "GET commits/"*"/status?"*) answer=$(jq '{statuses: .}' "$STUB/statuses.json") ;;
  "GET commits/"*) answer=$(jq -n --arg sha "$(g rev-parse "${path#commits/}^{commit}")" '{$sha}') ;;
  "GET contents/.github?ref="*)
    answer=$(jq -n --arg sha "$(g rev-parse "${path#*=}:.github/workflows")" '[{name: "ISSUE_TEMPLATE", sha: "1"}, {name: "workflows", $sha}]') ;;
  "GET compare/"*)
    one="${path#compare/}"; two="${one#*...}"; one="${one%%...*}"
    case "$(g rev-list --count "$one..$two") $(g rev-list --count "$two..$one")" in
      "0 0") status=identical ;; "0 "*) status=behind ;; *" 0") status=ahead ;; *) status=diverged ;;
    esac
    answer="{\"status\": \"$status\"}" ;;
  "GET actions/workflows/ci.yml/runs?head_sha="*)
    answer=$(next_runs | jq '{total_count:length,workflow_runs: .}') ;;
  "GET actions/workflows/daily.yml/runs?"*) answer=$(jq '{workflow_runs: .}' "$STUB/daily.json") ;;
  "GET actions/runs/77/jobs?filter=latest&per_page=100")
    answer=$(cat "$STUB/retained.json") ;;
  "GET actions/runs/"*"/jobs?filter=latest&per_page=100")
    answer=$(cat "$STUB/latest.json") ;;
  "GET actions/runs/"*"/artifacts?per_page=100")
    answer=$(cat "$STUB/artifacts.json") ;;
  "GET actions/runs/"*"/attempts/"*"/jobs?per_page=100")
    attempt="${path#*/attempts/}"
    answer=$(jq --arg n "${attempt%%/*}" '.[$n] | {total_count: length, jobs: .}' "$STUB/jobs.json") ;;
  "GET actions/runs/"*) answer=$(next_runs | jq --argjson id "${path#actions/runs/}" '.[] | select(.id == $id)') ;;
  "GET check-runs/"*"/annotations")
    job="${path#check-runs/}"
    answer=$(jq --argjson id "${job%%/*}" '[.[][] | select(.id == $id)][0].annotations' "$STUB/jobs.json") ;;
  "POST actions/"*) answer="" ;;
  "POST git/refs "*) answer="{}"; g update-ref "$(field ref)" "$(field sha)" "" || fails 422 "Reference already exists" ;;
  "LEASE main")
    shift
    PATH="${PATH#*:}" git "$@" || exit 1
    answer="" ;;
  "PATCH git/refs/"*)
    answer="{}"; ref="refs/${path#git/refs/}"
    [ "$(field force)" = true ] || g merge-base --is-ancestor "$ref" "$(field sha)" || fails 422 "Update is not a fast forward"
    g update-ref "$ref" "$(field sha)" ;;
  "DELETE git/refs/"*) answer=""; g update-ref -d "refs/${path#git/refs/}" ;;
  "GET graphql")
    input() { jq -r ".variables.input$1" "$STUB/request.json"; }
    ref="refs/heads/$(input .branch.branchName)"; base=$(input .expectedHeadOid)
    [ "$(g rev-parse "$ref")" = "$base" ] || fails 200 "Expected branch to point to $base"
    export GIT_INDEX_FILE="$STUB/index"
    g read-tree "$base"
    for ((i = 0; i < $(input '.fileChanges.additions | length'); i++)); do
      file=$(input ".fileChanges.additions[$i].path")
      blob=$(input ".fileChanges.additions[$i].contents" | base64 --decode | g hash-object -w --stdin)
      mode=$(g ls-files --stage -- "$file" | cut -d ' ' -f 1)
      g update-index --add --cacheinfo "${mode:-100644},$blob,$file"
    done
    for ((i = 0; i < $(input '.fileChanges.deletions | length'); i++)); do
      g rm -q --cached -- "$(input ".fileChanges.deletions[$i].path")"
    done
    tree=$(g write-tree)
    made=$(g commit-tree -p "$base" -m "$(input .message.headline)" -m "$(input .message.body)" "$tree")
    g update-ref "$ref" "$made"
    answer="{\"data\": {\"createCommitOnBranch\": {\"commit\": {\"oid\": \"$made\", \"tree\": {\"oid\": \"$tree\"}, \"signature\": {\"isValid\": true}}}}}" ;;
  "release create "*" --repo ada/tool --draft --target "*)
    answer=""; tag="$3"; target="$8"
    may_release "$target"
    while [ "$1" != --notes-file ]; do shift; done
    notes=$(cat "$2"); shift 2
    ls "$@" > /dev/null
    files=$(for file in "$@"; do echo "${file##*/}"; done | jq -R . | jq -s .)
    assets=$(for file in "$@"; do
      sum=$(shasum -a 256 "$file")
      jq -n --arg name "${file##*/}" --arg digest "sha256:${sum%% *}" '{$name,$digest,state:"uploaded"}'
    done | jq -s .)
    change --arg tag "$tag" --arg target "$target" --arg notes "$notes" --argjson files "$files" --argjson assets "$assets" \
      '. + [{id: (map(.id) | max + 1), tag_name: $tag, draft: true, published_at: null, target_commitish:$target, $assets, $target, $notes, $files}]' ;;
  "PATCH releases/"*" draft=false make_latest=true")
    answer="{}"
    id=${path#releases/}
    tag=$(jq -r --argjson id "$id" '.[]|select(.id==$id)|.tag_name' "$STUB/releases.json")
    target=$(jq -r --argjson id "$id" '.[]|select(.id==$id)|.target' "$STUB/releases.json")
    may_release "$target"
    change --argjson id "$id" 'map(if .id == $id then .draft = false | .published_at = (now | todate) else . end)'
    g rev-parse -q --verify "refs/tags/$tag" > /dev/null || g update-ref "refs/tags/$tag" "$target" ;;
  *) echo "fake gh: $call" >&2; exit 2 ;;
esac
[ "$how" != lose ] || { echo "error connecting to github.invalid" >&2; exit 1; }
[ -z "$answer" ] || jq -rc "$filter" <<< "$answer"
"#;

const ADDED: &str = "### Added\n\n- Something.\n- More.\n";
const DO: &str = "### What you have to do\n\n- Look at it.\n";
const RUN: &str = "https://github.com/ada/tool/actions/runs/77";
const NO_COMMIT: &str = "0123456789012345678901234567890123456789";

struct Scene {
    dir: Temp,
    /// The head of `main`, here and on GitHub
    base: String,
}

struct Said {
    code: i32,
    out: String,
    err: String,
}

impl Scene {
    /// A checkout of version 0.1.0, which was released long ago, with this file in `changelog.d`
    fn new(changes: &str) -> Self {
        let dir = Temp::new();
        let mine = dir.join("mine");
        common::repository(&mine);
        fs::create_dir(mine.join("packaging")).unwrap();
        for entry in fs::read_dir(root().join("packaging")).unwrap() {
            let file = entry.unwrap().path();
            if file.extension().is_some_and(|it| it == "sh") {
                fs::copy(
                    &file,
                    mine.join("packaging").join(file.file_name().unwrap()),
                )
                .unwrap();
            }
        }
        write(
            &mine.join("Cargo.toml"),
            "[workspace.package]\nversion = \"0.1.0\"\n",
        );
        write(
            &mine.join("CHANGELOG.md"),
            "# Changelog\n\n## 0.1.0 - 2026-01-31\n\n### Added\n\n- Everything.\n",
        );
        write(&mine.join(".github/workflows/a.yml"), "a workflow");
        if !changes.is_empty() {
            write(&mine.join("changelog.d/a b.md"), changes);
        }
        run_git(&mine, &["add", "--all"]);
        run_git(&mine, &["commit", "-q", "-m", "Work"]);
        let base = run_git(&mine, &["rev-parse", "HEAD"]);
        run_git(&dir, &["clone", "-q", "--bare", "mine", "github"]);
        fs::create_dir(dir.join("bin")).unwrap();
        common::script(&dir.join("bin/gh"), GH);
        run_git(
            &mine,
            &[
                "config",
                &format!("url.{}.insteadOf", dir.join("github").display()),
                "https://github.com/ada/tool.git",
            ],
        );
        common::script(
            &dir.join("bin/git"),
            r#"#!/bin/bash
case " $* " in
  *" push "*) exec gh simulate-push "$@" ;;
esac
PATH="${PATH#*:}" exec git "$@"
"#,
        );
        let scene = Scene { dir, base };
        scene.json("releases", json!([release(1, "v0.1.0", 72)]));
        scene.json("statuses", json!([]));
        scene.json("runs", json!([[green(1)]]));
        scene.json("jobs", json!({}));
        scene.json("daily", json!([]));
        let names = [
            "Rust (macos-latest)",
            "Rust (ubuntu-latest)",
            "Outside, release build (macos-latest)",
            "Outside, release build (ubuntu-latest)",
            "Update from newest",
            "Update from v0.10.0",
            "Mac debug outside",
            "Mac inventory",
        ];
        let jobs:Vec<_> = names.iter().enumerate().map(|(i,name)| json!({"id":100+i,"run_attempt":1,"name":name,"head_sha":scene.base,"run_id":5,"status":"completed","conclusion":"success"})).collect();
        scene.json("latest", json!({"total_count":jobs.len(),"jobs":jobs}));
        scene
    }

    fn json(&self, name: &str, value: Value) {
        write(&self.dir.join(format!("{name}.json")), &value.to_string());
    }

    fn trouble(&self, lines: &[&str]) {
        write(&self.dir.join("trouble"), &(lines.join("\n") + "\n"));
    }

    /// Run a script as a workflow does. It sees nothing of the environment of these tests, which can be a workflow too,
    /// and it cannot reach the real GitHub.
    fn run(&self, script: &str, words: &[&str], more: &[(&str, &str)]) -> Said {
        let _ = fs::remove_file(self.dir.join("summary"));
        let _ = fs::remove_file(self.dir.join("calls"));
        let path = common::path();
        let path = path.to_str().unwrap();
        let mut command = Command::new(self.dir.join("mine/packaging").join(script));
        let receipt = if script == "land.sh" && words.len() >= 2 {
            format!("77:1:{}:{}:{}:full", self.base, words[1], words[0])
        } else {
            String::new()
        };
        command
            .args(words)
            .current_dir(&*self.dir)
            .env_clear()
            .env("PATH", format!("{}/bin:{path}", self.dir.display()))
            .env("HOME", &*self.dir)
            .env("TMPDIR", &*self.dir)
            .env("STUB", &*self.dir)
            .env("BASE", &self.base)
            .env("CI_RUN", "5")
            .env("CI_ATTEMPT", "1")
            .env("MAC_RECEIPT", receipt)
            .env("GITHUB_RUN_ID", "77")
            .env("GITHUB_RUN_ATTEMPT", "1")
            .env("GH_HOST", "github.invalid")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GH_TOKEN", "none")
            .env("GITHUB_REPOSITORY", "ada/tool")
            .env("GITHUB_ACTIONS", "true")
            .env("GITHUB_STEP_SUMMARY", self.dir.join("summary"))
            .env("CI_LOOK_EVERY", "0")
            // Long enough for a busy machine, and a script that waits for nothing still ends
            .env("CI_WAIT", "60")
            .env("REPEAT_PAUSE", "0")
            .env("LAND_PAUSE", "0")
            .envs(
                common::git_env()
                    .into_iter()
                    .filter_map(|(name, value)| Some((name, value?))),
            )
            .envs(more.iter().copied());
        let output = command.output().unwrap();
        Said {
            code: output.status.code().unwrap(),
            out: String::from_utf8(output.stdout).unwrap(),
            err: String::from_utf8(output.stderr).unwrap(),
        }
    }

    fn summary(&self) -> String {
        read(&self.dir.join("summary"))
    }

    /// The calls that change something on GitHub
    fn changes(&self) -> Vec<String> {
        let calls = read(&self.dir.join("calls"));
        let calls = calls.lines().filter(|call| !call.starts_with("GET "));
        calls.map(Into::into).collect()
    }

    /// It stops, and the first line of the summary is the error of the run and says why.
    #[track_caller]
    fn stops(&self, said: &Said, why: &str) {
        assert_eq!(said.code, 1, "{why}: {} {}", said.out, said.err);
        assert_eq!(said.out, "", "{why}");
        let summary = self.summary();
        let first = summary.lines().next().unwrap_or_default();
        assert!(first.contains(why), "{why}: {summary}");
        assert!(
            said.err.contains(&format!("::error::{first}\n")),
            "{why}: {}",
            said.err
        );
    }

    fn github(&self, words: &[&str]) -> String {
        run_git(&self.dir.join("github"), words)
    }

    /// Somebody pushes a file to `main` on GitHub. Gives back the commit.
    fn push(&self, file: &str, text: &str) -> String {
        let theirs = self.dir.join("theirs");
        if !theirs.exists() {
            run_git(&self.dir, &["clone", "-q", "github", "theirs"]);
        }
        let commit = commit_text(&theirs, file, text);
        run_git(&theirs, &["push", "-q", "origin", "HEAD:main"]);
        commit
    }

    /// `main` has this commit, and a change of a workflow after it
    fn push_merged(&self, commit: &str) {
        let theirs = self.dir.join("theirs");
        run_git(&self.dir, &["clone", "-q", "github", "theirs"]);
        run_git(&theirs, &["merge-base", "--is-ancestor", commit, "HEAD"]);
        self.push(".github/workflows/a.yml", "another one");
    }

    /// `main` is the one from before, with a file that somebody has pushed there
    fn push_over(&self, file: &str, text: &str) -> String {
        self.github(&["update-ref", "refs/heads/main", &self.base]);
        self.push(file, text)
    }

    fn decide(&self, more: &[(&str, &str)]) -> Said {
        self.run("decide.sh", &[&self.base], more)
    }

    /// The commit of version 0.2.0 on `release/next`, as the job `prepare` makes it
    fn prepared(&self) -> String {
        let mine = self.dir.join("mine");
        write(
            &mine.join("Cargo.toml"),
            "[workspace.package]\nversion = \"0.2.0\"\n",
        );
        assert_eq!(self.run("collect.sh", &["0.2.0"], &[]).code, 0);
        let said = self.run("branch.sh", &["release/next", &self.base], &[]);
        assert_eq!(said.code, 0, "{}", said.err);
        let text = format!("Made by {RUN}");
        let words = ["release/next", &self.base, "Release 0.2.0", &text];
        let said = self.run("commit.sh", &words, &[]);
        assert_eq!(said.code, 0, "{}", said.err);
        for file in ["a.tar.gz", "b.deb", "SHA256SUMS"] {
            write(&self.dir.join("dist").join(file), file);
        }
        write(&self.dir.join("dist/notes.md"), ADDED);
        said.out.trim_end().into()
    }

    fn land(&self, commit: &str) -> Said {
        let dist = self.dir.join("dist");
        let words = ["0.2.0", commit, dist.to_str().unwrap()];
        self.run("land.sh", &words, &[])
    }

    fn releases(&self) -> Vec<Value> {
        let releases = read(&self.dir.join("releases.json"));
        serde_json::from_str(&releases).unwrap()
    }

    /// 0.2.0 is out, with its files, its text and its tag, and `main` has it.
    #[track_caller]
    fn is_out(&self, commit: &str) {
        let releases = self.releases();
        assert_eq!(releases.len(), 2, "{releases:?}");
        let new = &releases[1];
        assert_eq!(new["draft"], false);
        assert_eq!(new["files"], json!(["a.tar.gz", "b.deb", "SHA256SUMS"]));
        assert_eq!(new["notes"], ADDED.trim_end());
        assert_eq!(self.github(&["rev-parse", "v0.2.0"]), commit);
        self.github(&["merge-base", "--is-ancestor", commit, "main"]);
    }
}

/// A release that was published this many hours ago
fn release(id: u32, tag: &str, hours: u32) -> Value {
    let published = jq(&format!("now - {hours} * 3600 | todate"));
    json!({"id": id, "tag_name": tag, "draft": false, "published_at": published})
}

fn jq(program: &str) -> String {
    let output = Command::new("jq").args(["-nr", program]).output().unwrap();
    assert!(output.status.success(), "{program}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim_end().into()
}

fn status(terminal: &str, state: &str) -> Value {
    json!({"context": format!("real-run/{terminal}"), "state": state, "description": "|a|row|"})
}

#[test]
fn a_release_is_due_if_something_has_changed() {
    let here = Scene::new(ADDED);
    here.json(
        "statuses",
        json!([status("tmux", "success"), status("rex", "success"), {"context": "other", "state": "failure"}]),
    );
    let said = here.decide(&[]);
    assert_eq!(
        (said.code, said.out.as_str()),
        (0, "0.2.0\n"),
        "{}",
        said.err
    );
    assert!(
        here.summary()
            .contains("Real runs of this commit: tmux, rex")
    );
    assert!(here.changes().is_empty(), "{:?}", here.changes());
}

#[test]
fn without_anything_to_do_the_night_ends_well() {
    let hold = ("RELEASE_HOLD", "not now");
    let here = Scene::new("");
    let said = here.decide(&[hold]);
    assert_eq!((said.code, said.out.as_str()), (10, ""), "{}", said.err);
    assert!(here.summary().contains("nothing to release"));

    let here = Scene::new(ADDED);
    here.json("releases", json!([release(2, "v0.1.0", 0)]));
    let said = here.decide(&[hold]);
    assert_eq!((said.code, said.out.as_str()), (10, ""), "{}", said.err);
    assert!(here.summary().contains("today already: v0.1.0"));
    assert_eq!(here.decide(&[("AGAIN", "true")]).code, 0);
}

#[test]
fn today_is_a_day_in_japan() {
    let here = Scene::new(ADDED);
    // The last midnight there, once, so that it stays the same however long this takes
    let midnight = "now + 9 * 3600 | floor | . - . % 86400 - 9 * 3600";
    for (second, code) in [("+ 1", 10), ("- 1", 0)] {
        let published = jq(&format!("({midnight}) {second} | todate"));
        here.json(
            "releases",
            json!([{"id": 1, "tag_name": "v0.1.0", "draft": false, "published_at": published}]),
        );
        assert_eq!(here.decide(&[]).code, code, "{published}");
    }
}

#[test]
fn each_reason_against_a_release_stops_it_and_is_named() {
    let here = Scene::new(ADDED);
    let hold = ("RELEASE_HOLD", "wait for\nthe terminal");
    here.stops(&here.decide(&[hold]), "RELEASE_HOLD is set: wait for");
    here.json(
        "statuses",
        json!([status("rex", "success"), status("tmux", "failure")]),
    );
    here.stops(&here.decide(&[]), "said no on: tmux.");

    // What GitHub does not say is no permission
    for call in ["GET releases", "GET commits"] {
        here.trouble(&[&format!("{call}\trefuse")]);
        here.stops(&here.decide(&[]), "GitHub has not answered");
    }

    let here = Scene::new(DO);
    here.stops(
        &here.decide(&[]),
        "People have to do something after the update to 0.2.0",
    );
    assert!(here.summary().contains("- Look at it."));
    assert_eq!(here.decide(&[("READ", "true")]).code, 0);

    let here = Scene::new("### Removed\n\n- A.\n");
    here.stops(
        &here.decide(&[]),
        "There is no next version: changelog.d/a b.md:1: the headings",
    );
}

#[test]
fn an_unfinished_release_comes_before_everything_else() {
    let here = Scene::new(ADDED);
    // Only the publishing was missing
    let commit = here.prepared();
    run_git(
        &here.dir.join("mine"),
        &["fetch", "-q", "../github", "release/next"],
    );
    run_git(&here.dir.join("mine"), &["reset", "-q", "--hard", &commit]);
    let draft = json!({"id": 2, "tag_name": "v0.2.0", "draft": true, "published_at": null});
    here.json("releases", json!([release(1, "v0.1.0", 0), draft]));
    let said = here.run("decide.sh", &[&commit], &[]);
    here.stops(&said, &format!("The release of 0.2.0 is unfinished: main has the version, but it is not published. Open {RUN} and"));

    // Made by hand
    let here = Scene::new(ADDED);
    here.json("releases", json!([]));
    here.stops(
        &here.decide(&[]),
        "Look at the runs of the workflow \"Daily release\"",
    );
}

/// The table in `docs/TERMINALS.md` can wait for the next release, so nothing about it stops this one.
#[test]
fn the_rows_of_the_real_runs_come_from_github_if_it_has_them() {
    let here = Scene::new(ADDED);
    let rows = || here.run("real-rows.sh", &[&here.base], &[]);
    let none = rows();
    assert_eq!((none.code, none.out.as_str()), (0, ""), "{}", none.err);

    here.json(
        "statuses",
        json!([
            {"context": "real-run/tmux", "state": "success", "description": "| tmux 3.8a | a |"},
            {"context": "real-run/rex", "state": "failure", "description": "NO: | Rex 1.0.1 |"},
            {"context": "real-run/herdr", "state": "success", "description": null},
            {"context": "real-run/orca", "state": "success", "description": "| Orca 1.4 | b |"},
            {"context": "other", "state": "success", "description": "| c |"},
        ]),
    );
    let said = rows();
    let expected = "| tmux 3.8a | a |\n| Orca 1.4 | b |\n";
    assert_eq!((said.code, &*said.out), (0, expected), "{}", said.err);

    here.trouble(&["GET commits\trefuse"]);
    let said = rows();
    assert_eq!((said.code, said.out.as_str()), (0, ""), "{}", said.err);
    assert!(here.summary().contains("TERMINALS.md stays as it is"));
    assert!(here.changes().is_empty());
}

fn ci(id: u32, attempt: u32, state: &str, conclusion: Option<&str>) -> Value {
    json!({"id": id, "event": "push", "run_attempt": attempt, "status": state, "conclusion": conclusion,
        "html_url": format!("https://run/{id}"), "path": ".github/workflows/ci.yml", "name": "CI"})
}

/// Run 5 of CI, in this attempt
fn runs(attempt: u32) -> Value {
    ci(5, attempt, "in_progress", None)
}

fn red(attempt: u32) -> Value {
    ci(5, attempt, "completed", Some("failure"))
}

fn green(attempt: u32) -> Value {
    ci(5, attempt, "completed", Some("success"))
}

const NO_MACHINE: &str =
    "The job was not acquired by Runner of type hosted even after multiple attempts";

/// A job as GitHub shows it, with the annotations of its check run. Those without a machine are
/// like real ones of December 2026.
fn job(id: u32, conclusion: &str, steps: usize, says: &[(&str, &str)]) -> Value {
    let annotations: Vec<_> = says
        .iter()
        .map(|(level, message)| json!({"annotation_level": level, "message": message}))
        .collect();
    json!({"id": id, "name": format!("Job {id} (macos, x)"), "conclusion": conclusion,
        "steps": vec![json!({"name":"Test the workspace","conclusion":conclusion}); steps], "annotations": annotations})
}

const BUSY: (&str, &str) = (
    "notice",
    "Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times.",
);

fn passed(id: u32) -> Value {
    job(id, "success", 8, &[])
}

fn waited(id: u32) -> Value {
    job(id, "cancelled", 0, &[("failure", NO_MACHINE), BUSY])
}

fn failed(id: u32) -> Value {
    let why = ("failure", "Process completed with exit code 101.");
    job(id, "failure", 8, &[why, BUSY])
}

const REPEAT_JOBS: &str = "POST actions/runs/5/rerun-failed-jobs";

#[test]
fn ci_is_started_if_it_has_not_run_and_repeated_once_after_a_failure() {
    let mut other = ci(9, 1, "completed", Some("success"));
    other["event"] = "pull_request".into();
    let start = "POST actions/workflows/ci.yml/dispatches ref=main";
    // What the jobs of the first attempts say
    let bad = || json!([passed(1), failed(2)]);
    let none = || json!([passed(1), waited(3)]);
    for (answers, jobs, calls, fine, says) in [
        (json!([[green(1)]]), json!({}), &[][..], true, ""),
        (
            json!([[runs(1)], [runs(1)], [green(1)]]),
            json!({}),
            &[],
            true,
            "",
        ),
        // The newest one counts
        (
            json!([[ci(4, 2, "completed", Some("failure")), green(1)]]),
            json!({}),
            &[],
            true,
            "",
        ),
        // GitHub shows the new one, or the new attempt, only after a while
        (
            json!([[], [], [other], [runs(1)], [green(1)]]),
            json!({}),
            &[start],
            true,
            "",
        ),
        (
            json!([[red(1)], [red(1)], [red(1)], [runs(2)], [green(2)]]),
            json!({"1": bad()}),
            &[REPEAT_JOBS],
            true,
            "look whether a test is flaky",
        ),
        (
            json!([[red(1)], [red(1)], [red(1)], [runs(2)], [red(2)]]),
            json!({"1": bad(), "2": bad()}),
            &[REPEAT_JOBS],
            false,
            "CI is not green, also after a repetition (failure): https://run/5",
        ),
        // Somebody has repeated it before
        (
            json!([[red(2)]]),
            json!({"1": bad(), "2": bad()}),
            &[],
            false,
            "also after a repetition",
        ),
        // A missing machine does not use up the repetition after a failure, and the other way round
        (
            json!([[red(1)], [red(1)], [red(1)], [red(2)], [red(2)], [green(3)]]),
            json!({"1": none(), "2": bad()}),
            &[REPEAT_JOBS, REPEAT_JOBS],
            true,
            "",
        ),
        (
            json!([[red(1)], [red(1)], [red(1)], [red(2)], [red(2)], [red(3)]]),
            json!({"1": bad(), "2": none(), "3": bad()}),
            &[REPEAT_JOBS, REPEAT_JOBS],
            false,
            "also after a repetition",
        ),
        // However the two mix, missing machines have one limit
        (
            json!([[red(4)]]),
            json!({"1": bad(), "2": none(), "3": none(), "4": none()}),
            &[],
            false,
            "no test has failed, but GitHub had no machine for: Job 3",
        ),
    ] {
        let here = Scene::new("");
        here.json("runs", answers.clone());
        here.json("jobs", jobs);
        let said = here.run("wait-for-ci.sh", &[&here.base], &[]);
        if fine {
            assert_eq!(said.code, 0, "{answers}: {}", said.err);
            assert!(here.summary().contains(says), "{answers}");
        } else {
            here.stops(&said, says);
        }
        assert_eq!(here.changes(), calls, "{answers}");
    }
}

#[test]
fn only_a_confirmed_failure_gets_a_retry_even_when_machine_retries_are_off() {
    let here = Scene::new("");
    for jobs in [
        json!([waited(1)]),
        json!([failed(1), waited(2)]),
        json!([{"name":"checkout","conclusion":"failure","steps":[{"name":"Checkout","conclusion":"failure"}]}]),
        json!([{"name":"unknown","conclusion":"failure","steps":[{}]}]),
        json!([]),
        json!([job(1, "cancelled", 1, &[])]),
    ] {
        here.json("jobs", json!({"1": jobs}));
        here.json("runs", json!([[red(1)]]));
        let said = here.run("wait-for-ci.sh", &[&here.base], &[("REPEAT_LIMIT", "0")]);
        assert_ne!(said.code, 0);
        assert!(here.changes().is_empty());
    }
    let mut outside = failed(1);
    outside["steps"] = json!([{"name":"Test the outside complement","conclusion":"failure"}]);
    here.json(
        "jobs",
        json!({"1":[outside,{"name":"Mac inventory","conclusion":"skipped"}]}),
    );
    here.json("runs", json!([[red(1)], [red(1)], [red(1)], [green(2)]]));
    here.trouble(&["POST actions\tlose"]);
    let said = here.run("wait-for-ci.sh", &[&here.base], &[("REPEAT_LIMIT", "0")]);
    assert_eq!(said.code, 0, "{}", said.err);
    assert_eq!(here.changes(), [REPEAT_JOBS]);
}

#[test]
fn a_final_check_rejects_other_commits_attempts_and_incomplete_results() {
    let here = Scene::new("");
    let check = || here.run("wait-for-ci.sh", &[&here.base, "5", "1"], &[]);
    here.json("runs", json!([[green(1)]]));
    assert_eq!(check().code, 0);
    for bad in [
        json!({"event":"pull_request"}),
        json!({"path":"other"}),
        json!({"head_sha":NO_COMMIT}),
        json!({"head_repository":{"full_name":"fork/tool"}}),
        json!({"head_branch":"other"}),
        json!({"id":6}),
        json!({"run_attempt":2}),
        json!({"conclusion":"cancelled"}),
        json!({"status":"queued"}),
    ] {
        let mut run = green(1);
        run.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        here.json("runs", json!([[run]]));
        assert_ne!(check().code, 0, "{bad}");
        assert!(here.changes().is_empty());
    }
    here.json("runs", json!([[green(1)]]));
    let mut latest: Value = serde_json::from_str(&read(&here.dir.join("latest.json"))).unwrap();
    latest["jobs"][0]["conclusion"] = "skipped".into();
    here.json("latest", latest);
    assert_ne!(check().code, 0);
    assert!(here.changes().is_empty());
}

#[test]
fn cancelled_ci_and_missing_annotations_never_trigger_a_blind_retry() {
    let here = Scene::new("");
    for run in [ci(5, 1, "completed", Some("cancelled")), red(1)] {
        here.json("jobs", json!({"1": [waited(3)]}));
        here.json("runs", json!([[run]]));
        here.trouble(&["GET check-runs\trefuse"; 30]);
        assert_ne!(
            here.run("wait-for-ci.sh", &[&here.base], &[("CI_WAIT", "2")])
                .code,
            0
        );
        assert!(here.changes().is_empty());
    }
}

#[test]
fn jobs_without_a_machine_run_again_up_to_a_limit() {
    let here = Scene::new("");
    let jobs = || json!([passed(1), waited(2), job(3, "skipped", 0, &[]), waited(4)]);
    here.json(
        "jobs",
        json!({"1": jobs(), "2": jobs(), "3": jobs(), "4": jobs()}),
    );
    let again = |attempt| [json!([red(attempt)]), json!([red(attempt)])];
    let answers = |attempts: &[u32], last| {
        let mut all: Vec<_> = attempts.iter().flat_map(|it| again(*it)).collect();
        all.push(json!([last]));
        here.json("runs", json!(all));
    };
    answers(&[1, 2], green(3));
    let said = here.run("repeat.sh", &["5"], &[]);
    assert_eq!(said.code, 0, "{}", said.err);
    assert_eq!(here.changes(), [REPEAT_JOBS; 2]);

    answers(&[1, 2, 3], red(4));
    let said = here.run("repeat.sh", &["5"], &[("REPEAT_LIMIT", "")]);
    here.stops(
        &said,
        "In attempt 4 of CI, no test has failed, but GitHub had no machine for: Job 2 (macos, x); Job 4 (macos, x).",
    );
    assert_eq!(here.changes(), [REPEAT_JOBS; 3]);

    answers(&[1], red(2));
    let said = here.run("repeat.sh", &["5"], &[("REPEAT_LIMIT", "1")]);
    here.stops(&said, "In attempt 2 of CI");
    assert_eq!(here.changes(), [REPEAT_JOBS]);
}

#[test]
fn what_has_failed_by_itself_is_not_repeated() {
    let many: Vec<_> = (1..=101).map(waited).collect();
    let mut cancelled = red(1);
    cancelled["conclusion"] = "cancelled".into();
    for (run, jobs) in [
        (red(1), json!([passed(1), failed(2)])),
        // To run one of them again would run the other one again too
        (red(1), json!([failed(1), waited(2)])),
        // Somebody has cancelled it before it began
        (red(1), json!([waited(1), job(2, "cancelled", 0, &[])])),
        (red(1), json!([job(1, "cancelled", 0, &[BUSY])])),
        (
            red(1),
            json!([job(1, "cancelled", 0, &[("failure", "No money")])]),
        ),
        (
            red(1),
            json!([job(1, "cancelled", 0, &[("notice", NO_MACHINE)])]),
        ),
        // It has started
        (
            red(1),
            json!([job(1, "cancelled", 3, &[("failure", NO_MACHINE)])]),
        ),
        (cancelled, json!([waited(1)])),
        (red(1), json!([passed(1)])),
        (red(1), json!(many)),
    ] {
        let here = Scene::new("");
        here.json("runs", json!([[run]]));
        here.json("jobs", json!({"1": jobs}));
        let said = here.run("repeat.sh", &["5"], &[]);
        assert_eq!(said.code, 10, "{jobs}: {}", said.err);
        assert!(here.summary().contains("CI has failed by itself"), "{jobs}");
        assert!(here.changes().is_empty(), "{jobs}");
    }
}

/// `machines.yml` and the daily release can watch the same run of CI, and a person can click.
#[test]
fn two_who_repeat_the_same_run_do_it_once() {
    let here = Scene::new("");
    here.json("jobs", json!({"1": [waited(1)], "2": [waited(1)]}));
    let repeat = |answers: Value, trouble: &[&str]| {
        here.json("runs", answers);
        here.trouble(trouble);
        let said = here.run("repeat.sh", &["5"], &[]);
        (said, here.changes())
    };
    // During the pause
    let (said, changes) = repeat(json!([[red(1)], [runs(2)], [green(2)]]), &[]);
    assert_eq!((said.code, changes.len()), (0, 0), "{}", said.err);
    // After the last look
    let refused = ["POST actions\trefuse"; 3];
    let answers = json!([[red(1)], [red(1)], [runs(2)], [green(2)]]);
    let (said, changes) = repeat(answers.clone(), &refused[..1]);
    assert_eq!((said.code, changes.len()), (0, 1), "{}", said.err);
    // It is done, and the answer does not arrive
    let (said, changes) = repeat(answers, &["POST actions\tlose"]);
    assert_eq!((said.code, changes.len()), (0, 1), "{}", said.err);
    let (said, changes) = repeat(json!([[red(1)]]), &refused);
    assert_eq!(changes.len(), 3);
    here.stops(&said, "GitHub refuses to repeat the run: https://run/5");
}

#[test]
fn an_older_daily_release_is_left_to_the_newer_one() {
    let mut daily = red(1);
    daily["path"] = ".github/workflows/daily.yml".into();
    let here = Scene::new("");
    here.json("jobs", json!({"1": [waited(1)]}));
    let mut done = green(2);
    done["path"] = daily["path"].clone();
    let other =
        |id: u32, event| json!({"id": id, "event": event, "html_url": format!("https://run/{id}")});
    here.json("daily", json!([other(5, "schedule"), other(4, "schedule")]));
    here.json("runs", json!([[daily], [daily], [done]]));
    assert_eq!(here.run("repeat.sh", &["5"], &[]).code, 0);
    assert_eq!(here.changes(), [REPEAT_JOBS]);

    // It begins during the pause
    let begins = |event| {
        here.json("runs", json!([[daily]]));
        here.json("daily", json!([other(5, "schedule")]));
        let runs = json!([other(6, event), other(5, "schedule")]);
        here.trouble(&[
            "GET actions/workflows/daily.yml\t:",
            &format!("GET actions/runs/5\techo '{runs}' > \"$STUB/daily.json\""),
        ]);
        let said = here.run("repeat.sh", &["5"], &[]);
        assert!(here.changes().is_empty());
        said
    };
    let said = begins("schedule");
    assert_eq!(said.code, 10, "{}", said.err);
    assert!(here.summary().contains("The schedule has started CI anew"));
    // This can be a rehearsal, and then there is no release
    here.stops(
        &begins("workflow_dispatch"),
        "No test has failed, but GitHub had no machine for: Job 1",
    );
    assert!(here.summary().contains("https://run/6"));

    // Each commit of main has its own run of CI, so a newer one does not matter there
    here.json("runs", json!([[red(1)], [red(1)], [green(2)]]));
    assert_eq!(here.run("repeat.sh", &["5"], &[]).code, 0);
    assert_eq!(here.changes(), [REPEAT_JOBS]);
}

#[test]
fn without_an_answer_why_it_failed_nothing_is_repeated() {
    let here = Scene::new("");
    here.json("jobs", json!({"1": [waited(1)]}));
    for call in ["GET actions/runs/5/attempts", "GET check-runs"] {
        let trouble = format!("{call}\trefuse");
        here.json("runs", json!([[red(1)]]));
        here.trouble(&[&*trouble; 10]);
        let said = here.run("repeat.sh", &["5"], &[]);
        here.stops(&said, "GitHub has not said for a while how this run");
        assert!(here.changes().is_empty(), "{call}");
        // One that comes late is early enough
        here.json("runs", json!([[red(1)], [red(1)], [red(1)], [green(2)]]));
        here.trouble(&[&trouble]);
        assert_eq!(here.run("repeat.sh", &["5"], &[]).code, 0, "{call}");
        assert_eq!(here.changes(), [REPEAT_JOBS], "{call}");
    }
}

#[test]
fn a_look_at_a_run_repeats_nothing() {
    let here = Scene::new("");
    here.json("jobs", json!({"1": [waited(1)], "2": [failed(1)]}));
    for (run, says) in [
        (red(1), "only machines were missing, for: Job 1"),
        (red(2), "failed by itself (failure): Job 1"),
        (runs(3), "has not ended yet"),
    ] {
        here.json("runs", json!([[run]]));
        let said = here.run("repeat.sh", &["5"], &[("LOOK", "true")]);
        assert_eq!(said.code, 0, "{}", said.err);
        assert!(here.summary().contains(says), "{}", here.summary());
        assert!(here.changes().is_empty());
    }
}

#[test]
fn waiting_for_ci_has_an_end() {
    let here = Scene::new("");
    let wait = |seconds| here.run("wait-for-ci.sh", &[&here.base], &[("CI_WAIT", seconds)]);
    here.json("runs", json!([[ci(5, 1, "queued", None)]]));
    here.stops(
        &wait("1"),
        "CI has not ended within 0 minutes: https://run/5",
    );
    // It was started for what main has by now
    here.json("runs", json!([[]]));
    let at_once = [("CI_APPEAR", "0")];
    let said = here.run("wait-for-ci.sh", &[&here.base], &at_once);
    here.stops(&said, "Probably main has moved on");
    assert_eq!(here.changes().len(), 1);

    // No answer is not "there is no run", and one that comes late is early enough
    here.json("runs", json!([[ci(5, 1, "completed", Some("success"))]]));
    here.trouble(&["GET actions\trefuse"; 9]);
    assert_eq!(wait("60").code, 0);
    assert!(here.changes().is_empty());
    here.trouble(&["GET actions\trefuse"; 10]);
    here.stops(&wait("60"), "GitHub has not said for a while");
    here.json("runs", json!([[]]));
    here.trouble(&["POST actions\trefuse"]);
    here.stops(&wait("60"), "GitHub has not answered");
}

#[test]
fn the_commit_on_github_has_every_byte_of_the_working_tree() {
    let here = Scene::new(ADDED);
    let mine = here.dir.join("mine");
    // Longer than an argument may be, with bytes that are no text, and without a line break at the end
    let bytes: Vec<u8> = (0..1_000_000u32)
        .map(|n| (n.wrapping_mul(n) / 7) as u8)
        .collect();
    fs::write(mine.join("README.txt"), &bytes).unwrap();
    fs::write(mine.join("packaging/collect.sh"), "a script stays one").unwrap();
    write(&mine.join("sub/ü \"new\" $x.txt"), "ä\r\n\n");
    write(&mine.join("empty"), "");
    fs::remove_file(mine.join("changelog.d/a b.md")).unwrap();
    let before = run_git(&mine, &["status", "--porcelain"]);

    here.run("branch.sh", &["release/next", &here.base], &[]);
    let subject = "Release \"0.2.0\" $x";
    let words = ["release/next", &here.base, subject, "Why\n\nAnd more"];
    let said = here.run("commit.sh", &words, &[]);
    assert_eq!(said.code, 0, "{}", said.err);
    let commit = said.out.trim_end();
    assert!(
        here.summary()
            .contains(&format!("{commit}, and GitHub has signed it"))
    );
    assert_eq!(
        here.github(&["rev-parse", "release/next", "release/next^"]),
        format!("{commit}\n{}", here.base)
    );
    assert_eq!(
        here.github(&["log", "-1", "--format=%B", commit]),
        format!("{subject}\n\nWhy\n\nAnd more")
    );
    assert_eq!(run_git(&mine, &["status", "--porcelain"]), before);
    run_git(&mine, &["add", "--all"]);
    let tree = run_git(&mine, &["write-tree"]);
    assert_eq!(
        here.github(&["rev-parse", &format!("{commit}^{{tree}}")]),
        tree
    );
    // And what was sent, without the stand-in taking it apart
    let request: Value = serde_json::from_str(&read(&here.dir.join("request.json"))).unwrap();
    let input = &request["variables"]["input"];
    assert_eq!(input["expectedHeadOid"], *here.base);
    assert_eq!(
        input["branch"],
        json!({"repositoryNameWithOwner": "ada/tool", "branchName": "release/next"})
    );
    let changes = &input["fileChanges"];
    assert_eq!(
        changes["deletions"],
        json!([{"path": "changelog.d/a b.md"}])
    );
    let added = changes["additions"].as_array().unwrap();
    let empty = added.iter().find(|file| file["path"] == "empty").unwrap();
    assert_eq!(empty["contents"], "");
}

#[test]
fn a_commit_that_is_not_what_is_here_is_not_taken() {
    let here = Scene::new(ADDED);
    let words = ["release/next", &*here.base, "Release 0.2.0"];
    here.run("branch.sh", &words[..2], &[]);
    here.stops(&here.run("commit.sh", &words, &[]), "Nothing differs");
    assert_eq!(read(&here.dir.join("calls")), "");

    let file = here.dir.join("mine/new.sh");
    write(&file, "a script");
    here.trouble(&["GET graphql\tlose"]);
    here.stops(
        &here.run("commit.sh", &words, &[]),
        "GitHub has not answered",
    );
    // Now the branch is somewhere else
    here.stops(
        &here.run("commit.sh", &words, &[]),
        "GitHub has not answered",
    );

    // The API has no mode for a file
    here.run("branch.sh", &words[..2], &[]);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    here.stops(
        &here.run("commit.sh", &words, &[]),
        "does not have the files that are here",
    );
}

#[test]
fn the_branch_for_the_next_release_begins_anew_and_goes_away() {
    let here = Scene::new("");
    let newer = here.push("new.txt", "new");
    here.github(&["branch", "release/next-but-one", "main"]);
    let branches = || {
        here.github(&[
            "for-each-ref",
            "--format=%(refname:short) %(objectname)",
            "refs/heads/release",
        ])
    };
    let other = format!("release/next-but-one {newer}");
    // Also back to an older commit
    for commit in [&newer, &here.base] {
        assert_eq!(
            here.run("branch.sh", &["release/next", commit], &[]).code,
            0
        );
        assert_eq!(branches(), format!("release/next {commit}\n{other}"));
    }
    for _ in 0..2 {
        assert_eq!(here.run("branch.sh", &["release/next"], &[]).code, 0);
        assert_eq!(branches(), other);
    }
    assert_eq!(here.run("branch.sh", &["main"], &[]).code, 2);
    here.trouble(&["GET git\trefuse"]);
    here.stops(
        &here.run("branch.sh", &["release/next"], &[]),
        "GitHub has not answered",
    );
}

#[test]
fn a_version_lands_and_is_published() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    let said = here.land(&commit);
    assert_eq!(said.code, 0, "{}", said.err);
    here.is_out(&commit);
    assert_eq!(here.github(&["rev-parse", "main"]), commit);
    let summary = here.summary();
    assert!(
        summary.contains("v0.2.0 is published, with 2 points"),
        "{summary}"
    );
    // Nothing reaches main before the draft is complete
    let steps: Vec<_> = here.changes();
    let steps: Vec<_> = steps
        .iter()
        .map(|step| step.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(steps, ["release create", "LEASE main", "PATCH releases/2"]);

    // Once more changes nothing
    let said = here.land(&commit);
    assert_eq!(said.code, 0, "{}", said.err);
    assert!(here.changes().is_empty(), "{:?}", here.changes());
}

#[test]
fn a_changed_main_refuses_even_a_clean_merge() {
    for at_the_last_moment in [false, true] {
        let here = Scene::new(ADDED);
        let commit = here.prepared();
        let theirs = here.push("new.txt", "new");
        if at_the_last_moment {
            // main moves between the question and the landing
            here.github(&["update-ref", "refs/heads/main", &here.base]);
            here.trouble(&[&format!(
                "LEASE main\tg update-ref refs/heads/main {theirs}"
            )]);
        }
        let said = here.land(&commit);
        here.stops(&said, "main has changed");
        assert_eq!(here.github(&["rev-parse", "main"]), theirs);
        assert_eq!(here.github(&["tag"]), "");
        assert_eq!(here.releases().len(), 1);
    }
}

#[test]
fn a_conflict_leaves_main_as_it_was_and_no_draft() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    let theirs = here.push("Cargo.toml", "something else");
    here.stops(&here.land(&commit), "main has changed");
    assert_eq!(here.github(&["rev-parse", "main"]), theirs);
    assert_eq!(here.releases().len(), 1);
    assert_eq!(here.github(&["tag"]), "");
}

/// GitHub refuses then, also if the same run is repeated.
#[test]
fn other_workflows_in_main_end_the_release_before_it_lands() {
    for during_the_upload in [false, true] {
        let here = Scene::new(ADDED);
        let commit = here.prepared();
        let theirs = here.push(".github/workflows/a.yml", "another one");
        if during_the_upload {
            here.github(&["update-ref", "refs/heads/main", &here.base]);
            here.trouble(&[
                "GET git/matching-refs/tags\t:",
                &format!("GET git/matching-refs/tags\tg update-ref refs/heads/main {theirs}"),
            ]);
        }
        here.stops(&here.land(&commit), "main has got other workflows");
        assert!(here.summary().contains("Start a new run"));
        assert_eq!(here.github(&["rev-parse", "main"]), theirs);
        assert_eq!(here.releases().len(), 1);
    }
}

/// Once the version is in `main`, the draft is the only thing that a person can still publish.
#[test]
fn a_complete_draft_is_kept() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    here.trouble(&["PATCH releases/2\trefuse"; 3]);
    here.stops(
        &here.land(&commit),
        "gh release edit v0.2.0 --draft=false --latest",
    );
    here.push_merged(&commit);
    let draft = here.releases().pop();
    here.stops(&here.land(&commit), "main has advanced");
    assert_eq!(here.releases().pop(), draft);
}

#[test]
fn a_release_that_a_person_has_published_still_gets_into_main() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    here.trouble(&["LEASE main\trefuse"; 3]);
    here.stops(&here.land(&commit), "could not be brought into main");
    let mut releases = here.releases();
    releases[1]["draft"] = false.into();
    here.json("releases", json!(releases));
    here.github(&["tag", "v0.2.0", &commit]);
    let said = here.land(&commit);
    assert_eq!(said.code, 0, "{}", said.err);
    here.is_out(&commit);

    let theirs = here.push_over("Cargo.toml", "something else");
    here.stops(
        &here.land(&commit),
        "v0.2.0 is published, but main has changed",
    );
    assert_eq!(here.github(&["rev-parse", "main"]), theirs);
}

#[test]
fn a_hold_that_was_set_during_the_build_stops_the_landing_but_not_the_publishing() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    let dist = here.dir.join("dist");
    let words = ["0.2.0", &*commit, dist.to_str().unwrap()];
    let hold = [("RELEASE_HOLD", "wait")];
    here.stops(
        &here.run("land.sh", &words, &hold),
        "RELEASE_HOLD is set: wait",
    );
    assert!(here.changes().is_empty());
    here.trouble(&["PATCH releases/2\trefuse"; 3]);
    here.stops(&here.land(&commit), "it is not published");
    assert_eq!(here.run("land.sh", &words, &hold).code, 0);
    here.is_out(&commit);
}

#[test]
fn a_tag_that_somebody_sets_during_the_upload_stops_the_landing() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    here.trouble(&[&format!(
        "release create\tg update-ref refs/tags/v0.2.0 {}",
        here.base
    )]);
    here.stops(&here.land(&commit), "The tag v0.2.0 is at");
    assert_eq!(here.github(&["rev-parse", "main"]), here.base);
    assert_eq!(here.releases()[1]["draft"], true);
}

/// Wherever GitHub stops answering, the same again finishes the release.
#[test]
fn a_landing_that_was_interrupted_is_finished_by_the_next_run() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    // With what it says, or nothing if it gets over it by itself
    for (trouble, says) in [
        (&["GET git\trefuse"][..], "GitHub has not answered"),
        (&["GET releases\trefuse"], "GitHub has not answered"),
        (
            &["release create\trefuse"],
            "The draft of v0.2.0 could not be made",
        ),
        // The draft is there, and a second one would be confusing
        (
            &["release create\tlose"],
            "The draft of v0.2.0 could not be made",
        ),
        (&["GET compare\trefuse"], "GitHub has not answered"),
        (&["LEASE main\trefuse"], ""),
        (&["LEASE main\trefuse"; 3], "could not be brought into main"),
        (&["LEASE main\tlose"], ""),
        (
            &["LEASE main\tlose", "GET compare\trefuse"],
            "GitHub has not answered",
        ),
        (&["PATCH releases/2\trefuse"], ""),
        (&["PATCH releases/2\tlose"], ""),
        (
            &["PATCH releases/2\trefuse"; 3],
            "main has the version 0.2.0, but it is not published",
        ),
        (
            &["PATCH releases/2\tlose", "GET releases\trefuse"],
            "maybe it is not published yet",
        ),
        (
            &["PATCH releases/2\tlose", "GET git\trefuse"],
            "GitHub has not answered",
        ),
    ] {
        here.github(&["update-ref", "refs/heads/main", &here.base]);
        here.github(&["update-ref", "-d", "refs/tags/v0.2.0"]);
        here.json("releases", json!([release(1, "v0.1.0", 72)]));
        here.trouble(trouble);
        let said = here.land(&commit);
        assert_eq!(read(&here.dir.join("trouble")), "", "{trouble:?}");
        if says.is_empty() {
            assert_eq!(said.code, 0, "{trouble:?}: {}", said.err);
        } else {
            here.stops(&said, says);
            assert!(here.summary().contains("Re-run failed jobs"), "{trouble:?}");
            let said = here.land(&commit);
            assert_eq!(said.code, 0, "{trouble:?}: {}", said.err);
        }
        here.is_out(&commit);
    }
}

#[test]
fn only_a_direct_child_of_the_checked_base_can_land() {
    let here = Scene::new(ADDED);
    let _candidate = here.prepared();
    here.stops(&here.land(&here.base), "parent");
    assert!(here.changes().is_empty());
}

/// An earlier run is repeated after a later one has released the same version, or somebody has set the tag.
#[test]
fn a_version_that_belongs_to_another_commit_stays_as_it_is() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    here.github(&["tag", "v0.2.0", "main"]);
    let draft = json!({"id": 2, "tag_name": "v0.2.0", "draft": true, "published_at": null});
    here.json("releases", json!([release(1, "v0.1.0", 72), draft]));
    here.stops(&here.land(&commit), "The tag v0.2.0 is at");
    assert!(here.changes().is_empty());
    assert_eq!(here.github(&["rev-parse", "main"]), here.base);
}

#[test]
fn the_scripts_refuse_words_that_they_do_not_expect() {
    let here = Scene::new("");
    let dist = here.dir.join("dist");
    for (script, words) in [
        ("decide.sh", &["main"][..]),
        ("wait-for-ci.sh", &["main"]),
        ("repeat.sh", &["main"]),
        ("repeat.sh", &[]),
        ("real-rows.sh", &["main"]),
        ("branch.sh", &["release/next", ""]),
        ("commit.sh", &["release/next", "main", "Release 0.2.0"]),
        ("land.sh", &["v0.2.0", NO_COMMIT, dist.to_str().unwrap()]),
        // Without the files
        ("land.sh", &["0.2.0", NO_COMMIT, dist.to_str().unwrap()]),
    ] {
        assert_eq!(here.run(script, words, &[]).code, 2, "{script} {words:?}");
    }
    let wrong = [("REPEAT_LIMIT", "often")];
    here.stops(&here.run("repeat.sh", &["5"], &wrong), "and not: often");
    assert!(!here.dir.join("calls").exists());
}

fn workflow(name: &str) -> String {
    let file = Path::new(".github/workflows").join(name);
    fs::read_to_string(root().join(file)).unwrap()
}

/// The steps that run tests, each with the names of the variables that it gets: those of the workflow, of its job and
/// its own. This reads only the form that the workflows here have, with two blanks for each level.
fn steps_with_tests(workflow: &str) -> Vec<(String, BTreeSet<String>)> {
    let (mut everywhere, mut job) = (BTreeSet::new(), BTreeSet::new());
    let mut steps: Vec<(String, BTreeSet<String>)> = Vec::new();
    let mut env_at = None;
    for line in workflow.lines() {
        let text = line.trim_start();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let indent = line.len() - text.len();
        // In another form, this would not see them
        assert!(text == "env:" || !text.contains("env:"), "{line}");
        assert!(!text.contains("GITHUB_ENV"), "{line}");
        if env_at.is_some_and(|at| indent <= at) {
            env_at = None;
        }
        if indent == 2 {
            job = BTreeSet::new();
        }
        if indent == 6 && text.starts_with("- ") {
            steps.push((String::new(), &everywhere | &job));
        }
        if env_at.is_some() {
            let name = text.split(':').next().unwrap().to_owned();
            match env_at {
                Some(0) => everywhere.insert(name),
                Some(4) => job.insert(name),
                _ => steps.last_mut().unwrap().1.insert(name),
            };
        } else if text == "env:" {
            env_at = Some(indent);
        } else if indent >= 6
            && let Some((step, _)) = steps.last_mut()
        {
            *step += &format!("{text}\n");
        }
    }
    steps
        .retain(|(step, _)| step.contains("cargo test") || step.contains("packaging/mac-tests.sh"));
    steps
}

/// A variable `TARGET` let tests fail in the release of 0.13.0 that had passed in CI.
#[test]
fn tests_run_with_the_same_variables_in_a_release_as_in_ci() {
    // Those that are meant for the tests, and say which executable they are about or what has to be there
    let meant = ["FAKE_CLOCK", "PEFLEET_BEFORE", "PEFLEET_UNDER_TEST"];
    let meant = BTreeSet::from(meant.map(String::from));
    for (name, count) in [("ci.yml", 5), ("release.yml", 6)] {
        let steps = steps_with_tests(&workflow(name));
        assert_eq!(steps.len(), count, "{name}: {steps:?}");
        for (step, variables) in steps {
            assert!(
                variables.is_subset(&meant),
                "{name}: {variables:?} in\n{step}"
            );
        }
    }
    // The function sees each of the places
    let all = "env:\n  A: 1\njobs:\n  a:\n    env:\n      B: 2\n    steps:\n      - run: cargo test\n        env:\n          C: 3\n  b:\n    steps:\n      - run: cargo test\n";
    let found: Vec<_> = steps_with_tests(all)
        .into_iter()
        .map(|step| step.1.len())
        .collect();
    assert_eq!(found, [3, 1]);
}

/// Each build gets the outside tests once. The tests choose their own terminals.
#[test]
fn the_outside_tests_run_on_the_release_build_and_on_each_unpacked_archive() {
    for (name, job, program) in [
        (
            "ci.yml",
            "outside",
            "PEFLEET_UNDER_TEST: ${{ github.workspace }}/target/release/pefleet",
        ),
        (
            "release.yml",
            "suite",
            r#"PEFLEET_UNDER_TEST="$RUNNER_TEMP/unpacked/pefleet""#,
        ),
    ] {
        let text = workflow(name);
        let (_, rest) = text.split_once(&format!("\n  {job}:\n")).unwrap();
        let job = rest.split("\n\n").next().unwrap();
        assert!(job.contains("uses: ./.github/actions/bash-3.2"));
        assert!(!job.contains("backend:"));
        let steps: Vec<_> = job
            .split("\n      - ")
            .filter(|step| step.contains("cargo test -p pefleet --test outside"))
            .collect();
        assert_eq!(steps.len(), 1, "{job}");
        assert!(
            steps[0].contains(program) && !steps[0].contains("if:"),
            "{job}"
        );
    }
}

/// Otherwise a job would build or test what `main` has, and not the commit that is released.
#[test]
fn every_job_of_a_release_takes_the_commit_that_it_is_told() {
    let text = workflow("release.yml");
    let steps = text.split("      - ").filter(|step| {
        step.contains("uses: actions/checkout@") || step.starts_with("uses: actions/checkout@")
    });
    let mut count = 0;
    for step in steps {
        assert!(
            step.contains("\n          ref: ${{ inputs.commit }}"),
            "{step}"
        );
        count += 1;
    }
    assert_eq!(count, 8);
    // The answer to "which commit?" can change during a run
    assert!(!workflow("daily.yml").contains("github.sha"));
}

/// A release that a tag starts would be one that has not been tested before it is in `main`.
#[test]
fn only_the_daily_release_publishes() {
    let text = workflow("release.yml");
    for word in ["push:", "tags:", ": write", "gh release"] {
        assert!(!text.contains(word), "{word}");
    }
}

/// `prepare.sh` gets the rows, and a step that asks for them and fails or hangs does not hold up the release.
#[test]
fn the_daily_release_goes_on_without_the_rows() {
    let text = workflow("daily.yml");
    let step = text
        .split("\n      - ")
        .find(|step| step.contains("packaging/real-rows.sh"))
        .unwrap();
    assert!(step.contains("\n        continue-on-error: true\n"));
    assert!(step.contains("\n        timeout-minutes: "));
    let file = "\"$RUNNER_TEMP/rows\"";
    assert!(step.contains(&format!("real-rows.sh \"$BASE\" > {file}")));
    assert!(text.contains(&format!("prepare.sh \"$VERSION\" {file}")));
}

/// A workflow that a run of another one starts may write, so it must never run what that one was about.
#[test]
fn missing_machines_is_about_the_workflows_that_are_there() {
    let text = workflow("machines.yml");
    let names = ["ci.yml", "daily.yml"].map(|name| {
        let other = workflow(name);
        let name = other.lines().find_map(|line| line.strip_prefix("name: "));
        name.unwrap().to_owned()
    });
    assert!(text.contains(&format!("\n    workflows: [{}]\n", names.join(", "))));
    for word in ["head_sha", "head_branch", "head_repository", "ref:"] {
        assert!(!text.contains(word), "{word}");
    }
    let writes: Vec<_> = text.lines().filter(|it| it.contains(": write")).collect();
    assert!(
        matches!(writes[..], [line] if line.trim_start().starts_with("actions: write")),
        "{writes:?}"
    );
    assert!(text.contains("workflow_run.event != 'pull_request'"));
    // GitHub compares a variable that is not set with '0' as a number, and then they are equal
    assert!(text.contains("format('{0}', vars.REPEAT_LIMIT) != '0'"));
    // The switch is for both
    for text in [text, workflow("daily.yml")] {
        assert!(text.contains("REPEAT_LIMIT: ${{ vars.REPEAT_LIMIT }}"));
    }
}

#[test]
fn rehearsal_and_publication_both_need_the_two_verifications() {
    let daily = workflow("daily.yml");
    assert!(daily.contains("  base_ci:"));
    for name in ["rehearsed", "land"] {
        let block = daily.split_once(&format!("\n  {name}:\n")).unwrap().1;
        let block = block.split("\n\n").next().unwrap();
        assert!(block.contains("needs: [decide, base_ci, prepare, build]"));
        assert!(!block.contains("always()"));
        assert!(block.contains("verify-release.sh") || block.contains("*verify-release"));
    }
    assert!(
        !daily
            .split("  prepare:")
            .nth(1)
            .unwrap()
            .split("  build:")
            .next()
            .unwrap()
            .contains("base_ci")
    );
    assert_eq!(daily.matches("packaging/land.sh").count(), 1);
    assert!(
        !daily
            .split("  rehearsed:")
            .last()
            .unwrap()
            .contains("land.sh")
    );
    assert!(workflow("release.yml").contains("inputs.commit }}-"));
    assert!(daily.contains("if: inputs.rehearse"));
    assert!(daily.contains("if: ${{ !inputs.rehearse }}"));
    assert!(daily.contains("commit: ${{ needs.prepare.outputs.commit }}"));
    assert!(daily.contains("pattern: ${{ needs.prepare.outputs.commit }}-*"));
    assert!(daily.contains("packaging/mac-proof.sh rehearse"));
    assert!(daily.contains("      - *verify-release"));
    assert_eq!(
        daily
            .matches("packaging/branch.sh release/next --delete")
            .count(),
        2
    );

    // Replay the rehearsal with a competing owner of release/next.
    let here = Scene::new(ADDED);
    assert_eq!(here.decide(&[]).code, 0);
    let candidate = here.prepared();
    here.json("runs", json!([[green(1)]]));
    assert_eq!(
        here.run("wait-for-ci.sh", &[&here.base, "5", "1"], &[])
            .code,
        0
    );
    let cleanup = || here.run("branch.sh", &["release/next", "--delete", &candidate], &[]);
    here.github(&["update-ref", "refs/heads/release/next", &here.base]);
    assert_ne!(cleanup().code, 0);
    assert_eq!(here.github(&["rev-parse", "release/next"]), here.base);
    here.github(&["update-ref", "refs/heads/release/next", &candidate]);
    let said = cleanup();
    assert_eq!(said.code, 0, "{}", said.err);
    assert_eq!(here.github(&["branch", "--list", "release/next"]), "");
    assert_eq!(here.github(&["rev-parse", "main"]), here.base);
    assert_eq!(here.releases().len(), 1);
    assert_eq!(here.github(&["tag"]), "");
}

#[test]
fn an_interrupted_upload_or_a_changed_draft_never_publishes() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    here.trouble(&["PATCH releases/2\trefuse"; 3]);
    assert_ne!(here.land(&commit).code, 0);
    let original = here.releases();
    for field in ["assets", "target_commitish"] {
        let mut releases = original.clone();
        releases[1][field] = if field == "assets" {
            json!([])
        } else {
            json!(here.base)
        };
        here.json("releases", json!(releases));
        assert_ne!(here.land(&commit).code, 0, "{field}");
        assert!(here.changes().is_empty());
        assert_eq!(here.github(&["tag"]), "");
    }
}

#[test]
fn an_attempt_started_during_upload_blocks_landing() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    here.json("runs", json!([[green(1)]]));
    here.json("newer", json!([[runs(2)]]));
    here.trouble(&["release create\tcp \"$STUB/newer.json\" \"$STUB/runs.json\""]);
    assert_ne!(here.land(&commit).code, 0);
    assert_eq!(here.github(&["rev-parse", "main"]), here.base);
    assert_eq!(here.github(&["tag"]), "");
}

#[test]
fn only_current_mac_evidence_survives_the_rehearsal_and_landing_checks() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    let fingerprint = "d".repeat(64);
    let tree = "a".repeat(40);
    let mut jobs: Value = serde_json::from_str(&read(&here.dir.join("latest.json"))).unwrap();
    for (index, names) in [
        (0, vec!["Test the workspace core", "Record Mac inputs"]),
        (6, vec!["Test the outside complement"]),
        (7, vec!["Compare test lists"]),
    ] {
        jobs["jobs"][index]["steps"] = json!(
            names
                .iter()
                .map(|name| json!({"name":name,"status":"completed","conclusion":"success"}))
                .collect::<Vec<_>>()
        );
    }
    here.json("latest", jobs.clone());
    let artifact = json!({"total_count":1,"artifacts":[{"id":88,"expired":false,
        "name":format!("mac-v2-{}-5-1-{fingerprint}",here.base),
        "workflow_run":{"id":5,"head_sha":here.base,"repository_id":42,"head_repository_id":42}}]});
    here.json("artifacts", artifact.clone());
    let prefix = format!("77:1:{}:{commit}:0.2.0", here.base);
    let suffix = format!("{tree}:5:1:100:106:107:88:{fingerprint}");
    let receipt = format!("{prefix}:{suffix}");
    let check = |mode: &str, value: &str| {
        let said = here.run(
            "mac-proof.sh",
            &[mode, value],
            &[
                ("GITHUB_REPOSITORY_ID", "42"),
                ("GITHUB_RUN_ID", "77"),
                ("GITHUB_RUN_ATTEMPT", "1"),
                ("COMMIT", &commit),
                ("VERSION", "0.2.0"),
                ("EXPECTED_TREE", &tree),
            ],
        );
        assert!(here.changes().is_empty());
        said
    };
    let hit = check("probe", &fingerprint);
    assert_eq!(hit.code, 0, "{}", hit.err);
    assert_eq!(hit.out.trim(), suffix);
    for mode in ["rehearse", "land"] {
        let said = check(mode, &receipt);
        assert_eq!(said.code, 0, "{}", said.err);
        assert_eq!(check(mode, &format!("{prefix}:full")).code, 0);
        for bad in [
            "".into(),
            receipt.replace(&commit, NO_COMMIT),
            receipt.replace(&here.base, NO_COMMIT),
            receipt.replace("77:1:", "77:2:"),
            receipt.replace(":88:", ":99:"),
            receipt.replace(&tree, NO_COMMIT),
        ] {
            assert_ne!(check(mode, &bad).code, 0);
        }
    }
    for run in [
        green(2),
        ci(5, 1, "completed", Some("cancelled")),
        ci(6, 1, "completed", Some("success")),
    ] {
        here.json("runs", json!([[run]]));
        assert_ne!(check("land", &receipt).code, 0);
    }
    here.json("runs", json!([[green(1)]]));
    for (field, value) in [
        ("expired", json!(true)),
        ("name", json!("wrong")),
        ("workflow_run", json!({})),
    ] {
        let mut stale = artifact.clone();
        stale["artifacts"][0][field] = value;
        here.json("artifacts", stale);
        assert_ne!(check("probe", &fingerprint).code, 0);
    }
    here.json("artifacts", artifact);
    for field in ["steps", "id", "run_attempt", "conclusion"] {
        let mut missing = jobs.clone();
        missing["jobs"][0][field] = Value::Null;
        here.json("latest", missing);
        assert_ne!(check("probe", &fingerprint).code, 0);
    }
    for index in [6, 7] {
        for (field, value) in [
            ("steps", json!([])),
            ("id", json!(100)),
            ("run_attempt", json!(2)),
            ("conclusion", json!("cancelled")),
            ("name", json!("unknown")),
        ] {
            let mut changed = jobs.clone();
            changed["jobs"][index][field] = value;
            here.json("latest", changed);
            assert_ne!(check("probe", &fingerprint).code, 0);
        }
        let mut replaced = jobs.clone();
        replaced["jobs"][index]["id"] = json!(985);
        here.json("latest", replaced);
        assert_ne!(check("land", &receipt).code, 0);
    }
    here.json("latest", jobs);
    here.github(&["update-ref", "refs/heads/main", &commit]);
    assert_ne!(check("rehearse", &receipt).code, 0);
    assert_eq!(check("land", &receipt).code, 0);
    // After a lost publish response, only the failed landing may be rerun.
    let resume = || {
        here.run(
            "mac-proof.sh",
            &["land", &receipt],
            &[
                ("GITHUB_REPOSITORY_ID", "42"),
                ("GITHUB_RUN_ATTEMPT", "2"),
                ("GITHUB_SHA", &here.base),
                ("COMMIT", &commit),
                ("VERSION", "0.2.0"),
                ("EXPECTED_TREE", &tree),
            ],
        )
    };
    let mut retained = json!({"total_count":3,"jobs":[{"run_id":77,"run_attempt":1,
        "name":"Build / Test (aarch64-apple-darwin)","head_sha":here.base,"status":"completed",
        "conclusion":"success","steps":[{"name":"Check the extension version","status":"completed","conclusion":"success"}]}]});
    for name in ["Build / Mac core", "Build / Mac verification"] {
        let mut job = retained["jobs"][0].clone();
        job["name"] = json!(name);
        retained["jobs"].as_array_mut().unwrap().push(job);
    }
    here.json("retained", retained.clone());
    assert_eq!(resume().code, 0);
    retained["jobs"][0]["run_attempt"] = json!(2);
    here.json("retained", retained);
    assert_ne!(resume().code, 0);
    here.push("elsewhere", "new");
    assert_ne!(check("land", &receipt).code, 0);
}

#[test]
fn a_missing_proof_runs_the_rest_and_both_endings_check_the_receipt() {
    let daily = workflow("daily.yml");
    assert!(daily.contains("packaging/expected-tree.sh"));
    assert!(daily.contains("packaging/mac-proof.sh rehearse"));
    assert!(daily.contains("packaging/mac-proof.sh land"));
    assert_eq!(daily.matches("needs.build.outputs.receipt").count(), 2);
    let release = workflow("release.yml");
    assert!(release.contains("name: Test (aarch64-apple-darwin)"));
    assert!(
        release
            .contains("id: candidate\n        timeout-minutes: 2\n        continue-on-error: true")
    );
    let linux = release
        .split_once("\n  test:\n")
        .unwrap()
        .1
        .split_once("\n  mac:\n")
        .unwrap()
        .0;
    assert!(linux.contains("os: ubuntu-24.04-arm, target: aarch64-unknown-linux-musl"));
    assert!(linux.contains("os: ubuntu-latest, target: x86_64-unknown-linux-musl"));
    assert!(!linux.contains("apple-darwin"));
    assert!(release.contains("packaging/mac-tests.sh remaining"));
    assert!(release.contains("packaging/mac-tests.sh matched"));
    assert!(release.contains(
        "if: steps.proof.outputs.match == ''\n        run: packaging/mac-tests.sh remaining"
    ));
    assert!(release.contains("packaging/mac-proof.sh probe"));
    assert!(workflow("ci.yml").contains("name: Record Mac inputs"));
}

#[test]
fn both_mac_pairs_have_independent_legs_and_required_joins() {
    let ci = workflow("ci.yml");
    assert!(ci.contains("needs: [rust, mac_outside]"));
    let join = ci
        .lines()
        .find(|line| line.contains("[[ \"$CORE\""))
        .unwrap();
    let hash = "a".repeat(64);
    for (other, allowed) in [
        (&hash, true),
        (&"b".repeat(64), false),
        (&String::new(), false),
    ] {
        assert_eq!(
            Command::new("bash")
                .args(["-c", join])
                .env_clear()
                .env("CORE", &hash)
                .env("OUTSIDE", other)
                .status()
                .unwrap()
                .success(),
            allowed
        );
    }
    for role in ["ci-core", "ci-wait", "ci-outside"] {
        assert_eq!(
            ci.matches(&format!("packaging/mac-tests.sh {role}"))
                .count(),
            1
        );
    }
    let release = workflow("release.yml");
    assert!(release.contains("needs: [mac, mac_core]"));
    assert!(release.contains("jobs.mac_checked.outputs.receipt"));
    assert!(
        release
            .find("packaging/mac-tests.sh candidate-outside")
            .unwrap()
            < release.find("mac-proof.sh probe").unwrap()
    );
    assert!(release.contains("packaging/mac-tests.sh candidate-core"));
}

/// Replay the queue in CONTRIBUTING.md. Times in seconds. The old path
/// assumes the timed-out workspace could finish and did not have evidence.
#[test]
fn the_split_shortens_the_parallel_path_but_extra_builds_cost_mac_time() {
    let ci = workflow("ci.yml");
    let release = workflow("release.yml");
    assert!(ci.contains("needs: [rust, mac_outside]"));
    assert!(release.contains("needs: [mac, mac_core]"));
    assert!(release.contains("needs: [version, build]"));
    assert!(workflow("daily.yml").contains("needs: [decide, prepare]"));

    let replay = |slots: usize, split: bool, retry: bool| {
        let mut free = vec![0; slots];
        let mut occupied = 0;
        let mut schedule = |ready: u32, duration| {
            let next = free.iter_mut().min().unwrap();
            *next = ready.max(*next) + duration;
            occupied += duration;
            *next
        };
        let core = schedule(0, if split { 1020 } else { 1920 });
        let debug = if split { schedule(0, 1080) } else { 0 };
        let optimized = schedule(0, 1205);
        let build = schedule(43, 140);
        // Probe after the outside run on this same machine. A retry
        // invalidates the first attempt even if all jobs eventually pass.
        let ready = optimized.max(core.max(debug) + 10).max(990);
        let start = schedule(43, 0);
        let hit = split && !retry && ready <= start + 1230;
        let outside = schedule(
            start,
            if !split {
                1938
            } else if hit {
                1240
            } else {
                1453
            },
        );
        let rest = if split { schedule(43, 600) } else { 0 };
        let archive = schedule(build.max(150), 987);
        let base = if retry {
            schedule(ready + 60, if split { 1080 } else { 1920 }) + 10
        } else {
            ready
        };
        let candidate = (outside.max(rest) + if split { 10 } else { 0 })
            .max(archive)
            .max(1020);
        (base.max(candidate) + 60, occupied, hit)
    };
    for slots in [1, 2, 8] {
        let old = replay(slots, false, false);
        let new = replay(slots, true, false);
        let retried = replay(slots, true, true);
        assert!(new.2 && !retried.2);
        assert_eq!(retried.1 - new.1, 1080 + 213);
        assert_eq!(new.1 - old.1, 82);
        if slots == 1 {
            assert!(new.0 > old.0);
        }
        if slots == 8 {
            assert_eq!((old.0, new.0), (2041, 1353));
        }
        println!("{slots} slots: original {old:?}, split {new:?}, retry {retried:?}");
    }
}

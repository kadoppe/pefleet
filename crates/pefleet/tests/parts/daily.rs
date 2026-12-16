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
/// runs.json have the rest. The latter is an array of answers: each call takes the first one, and the last one stays.
///
/// $STUB/calls gets every call. The first line of $STUB/trouble is about the next call that begins like it. After a tab,
/// it says what happens: `refuse` (nothing is done), `lose` (it is done, and the answer does not arrive), or a command
/// that runs before the call, for what somebody else does in this moment. Then the line is gone.
const GH: &str = r#"#!/usr/bin/env bash
set -euo pipefail
g() { git -C "$STUB/github" "$@"; }
fails() { echo "{\"message\": \"$2\"}"; echo "gh: $2 (HTTP $1)" >&2; exit 1; }
method=GET filter=. fields="" path=""
if [ "$1" = release ]; then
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
    answer=$(jq '{workflow_runs: .[0]}' "$STUB/runs.json")
    jq 'if length > 1 then .[1:] else . end' "$STUB/runs.json" > "$STUB/new.json"; mv "$STUB/new.json" "$STUB/runs.json" ;;
  "POST actions/"*) answer="" ;;
  "POST git/refs "*) answer="{}"; g update-ref "$(field ref)" "$(field sha)" "" || fails 422 "Reference already exists" ;;
  "PATCH git/refs/"*)
    answer="{}"; ref="refs/${path#git/refs/}"
    [ "$(field force)" = true ] || g merge-base --is-ancestor "$ref" "$(field sha)" || fails 422 "Update is not a fast forward"
    g update-ref "$ref" "$(field sha)" ;;
  "DELETE git/refs/"*) answer=""; g update-ref -d "refs/${path#git/refs/}" ;;
  "POST merges "*)
    answer="{}"; base=$(field base) head=$(field head)
    tree=$(g merge-tree --write-tree "$base" "$head") || fails 409 "Merge conflict"
    g update-ref "refs/heads/$base" "$(g commit-tree -p "$base" -p "$head" -m "${fields##*commit_message=}" "$tree")" ;;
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
    change --arg tag "$tag" --arg target "$target" --arg notes "$notes" --argjson files "$files" \
      '. + [{id: (map(.id) | max + 1), tag_name: $tag, draft: true, published_at: null, $target, $notes, $files}]' ;;
  "release edit "*" --repo ada/tool --draft=false --latest")
    answer=""
    may_release "$(jq -r --arg tag "$3" '.[] | select(.tag_name == $tag) | .target' "$STUB/releases.json")"
    change --arg tag "$3" 'map(if .tag_name == $tag then .draft = false | .published_at = (now | todate) else . end)'
    target=$(jq -r --arg tag "$3" '.[] | select(.tag_name == $tag) | .target' "$STUB/releases.json")
    g rev-parse -q --verify "refs/tags/$3" > /dev/null || g update-ref "refs/tags/$3" "$target" ;;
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
        let scene = Scene { dir, base };
        scene.json("releases", json!([release(1, "v0.1.0", 72)]));
        scene.json("statuses", json!([]));
        scene.json("runs", json!([[]]));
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
        let path = std::env::var("PATH").unwrap();
        let mut command = Command::new(self.dir.join("mine/packaging").join(script));
        command
            .args(words)
            .current_dir(&*self.dir)
            .env_clear()
            .env("PATH", format!("{}/bin:{path}", self.dir.display()))
            .env("HOME", &*self.dir)
            .env("TMPDIR", &*self.dir)
            .env("STUB", &*self.dir)
            .env("GH_HOST", "github.invalid")
            .env("GH_TOKEN", "none")
            .env("GITHUB_REPOSITORY", "ada/tool")
            .env("GITHUB_ACTIONS", "true")
            .env("GITHUB_STEP_SUMMARY", self.dir.join("summary"))
            .env("CI_LOOK_EVERY", "0")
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
    json!({"id": id, "event": "push", "run_attempt": attempt, "status": state, "conclusion": conclusion, "html_url": format!("https://run/{id}")})
}

#[test]
fn ci_is_started_if_it_has_not_run_and_repeated_once() {
    let green = || ci(5, 1, "completed", Some("success"));
    let red = |attempt| ci(5, attempt, "completed", Some("cancelled"));
    let runs = |attempt| ci(5, attempt, "in_progress", None);
    let mut other = ci(9, 1, "completed", Some("success"));
    other["event"] = "pull_request".into();
    let start = "POST actions/workflows/ci.yml/dispatches ref=main";
    let repeat = "POST actions/runs/5/rerun";
    for (answers, calls, fine, says) in [
        (json!([[green()]]), &[][..], true, ""),
        (json!([[runs(1)], [runs(1)], [green()]]), &[], true, ""),
        // The newest one counts
        (
            json!([[ci(4, 2, "completed", Some("failure")), green()]]),
            &[],
            true,
            "",
        ),
        // GitHub shows the new one, or the new attempt, only after a while
        (
            json!([[], [], [other], [runs(1)], [green()]]),
            &[start],
            true,
            "",
        ),
        (
            json!([
                [red(1)],
                [red(1)],
                [runs(2)],
                [ci(5, 2, "completed", Some("success"))]
            ]),
            &[repeat],
            true,
            "only after a repetition",
        ),
        (
            json!([[red(1)], [runs(2)], [red(2)]]),
            &[repeat],
            false,
            "also after a repetition (cancelled): https://run/5",
        ),
        // Somebody has repeated it before
        (json!([[red(2)]]), &[], false, "also after a repetition"),
    ] {
        let here = Scene::new("");
        here.json("runs", answers.clone());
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
    assert_eq!(
        steps,
        [
            "release create",
            "PATCH git/refs/heads/main",
            "release edit"
        ]
    );

    // Once more changes nothing
    let said = here.land(&commit);
    assert_eq!(said.code, 0, "{}", said.err);
    assert!(here.changes().is_empty(), "{:?}", here.changes());
}

#[test]
fn what_has_come_to_main_meanwhile_is_merged() {
    for at_the_last_moment in [false, true] {
        let here = Scene::new(ADDED);
        let commit = here.prepared();
        let theirs = here.push("new.txt", "new");
        if at_the_last_moment {
            // main moves between the question and the landing
            here.github(&["update-ref", "refs/heads/main", &here.base]);
            here.trouble(&[&format!("PATCH git\tg update-ref refs/heads/main {theirs}")]);
        }
        let said = here.land(&commit);
        assert_eq!(said.code, 0, "{}", said.err);
        here.is_out(&commit);
        let parents = here.github(&["log", "-1", "--format=%P %s", "main"]);
        assert_eq!(
            parents,
            format!("{theirs} {commit} Merge the release of 0.2.0")
        );
    }
}

#[test]
fn a_conflict_leaves_main_as_it_was_and_no_draft() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    let theirs = here.push("Cargo.toml", "something else");
    here.stops(
        &here.land(&commit),
        "has a conflict with the release of 0.2.0",
    );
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
    here.trouble(&["release edit\trefuse"; 3]);
    here.stops(
        &here.land(&commit),
        "gh release edit v0.2.0 --draft=false --latest",
    );
    here.push_merged(&commit);
    let draft = here.releases().pop();
    here.stops(&here.land(&commit), "it is not published");
    assert_eq!(here.releases().pop(), draft);
}

#[test]
fn a_release_that_a_person_has_published_still_gets_into_main() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    here.trouble(&["PATCH git\trefuse"; 3]);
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
        "v0.2.0 is published, but it has a conflict with main",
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
    here.trouble(&["release edit\trefuse"; 3]);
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
        (&["PATCH git\trefuse"], ""),
        (&["PATCH git\trefuse"; 3], "could not be brought into main"),
        (&["PATCH git\tlose"], ""),
        (
            &["PATCH git\tlose", "GET compare\trefuse"],
            "GitHub has not answered",
        ),
        (&["release edit\trefuse"], ""),
        (&["release edit\tlose"], ""),
        (
            &["release edit\trefuse"; 3],
            "main has the version 0.2.0, but it is not published",
        ),
        (
            &["release edit\tlose", "GET releases\trefuse"],
            "maybe it is not published yet",
        ),
        (
            &["release edit\tlose", "GET git\trefuse"],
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
fn a_merge_whose_answer_was_lost_is_not_made_twice() {
    let here = Scene::new(ADDED);
    let commit = here.prepared();
    let theirs = here.push("new.txt", "new");
    here.trouble(&["POST merges\tlose"]);
    assert_eq!(here.land(&commit).code, 0);
    assert_eq!(here.github(&["rev-parse", "main^1"]), theirs);
    here.is_out(&commit);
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
        ("real-rows.sh", &["main"]),
        ("branch.sh", &["release/next", ""]),
        ("commit.sh", &["release/next", "main", "Release 0.2.0"]),
        ("land.sh", &["v0.2.0", NO_COMMIT, dist.to_str().unwrap()]),
        // Without the files
        ("land.sh", &["0.2.0", NO_COMMIT, dist.to_str().unwrap()]),
    ] {
        assert_eq!(here.run(script, words, &[]).code, 2, "{script} {words:?}");
    }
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
    let tests = ["cargo test", "tests/run.sh", "tests/extensions.sh"];
    steps.retain(|(step, _)| tests.iter().any(|test| step.contains(test)));
    steps
}

/// A variable `TARGET` let tests fail in the release of 0.13.0 that had passed in CI.
#[test]
fn tests_run_with_the_same_variables_in_a_release_as_in_ci() {
    // Those that are meant for the tests, and say which executable they are about or what has to be there
    let meant = ["FAKE_CLOCK", "PEFLEET_BEFORE", "PEFLEET_UNDER_TEST"];
    let meant = BTreeSet::from(meant.map(String::from));
    for (name, count) in [("ci.yml", 4), ("release.yml", 4)] {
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
    assert_eq!(count, 6);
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

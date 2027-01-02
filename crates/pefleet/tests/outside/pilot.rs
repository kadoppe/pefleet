//! The repository's optional landing experiment, with a real checkout and a slow local suite.

use crate::common::{git_env, read, root, script, write};
use crate::scene::{Scene, play_on_one_terminal};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

fn helper() -> PathBuf {
    root().join("tests/landing.py")
}

struct Pilot {
    main: PathBuf,
    tools: PathBuf,
    base: String,
    work: String,
}

struct Watcher(Child);

impl Drop for Watcher {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl Pilot {
    fn new(s: &mut Scene) -> Self {
        s.repository();
        let main = s.dir();
        let tools = main.join("../tools");
        std::fs::create_dir(&tools).unwrap();
        write(&main.join(".gitignore"), "/target\n/steps.json\n");
        write(
            &main.join("docs/PATTERN.md"),
            "# Intro\n\nOne two three\nfour five.\n",
        );
        s.git("add .");
        s.git("commit -qm prose");
        s.git("worktree add -qb pefleet/a ../work");
        write(
            &main.join("../work/docs/PATTERN.md"),
            "# Intro\n\nOne two\nthree four five.\n",
        );
        s.git("-C ../work commit -qam wrap");
        script(
            &tools.join("public"),
            "#!/bin/sh\n[ ! -e \"$TOOLS/private\" ]",
        );
        script(
            &tools.join("cargo"),
            r#"#!/bin/sh
set -eu
if [ "$1" = metadata ]; then
  echo '{"packages":[{"targets":[{"test":true,"name":"parts","kind":["test"]},{"test":true,"name":"outside","kind":["test"]}]}]}'
  exit 0
fi
echo "$1" >> "$TOOLS/commands"
[ ! -e "$TOOLS/bad-$1" ] || exit 1
if [ "$1" = test ] && [ ! -e "$TOOLS/empty" ]; then
  echo 'test documents::links_lead_somewhere ... ok'
  echo 'test documents::a_page_has_each_anchor_once ... ok'
  echo 'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out'
fi
if [ "$1" = test ] && [ -f "$TOOLS/move" ]; then
  git -C "$TOOLS/../repo" -c user.name=Fixture -c user.email=test@example.invalid commit -qm competing --allow-empty
fi"#,
        );
        script(
            &tools.join("suite"),
            r#"#!/bin/sh
set -eu
id=$(git rev-parse HEAD)
if git symbolic-ref -q HEAD; then exit 2; fi
echo "$id" >> "$TOOLS/runs"
n=0
while [ -e "$TOOLS/slow" ]; do
  n=$((n+1)); [ "$n" -lt 400 ] || exit 2
  sleep 0.05
done
mkdir -p "$1"
printf 'fmt 0 1\nclippy 0 1\nbuild 0 1\ncargo 0 1\n' > "$1/results"
{
  echo 'ok parts (test), 1 s'
  if [ ! -e "$TOOLS/partial" ]; then echo 'ok outside (test), 1 s'; fi
  echo 'test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s'
  if [ -e "$TOOLS/skip" ]; then
    echo 'test documents::links_lead_somewhere ... ignored'
  else
    echo 'test inbox::pehq::local::rust_peer ... ignored, set PEHQ_TEST_BIN to the pinned disposable Rust build'
  fi
  echo 'test inbox::pehq::local::rust_inbox ... ignored, set PEHQ_TEST_BIN to the disposable inbox and admission build'
  echo 'test result: ok. 3 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.01s'
  echo 'all test programs passed, 1 s'
} > "$1/cargo.txt"
[ ! -e "$TOOLS/missing" ] || exit 0
if [ -e "$TOOLS/mixed" ]; then echo '| cargo | FAILED |' > "$1/summary.md"; fi
printf '| cargo | ok 7 passed, 0 failed | 1 s |\nCommit %s, 4 s in all. Outputs: %s\n' "$id" "$1" >> "$1/summary.md"
[ ! -e "$TOOLS/fail" ]"#,
        );
        let p = Self {
            main,
            tools,
            base: s.tip("main"),
            work: s.tip("pefleet/a"),
        };
        p.run("verify", true);
        p
    }

    fn command(&self, op: &str) -> Command {
        let mut cmd = Command::new("python3");
        let mut path = self.tools.clone().into_os_string();
        path.push(":");
        path.push(crate::common::path());
        for (key, val) in git_env() {
            if let Some(v) = val {
                cmd.env(key, v);
            } else {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&self.main)
            .arg(helper())
            .arg(op)
            .env("TOOLS", &self.tools)
            .env("PATH", path);
        match op {
            "land" | "quick" => {
                cmd.current_dir(self.main.join("../work"))
                    .env("PEFLEET_GOAL_ID", "a")
                    .env("PEFLEET_GOAL_BRANCH", "pefleet/a")
                    .env("PEFLEET_GOAL_TARGET", "main")
                    .env("PEFLEET_GOAL_BASE", &self.base)
                    .env("PEFLEET_GOAL_REJECTED_BASES", "")
                    .env("PEFLEET_STEP_COMMIT", &self.work)
                    .env("PEFLEET_STEP_APPROVED_BY", "person");
                if op == "land" {
                    cmd.arg(self.tools.join("public"));
                }
            }
            "verify" | "resume" => {
                cmd.arg(self.tools.join("suite"));
            }
            _ => {}
        }
        cmd
    }

    #[track_caller]
    fn run(&self, op: &str, ok: bool) -> String {
        let output = self.command(op).output().unwrap();
        let said = String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned();
        assert_eq!(output.status.success(), ok, "{op}: {said}");
        said
    }

    fn watch(&self, branch: &str) -> Watcher {
        let mut child = Watcher(
            self.command("watch")
                .arg(branch)
                .arg(self.tools.join("suite"))
                .arg(self.tools.join("public"))
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        wait(|| self.run("status", true).contains("ready"));
        assert!(child.0.try_wait().unwrap().is_none());
        child
    }

    fn mark(&self, file: &str) {
        write(&self.tools.join(file), "");
    }
    fn remove(&self, file: &str) {
        std::fs::remove_file(self.tools.join(file)).unwrap();
    }
}

fn wait(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(15));
        sleep(Duration::from_millis(40));
    }
}

#[test]
fn releases_land_and_checks_the_pinned_commit_after_main_moves() {
    play_on_one_terminal(|s| {
        let p = Pilot::new(s);
        p.mark("slow");
        let mut watcher = p.watch("pefleet/a");
        p.run("land", true);
        assert_eq!(s.tip("main"), p.work);
        assert_eq!(
            read(&p.tools.join("commands")),
            "fmt\nclippy\nbuild\ntest\n"
        );
        assert!(p.run("status", true).contains("pending"));
        p.run("guard", false);
        p.run("resume", false);
        p.run("land", false);
        s.git("commit -qm later --allow-empty");
        p.remove("slow");
        assert!(watcher.0.wait().unwrap().success());
        assert_eq!(
            read(&p.tools.join("runs")),
            format!("{}\n{}\n", p.base, p.work)
        );
        assert!(p.run("status", true).contains("passed"));
        p.run("guard", false);
        p.run("resume", false);
    });
}

#[test]
fn interrupted_verification_holds_new_work_until_repair() {
    play_on_one_terminal(|s| {
        let p = Pilot::new(s);
        p.mark("slow");
        let watcher = p.watch("pefleet/a");
        p.run("land", true);
        wait(|| read(&p.tools.join("runs")).contains(&p.work));
        drop(watcher);
        p.run("resume", false);
        p.remove("slow");
        p.mark("fail");
        wait(|| p.run("status", true).contains("interrupted"));
        let record: serde_json::Value =
            serde_json::from_str(&read(&p.main.join(".git/landing-pilot/current"))).unwrap();
        let copy = PathBuf::from(record["clone"].as_str().unwrap());
        std::fs::rename(&copy, copy.with_file_name("lost")).unwrap();
        p.run("resume", false);
        let status = p.run("status", true);
        assert!(
            status.contains("failed") && status.contains(&p.work),
            "{status}"
        );
        s.set(
            "PEFLEET_WORKTREE_SETUP",
            &format!("python3 '{}' guard", helper().display()),
        );
        s.run("add blocked blocked");
        s.run("tick");
        assert_eq!(s.status("blocked"), "park");
        p.remove("fail");
        for problem in ["missing", "partial", "mixed", "skip"] {
            p.mark(problem);
            p.run("verify", false);
            p.run("guard", false);
            p.remove(problem);
        }
        p.run("verify", true);
        p.run("guard", true);
        s.behave("blocked", "working");
        s.run("continue blocked");
        s.run("tick");
        assert_eq!(s.status("blocked"), "running");
    });
}

#[test]
fn stale_readiness_approval_and_missing_checks_cannot_land() {
    play_on_one_terminal(|s| {
        let p = Pilot::new(s);
        p.run("land", false);
        let watcher = p.watch("pefleet/a");
        assert!(
            Command::new("kill")
                .args(["-STOP", &watcher.0.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        p.run("land", false);
        drop(watcher);
        p.run("land", false);
        let watcher = p.watch("pefleet/a");
        write(&p.main.join("local"), "unrelated edits");
        p.run("land", false);
        assert_eq!(read(&p.main.join("local")), "unrelated edits");
        std::fs::remove_file(p.main.join("local")).unwrap();
        let suite = p.tools.join("suite");
        let saved = read(&suite);
        write(&suite, "#!/bin/sh\nexit 1\n");
        p.run("land", false);
        assert_eq!(s.tip("main"), p.base);
        write(&suite, &saved);
        let public = p.tools.join("public");
        let saved = read(&public);
        write(&public, "#!/bin/sh\nexit 0\n");
        p.run("land", false);
        write(&public, &saved);
        assert!(
            !p.command("land")
                .env("PEFLEET_STEP_COMMIT", &p.base)
                .output()
                .unwrap()
                .status
                .success()
        );
        for file in ["private", "bad-clippy", "bad-test", "empty"] {
            p.mark(file);
            p.run("land", false);
            p.remove(file);
            assert_eq!(s.tip("main"), p.base);
        }
        p.mark("move");
        p.run("land", false);
        assert_ne!(s.tip("main"), p.base);
        assert_ne!(s.tip("main"), p.work);
        assert_eq!(s.git("log -1 --format=%s"), "competing");
        drop(watcher);
    });
}

#[test]
fn only_a_reflow_on_the_current_parent_qualifies() {
    play_on_one_terminal(|s| {
        let p = Pilot::new(s);
        p.run("quick", true);
        for text in [
            "# Intro\n\nOne two three four six.\n",
            "# Intro\n\nOne two\n\nthree four five.\n",
            "# Intro\n\nOne two  \nthree four five.\n",
            "# Intro\n\nOne two\nthree four five.",
        ] {
            write(&p.main.join("../work/docs/PATTERN.md"), text);
            s.git("-C ../work commit -qam other --amend");
            p.run("quick", false);
        }
        s.git(&format!(
            "-C ../work restore --source={} docs/PATTERN.md",
            p.work
        ));
        s.git("-C ../work add --chmod=+x docs/PATTERN.md");
        s.git("-C ../work commit -qm mode --amend");
        p.run("quick", false);
        s.git("-C ../work add --chmod=-x docs/PATTERN.md");
        write(&p.main.join("../work/extra"), "extra");
        s.git("-C ../work add .");
        s.git("-C ../work commit -qm mixed --amend");
        p.run("quick", false);
        assert_eq!(s.tip("main"), p.base);
    });
}

#[test]
fn a_real_gate_supplies_the_approval_and_full_work_outlives_the_step() {
    play_on_one_terminal(|s| {
        let p = Pilot::new(s);
        s.steps(&serde_json::json!([
            {"name":"impl","prompt":"Edit the paragraph","checks":["review/ran","local/public"]},
            {"type":"gate","name":"look"},
            {"name":"land","resources":["land"],"prompt":"Land","checks":["trunk/merged","local/public","local/pilot"]}
        ]));
        s.extension("review/ran", "exit 0");
        s.extension("local/public", "exit 0");
        s.extension("local/pilot",&format!(
            "export TOOLS='{}'\nexport PATH=\"$TOOLS:$PATH\"\nexec python3 '{}' land \"$TOOLS/public\"",
            p.tools.display(),helper().display()));
        s.run("add b B --steps-file steps.json");
        s.behave("b", "working");
        s.run("tick");
        write(
            &s.worktree("b").join("docs/PATTERN.md"),
            "# Intro\n\nOne two three four\nfive.\n",
        );
        s.git("-C ../repo.worktrees/b commit -qam prose");
        s.finish("b");
        s.run("tick");
        assert_eq!(s.status("b"), "gate");
        p.run("quick", true);
        p.mark("slow");
        let approved = s.tip("pefleet/b");
        let mut watcher = p.watch("pefleet/b");
        s.run("approve b");
        s.run("tick");
        s.finish("b");
        s.run("tick");
        assert!(s.log().contains("DONE b"), "{}", s.log());
        assert_eq!(s.tip("main"), approved);
        assert!(!s.goal_dir("b").join("tested").exists());
        assert!(p.run("status", true).contains("pending"));
        p.run("quick", false);
        p.remove("slow");
        assert!(watcher.0.wait().unwrap().success());
        p.run("guard", true);
    });
}

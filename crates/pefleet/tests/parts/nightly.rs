//! `tests/nightly-real-run.sh` and its template for launchd: what GitHub hears of a real run. Stand-ins take the place of
//! gh, cargo and `tests/real-run.sh`. The real `real-run.sh` is in `tests/outside/real_run.rs`.

use crate::common;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::{
    Temp, commit_text, git_env, read, repository, root, run_git, script, start_with_usual_signals,
    within, write,
};

const ROW: &str = "| tmux 3.8a | 2.1.346 | 0.9.0 | macOS | 2026-01-01 |";
const NO: &str =
    "NO: pefleet 0.9.0 does not work as expected with tmux 3.8a and Claude Code 2.1.346";

/// Writes down what it is asked, and gives the statuses in `statuses`. It does what is in `gh-does` before.
const GH: &str = r#"#!/bin/bash
printf '%s\n' "$*" >> "$AT/gh-calls"
[ ! -e "$AT/gh-does" ] || . "$AT/gh-does"
case "$*" in
  "api repos/{owner}/{repo}/commits/"*"/statuses?per_page=100") cat "$AT/statuses" ;;
  "api --method POST repos/{owner}/{repo}/statuses/"*) echo '{}' ;;
  *) exit 2 ;;
esac"#;

struct Night {
    dir: Temp,
    /// The newest commit on `main` of GitHub
    commit: String,
}

impl Night {
    /// GitHub has a commit whose `tests/real-run.sh` is this.
    fn new(real_run: &str) -> Self {
        let dir = Temp::new();
        let github = dir.join("github");
        repository(&github);
        write(&github.join(".gitignore"), "/target\n");
        run_git(&github, &["add", ".gitignore"]);
        std::fs::create_dir(github.join("tests")).unwrap();
        // Writing it again keeps the mode.
        script(&github.join("tests/real-run.sh"), "");
        let text = format!("#!/bin/bash\necho \"$*\" >> \"$AT/runs\"\n{real_run}\n");
        let commit = commit_text(&github, "tests/real-run.sh", &text);

        // The checkout of the person has another commit and something unfinished.
        let mine = dir.join("mine");
        repository(&mine);
        let origin = github.to_str().unwrap();
        run_git(&mine, &["remote", "add", "origin", origin]);
        std::fs::create_dir(mine.join("tests")).unwrap();
        let nightly = read(&root().join("tests/nightly-real-run.sh"));
        script(&mine.join("tests/nightly-real-run.sh"), &nightly);

        let bin = dir.join("bin");
        std::fs::create_dir(&bin).unwrap();
        script(&bin.join("gh"), GH);
        let cargo = "#!/bin/bash\n[ ! -e \"$AT/no-build\" ] && echo \"$PWD $*\" >> \"$AT/builds\"";
        script(&bin.join("cargo"), cargo);
        script(&bin.join("caffeinate"), "#!/bin/bash");
        // The machine slept long ago.
        let sysctl = "#!/bin/bash\n[ \"$*\" = '-n kern.sleeptime' ] && echo \"{ sec = $(cat \"$AT/slept\" || echo 5), usec = 1 } Thu\"";
        script(&bin.join("sysctl"), sysctl);
        write(&dir.join("statuses"), "[]");
        Night { dir, commit }
    }

    fn command(&self, terminals: &[&str]) -> Command {
        let mut command = Command::new(self.dir.join("mine/tests/nightly-real-run.sh"));
        for (name, value) in git_env() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        let path = common::path();
        let path = path.to_str().unwrap();
        command
            .args(terminals)
            .env("AT", &*self.dir)
            .env("HOME", &*self.dir)
            .env_remove("NIGHTLY_DIR")
            .env("NIGHTLY_RETRY_SECS", "0")
            .env("NIGHTLY_AGAIN_SECS", "0")
            .env("PATH", format!("{}:{path}", self.dir.join("bin").display()))
            // Another executable and another repository
            .env("PEFLEET_UNDER_TEST", "/another/pefleet")
            .env("GH_REPO", "another/repository")
            .stdin(Stdio::null());
        command
    }

    /// Run it to its end, and give back what it said.
    #[track_caller]
    fn ends(&self, terminals: &[&str], code: i32) -> String {
        let output = self.command(terminals).output().unwrap();
        let said = [output.stdout, output.stderr].concat();
        let said = String::from_utf8(said).unwrap();
        assert_eq!(output.status.code(), Some(code), "{said}");
        assert!(!self.home().join("lock").exists());
        said
    }

    fn home(&self) -> PathBuf {
        self.dir.join("pefleet-nightly")
    }

    fn file(&self, name: &str) -> String {
        read(&self.dir.join(name))
    }

    /// The statuses that GitHub got for its commit
    fn told(&self) -> Vec<String> {
        let start = format!(
            "api --method POST repos/{{owner}}/{{repo}}/statuses/{} -f state=",
            self.commit.trim()
        );
        let calls = self.file("gh-calls");
        let posts = calls.lines().filter(|call| call.contains("POST"));
        posts
            .map(|call| call.strip_prefix(&start).expect(call).to_owned())
            .collect()
    }
}

fn says(text: &str, code: i32) -> String {
    format!("echo '{text}'\nexit {code}")
}

fn yes() -> String {
    says(&format!("YES: all went well\n\n{ROW}"), 0)
}

#[test]
fn a_yes_is_a_success_with_the_row() {
    let night = Night::new(&format!(
        "[ -z \"${{PEFLEET_UNDER_TEST+x}}${{GH_REPO+x}}\" ] || exit 9\n{}",
        yes()
    ));
    let before = run_git(&night.dir.join("mine"), &["status", "--porcelain"]);
    night.ends(&[], 0);
    let told = format!("success -f context=real-run/tmux -f description={ROW}");
    assert_eq!(night.told(), [told]);
    assert_eq!(night.file("runs"), "tmux\n");
    let clone = night.home().join("repo");
    let build = format!("{} build --release --locked --quiet\n", clone.display());
    assert_eq!(night.file("builds"), build);
    // Nothing happens to the checkout of the person.
    let after = run_git(&night.dir.join("mine"), &["status", "--porcelain"]);
    assert_eq!(after, before);

    // The next night has another commit.
    let github = night.dir.join("github");
    let text = read(&github.join("tests/real-run.sh")).replace("2.1.346", "2.1.347");
    let commit = commit_text(&github, "tests/real-run.sh", &text);
    night.ends(&[], 0);
    let calls = night.file("gh-calls");
    let last = calls.lines().last().unwrap();
    assert!(
        last.contains(commit.trim()) && last.contains("2.1.347"),
        "{last}"
    );
}

#[test]
fn a_no_is_a_failure_and_the_next_terminal_is_tried() {
    let no = says(&format!("FAIL  in /a/private/place\n{NO}"), 1);
    let yes = yes().replace("tmux", "Rex");
    let night = Night::new(&format!("if [ \"$1\" = tmux ]; then\n{no}\nfi\n{yes}"));
    night.ends(&["tmux", "rex"], 1);
    let row = ROW.replace("tmux", "Rex");
    assert_eq!(
        night.told(),
        [
            format!("failure -f context=real-run/tmux -f description={NO}"),
            format!("success -f context=real-run/rex -f description={row}"),
        ]
    );
}

/// The agent can have a bad minute, or its service.
#[test]
fn one_no_is_not_enough() {
    let no = says(NO, 1);
    for (second, code, told) in [(yes(), 0, 1), (says("NOT RUN: busy", 2), 2, 0)] {
        let first = "[ $(grep -c . \"$AT/runs\") -eq 1 ]";
        let night = Night::new(&format!("if {first}; then\n{no}\nfi\n{second}"));
        night.ends(&[], code);
        assert_eq!(night.file("runs"), "tmux\ntmux\n");
        let posts = night.told();
        assert_eq!(posts.len(), told);
        assert!(posts.iter().all(|post| post.starts_with("success ")));
    }
}

/// launchd waits for two minutes, and a lock that stays would stop all later nights.
#[test]
fn a_run_that_is_cut_off_before_its_second_try_ends_at_once() {
    let night = Night::new(&says(NO, 1));
    let mut command = night.command(&[]);
    let command = command.env("NIGHTLY_AGAIN_SECS", "300");
    let mut running = start_with_usual_signals(command.stdout(Stdio::piped()));
    let said = night.home().join("tmux.txt");
    let long = Duration::from_secs(30);
    assert!(within(long, || read(&said).contains(NO)));
    // It waits by then.
    std::thread::sleep(Duration::from_secs(1));
    // SAFETY: kill touches no memory. The child has not been waited for, so the number is still its own.
    unsafe { libc::kill(running.id().cast_signed(), libc::SIGTERM) };
    assert_eq!(running.wait().unwrap().code(), Some(2));
    assert!(!night.home().join("lock").exists());
    assert_eq!(night.told(), [""; 0]);
}

/// The network can be missing for a moment after the Mac has woken up.
#[test]
fn a_fetch_that_fails_is_tried_again() {
    let night = Night::new(&yes());
    let git = "#!/bin/bash\nif [ \"$1\" = fetch ] && mkdir \"$AT/failed\" 2>/dev/null; then exit 128; fi\nPATH=\"${PATH#*:}\" exec git \"$@\"";
    script(&night.dir.join("bin/git"), git);
    night.ends(&[], 0);
    assert!(night.dir.join("failed").exists());
    assert_eq!(night.told().len(), 1);
}

/// A failure stops a release, so it has to be an answer about pefleet.
#[test]
fn without_an_answer_there_is_no_status() {
    for real_run in [
        says("NOT RUN: do this first", 2),
        says("NO ANSWER: the run was cut off", 2),
        // Something else went wrong, whatever the code
        says("command not found", 1),
        says(NO, 127),
        says(ROW, 0),
        says("YES: but no row", 0),
        "kill -9 $$".into(),
    ] {
        let night = Night::new(&real_run);
        let said = night.ends(&[], 2);
        assert!(said.contains("No answer for tmux"), "{said}");
        assert_eq!(night.told(), [""; 0], "{real_run}");
    }
}

/// The limits of the run go on while the machine sleeps, so it looks as if the worker did not get on.
#[test]
fn a_no_does_not_count_if_the_machine_slept() {
    let night = Night::new(&format!("date +%s > \"$AT/slept\"\n{}", says(NO, 1)));
    let said = night.ends(&[], 2);
    assert!(said.contains("has been asleep"), "{said}");
    assert_eq!(night.told(), [""; 0]);
}

#[test]
fn only_the_newest_status_can_make_a_run_unnecessary() {
    let status = |context: &str, state: &str, text: &str| serde_json::json!({"context": context, "state": state, "description": text});
    let good = status("real-run/tmux", "success", ROW);
    let bad = status("real-run/tmux", "failure", NO);
    let other = status("real-run/rex", "success", "another row");
    for (statuses, asked) in [
        (vec![&other, &good, &bad], format!("tmux --unless {ROW}\n")),
        (vec![&other, &bad, &good], "tmux\n".into()),
    ] {
        let night = Night::new(&format!("[ $# -eq 1 ] || exit 3\n{}", yes()));
        let text = serde_json::to_string(&statuses).unwrap();
        write(&night.dir.join("statuses"), &text);
        night.ends(&[], 0);
        assert_eq!(night.file("runs"), asked);
        assert_eq!(night.told().len(), usize::from(asked == "tmux\n"));
    }
}

#[test]
fn nothing_is_spent_if_github_does_not_answer() {
    for (does, secs) in [
        ("echo 'gh: not logged in' >&2; exit 1", "60"),
        ("echo '{\"message\": \"Not Found\"}'; exit 0", "60"),
        // It would answer later.
        ("sleep 20 > /dev/null 2>&1", "1"),
    ] {
        let night = Night::new(&yes());
        write(&night.dir.join("gh-does"), does);
        let mut command = night.command(&[]);
        let output = command.env("NIGHTLY_ANSWER_SECS", secs).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(night.file("builds"), "");
        assert_eq!(night.file("runs"), "");
    }
    // Nor if there is nothing to fetch, or it cannot be built
    let night = Night::new(&yes());
    std::fs::rename(night.dir.join("github"), night.dir.join("gone")).unwrap();
    let said = night.ends(&[], 2);
    assert!(said.contains("cannot fetch"), "{said}");
    std::fs::rename(night.dir.join("gone"), night.dir.join("github")).unwrap();
    write(&night.dir.join("no-build"), "");
    let said = night.ends(&[], 2);
    assert!(said.contains("cannot build"), "{said}");
    assert_eq!(night.file("runs"), "");
    assert_eq!(night.told(), [""; 0]);
}

/// The answer of a run is worth another try.
#[test]
fn an_answer_is_sent_again_until_github_takes_it() {
    let night = Night::new(&says(NO, 1));
    let busy = "case $* in *POST*) [ $(grep -c POST \"$AT/gh-calls\") -ge 3 ] || exit 1 ;; esac";
    write(&night.dir.join("gh-does"), busy);
    night.ends(&[], 1);
    assert_eq!(night.told().len(), 3);

    let night = Night::new(&yes());
    let down = "case $* in *POST*) echo 'HTTP 502'; exit 1 ;; esac";
    write(&night.dir.join("gh-does"), down);
    let said = night.ends(&[], 1);
    assert!(said.contains("HTTP 502"), "{said}");
    assert!(said.contains("did not take this answer"), "{said}");
}

/// The script for one terminal closes its worker when it is told to end.
#[test]
fn a_run_that_is_cut_off_ends_the_one_for_the_terminal() {
    let night = Night::new(
        "trap 'sleep 0.5; echo could not close; echo closed > \"$AT/worker\"; exit 2' TERM\necho open > \"$AT/worker\"\nwhile :; do sleep 0.1; done",
    );
    let running = start_with_usual_signals(night.command(&[]).stdout(Stdio::piped()));
    let long = Duration::from_secs(30);
    assert!(within(long, || night.file("worker") == "open\n"));
    // Another one leaves it alone.
    let output = night.command(&[]).output().unwrap();
    let said = String::from_utf8(output.stderr).unwrap();
    assert!(said.contains("another run uses"), "{said}");
    // SAFETY: kill touches no memory. The child has not been waited for, so the number is still its own.
    unsafe { libc::kill(running.id().cast_signed(), libc::SIGTERM) };
    let output = running.output();
    let said = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(2), "{said}");
    assert!(said.contains("could not close\nNO ANSWER"), "{said}");
    assert_eq!(night.file("worker"), "closed\n");
    assert_eq!(night.told(), [""; 0]);
    assert!(!night.home().join("lock").exists());
}

#[test]
fn a_directory_of_somebody_else_is_left_alone() {
    let night = Night::new(&yes());
    write(&night.home().join("mine.txt"), "mine");
    let said = night.ends(&[], 2);
    assert!(said.contains("has not made it"), "{said}");
    assert_eq!(night.file("gh-calls"), "");
}

/// The command in CONTRIBUTING.md fills in all that is open.
#[test]
fn the_template_for_launchd_can_be_filled_in() {
    let page = read(&root().join("CONTRIBUTING.md"));
    let begin = page.find("sed -e \"s|@REPOSITORY@").expect("no command");
    let command = page[begin..].split("\nlaunchctl").next().unwrap();
    // Never the real launchd, however the page changes
    assert!(
        command.len() < 300 && !command.contains("launchctl"),
        "{command}"
    );
    let dir = Temp::new();
    let agents = dir.join("Library/LaunchAgents");
    std::fs::create_dir_all(&agents).unwrap();
    let mut bash = Command::new("bash");
    let status = bash.args(["-c", command]).env("HOME", &*dir);
    assert!(status.current_dir(root()).status().unwrap().success());
    let file = agents.join("pefleet.nightly-real-run.plist");
    let text = read(&file);
    for open in ["@REPOSITORY@", "@PATH@", "@HOME@"] {
        assert!(!text.contains(open), "{open}: {text}");
    }
    let log = format!("<string>{}/Library/Logs/", dir.display());
    assert_eq!(text.matches(&log).count(), 2, "{text}");
    if cfg!(target_os = "macos") {
        let output = Command::new("plutil").arg("-lint").arg(&file).output();
        assert!(output.unwrap().status.success(), "{text}");
    }
}

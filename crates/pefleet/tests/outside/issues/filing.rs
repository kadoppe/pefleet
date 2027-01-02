//! The personal skill, with a private home and only a stand-in for gh on PATH.
use super::*;
use crate::common::{root, script};
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const HERE: &str = "github.com/ada/tools";
const URL: &str = "https://github.com/ada/tools/issues/7";
const GRANT: &str = ".config/pefleet/issue-filing/grant.json";

fn draft() -> Value {
    json!({"title":"Repair search","body":"Search misses words.","kind":"bug",
        "source":"direct-public-request","privacy":"passed","duplicates":"clear"})
}

struct Person {
    home: PathBuf,
    python: PathBuf,
    path: PathBuf,
}

impl Person {
    fn new(s: &Scene) -> Self {
        let person = Self::fresh(s);
        let home = &person.home;
        let grant = home.join(GRANT);
        write(
            &grant,
            &json!({"policy":"public-routine-v1","repository":HERE,
            "repository_id":"R_1","publisher":"github:1","expires_at":"2099-01-01T00:00:00Z"})
            .to_string(),
        );
        fs::set_permissions(&grant, fs::Permissions::from_mode(0o600)).unwrap();
        for directory in grant
            .ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(home))
        {
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();
        }
        person
    }

    fn fresh(s: &Scene) -> Self {
        let home = s.dir().canonicalize().unwrap().join("person");
        let output = Command::new("python3")
            .args(["-I", "-c", "import sys; print(sys.executable)"])
            .output()
            .unwrap();
        let python = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
        assert!(python.is_absolute());
        fs::create_dir(&home).unwrap();
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        script(
            &home.join("gh"),
            &format!("#!{} -I\n{}", python.display(), include_str!("fake-gh.py")),
        );
        let helper = root().join("claude-plugin/skills/add-goals/scripts/file-issue.py");
        fs::copy(helper, home.join("file-issue.py")).unwrap();
        Self {
            path: home.clone(),
            home,
            python,
        }
    }

    fn invoke(&self, args: &[&str], input: &Value) -> (i32, String) {
        let mut child = Command::new(&self.python)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", &self.path)
            .env("GH_TOKEN", "ignored")
            .current_dir(&self.home)
            .args(["-I", "file-issue.py"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let status = out.status.code().unwrap();
        (
            status,
            String::from_utf8([out.stdout, out.stderr].concat()).unwrap(),
        )
    }

    fn call(&self, args: &[&str], input: &Value, code: i32) -> String {
        let (status, text) = self.invoke(args, input);
        assert_eq!(status, code, "{text}");
        text
    }

    fn file(&self, code: i32) -> String {
        self.call(&["file", HERE], &draft(), code)
    }

    fn posts(&self) -> usize {
        read(&self.home.join("posts")).lines().count()
    }
}

#[test]
fn one_public_issue_with_the_usual_login_and_no_goal() {
    play_on_one_terminal(|s| {
        tracker(s);
        s.set("PEFLEET_TRACKER_PEOPLE", "github:1");
        let before = queue(s);
        let p = Person::new(s);
        thread::scope(|scope| {
            let file = || p.invoke(&["file", HERE], &draft());
            let other = scope.spawn(file);
            let mut results = [file(), other.join().unwrap()];
            results.sort();
            assert_eq!(results[0].0, 0, "{results:?}");
            assert!(results[0].1.contains(URL));
            assert_eq!(results[1].0, 1);
            assert!(results[1].1.contains("duplicate"));
        });
        assert!(p.file(1).contains("duplicate"));
        assert_eq!(p.posts(), 1);
        let posted: Value = serde_json::from_str(&read(&p.home.join("posts"))).unwrap();
        assert_eq!(
            posted,
            json!({"repositoryId":"R_1","title":"Repair search","body":"Search misses words.\n\nFiled by an agent. Filing alone does not request work."})
        );
        assert_eq!(queue(s), before);
        assert!(!s.home().join("asked").exists());
        fs::remove_file(p.home.join(GRANT)).unwrap();
        let history = p.call(&["history"], &Value::Null, 0);
        assert!(history.contains(URL) && !history.contains("misses words"));
        let mut next = draft();
        next["title"] = json!("Another bug");
        assert!(p.call(&["file", HERE], &next, 1).contains("grant"));
        assert_eq!(p.posts(), 1);
    });
}

#[test]
fn scope_and_privacy_are_checked_before_posting() {
    play_on_one_terminal(|s| {
        let p = Person::new(s);
        for repo in ["github.com/bob/tools", "example.org/ada/tools"] {
            assert!(p.call(&["file", repo], &draft(), 1).contains("repository"));
        }
        for (field, value) in [
            ("privacy", "failed"),
            ("source", "comment"),
            ("title", "private/example.txt"),
            ("body", "token=example"),
        ] {
            let mut unsafe_draft = draft();
            unsafe_draft[field] = json!(value);
            assert!(p.call(&["file", HERE], &unsafe_draft, 1).contains("draft"));
        }
        let mut missing = draft();
        missing.as_object_mut().unwrap().remove("privacy");
        assert!(p.call(&["file", HERE], &missing, 1).contains("draft"));
        assert!(!p.home.join("queries").exists());
        let grant = p.home.join(GRANT);
        let good = read(&grant);
        for bad in [
            "{}".to_string(),
            good.replace("2099", "2001"),
            good.replace("R_1", "R_2"),
            good.replace("github:1", "github:2"),
        ] {
            write(&grant, &bad);
            assert!(p.file(1).contains("grant"));
        }
        write(&grant, &good);
        for (mode, reason) in [
            ("private", "grant mismatch"),
            ("incomplete", "incomplete"),
            ("closed", "duplicate"),
            ("switch", "grant mismatch"),
            ("revoke", "missing grant"),
        ] {
            write(&p.home.join("mode"), mode);
            let refusal = p.file(1);
            assert!(refusal.contains(reason), "{mode}: {refusal}");
        }
        assert_eq!(p.posts(), 0);
    });
}

#[test]
fn a_lost_reply_blocks_even_a_renamed_retry_until_reconciled() {
    play_on_one_terminal(|s| {
        let p = Person::new(s);
        write(&p.home.join("mode"), "lost");
        assert!(p.file(2).contains("pending"));
        let history = p.call(&["history"], &Value::Null, 0);
        let attempt: Value = serde_json::from_str(&history).unwrap();
        let id = attempt["attempt"].as_str().unwrap();
        let mut changed = draft();
        changed["title"] = json!("New title");
        assert!(p.call(&["file", HERE], &changed, 2).contains(id));
        fs::remove_file(p.home.join(GRANT)).unwrap();
        assert!(
            p.call(&["reconcile", id], &Value::Null, 2)
                .contains("pending")
        );
        write(&p.home.join("mode"), "visible");
        assert!(p.call(&["reconcile", id], &Value::Null, 0).contains(URL));
        assert_eq!(p.posts(), 1);
    });
}

fn direct() -> Value {
    let mut request = draft();
    request["repository_id"] = json!("R_1");
    request["publisher"] = json!("github:1");
    request
}

fn filing_with_git_ancestor(linked: bool, granted: bool) {
    play_on_one_terminal(|s| {
        let mut p = if granted {
            Person::new(s)
        } else {
            Person::fresh(s)
        };
        let (action, input) = if granted {
            ("file", draft())
        } else {
            ("direct", direct())
        };
        let args = [action, HERE];
        let prefix = p.home.join("tools");
        fs::create_dir_all(prefix.join(".git")).unwrap();
        let bin = prefix.join("bin");
        fs::create_dir(&bin).unwrap();
        let gh = if linked {
            let target = prefix.join("Cellar/gh/2.108.0/bin/gh");
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            symlink("../Cellar/gh/2.108.0/bin/gh", bin.join("gh")).unwrap();
            target
        } else {
            bin.join("gh")
        };
        fs::rename(p.home.join("gh"), &gh).unwrap();

        p.path = PathBuf::from("tools/bin");
        assert_eq!(p.call(&args, &input, 1).trim(), "Stopped: unsafe PATH");
        p.path = bin;
        let store = p.home.join(".config/.git");
        write(&store, "gitdir: elsewhere");
        assert_eq!(p.call(&args, &input, 1).trim(), "Stopped: checkout");
        fs::remove_file(store).unwrap();
        let helper = p.home.join("file-issue.py");
        let source = prefix.join("file-issue.py");
        fs::rename(&helper, &source).unwrap();
        symlink(&source, &helper).unwrap();
        assert_eq!(p.call(&args, &input, 1).trim(), "Stopped: checkout");
        fs::remove_file(&helper).unwrap();
        fs::rename(source, helper).unwrap();
        assert!(p.call(&["history"], &Value::Null, 0).is_empty());
        assert!(!p.home.join("started").exists());

        assert_eq!(p.call(&args, &input, 0).trim(), format!("{URL} github:1"));
        assert_eq!(read(&p.home.join("started")), gh.to_str().unwrap());
        assert!(p.call(&args, &input, 1).contains("duplicate"));
        assert_eq!(p.posts(), 1);
    });
}

#[test]
fn homebrew_link_under_git() {
    filing_with_git_ancestor(true, false);
    filing_with_git_ancestor(true, true);
}

#[test]
fn ordinary_gh_under_git() {
    filing_with_git_ancestor(false, true);
    filing_with_git_ancestor(false, false);
}

#[test]
fn direct_filing_needs_no_setup_and_leaves_no_grant_or_goal() {
    play_on_one_terminal(|s| {
        let before = queue(s);
        let p = Person::fresh(s);
        assert!(p.call(&["history"], &Value::Null, 0).is_empty());
        assert!(!p.home.join(".config").exists());
        let args = ["direct", HERE];
        assert_eq!(
            p.call(&args, &direct(), 0).trim(),
            format!("{URL} github:1")
        );
        let posted: Value = serde_json::from_str(&read(&p.home.join("posts"))).unwrap();
        assert_eq!(
            posted,
            json!({"repositoryId":"R_1","title":"Repair search",
            "body":"Search misses words.\n\nFiled by an agent. Filing alone does not request work."})
        );
        assert!(!p.home.join(GRANT).exists());
        assert_eq!(queue(s), before);
        assert!(p.call(&args, &direct(), 1).contains("duplicate"));
        assert!(p.file(1).contains("missing grant"));
        assert_eq!(p.posts(), 1);
    });
}

#[test]
fn direct_filing_checks_the_instruction_and_the_expected_destination() {
    play_on_one_terminal(|s| {
        let p = Person::fresh(s);
        let args = ["direct", HERE];
        for source in ["suggestion", "queue", "worker", "tracker", "project"] {
            let mut request = direct();
            request["source"] = json!(source);
            assert!(p.call(&args, &request, 1).contains("draft"));
        }
        for field in ["publisher", "repository_id"] {
            let mut request = direct();
            request.as_object_mut().unwrap().remove(field);
            p.call(&args, &request, 1);
        }
        p.call(&["direct", ""], &direct(), 1);
        p.call(&args, &json!([direct(), direct()]), 1);
        std::os::unix::fs::symlink(&p.home, p.home.join(".config")).unwrap();
        p.call(&args, &direct(), 1);
        fs::remove_file(p.home.join(".config")).unwrap();
        assert!(!p.home.join("queries").exists());
        for field in ["publisher", "repository_id"] {
            let mut request = direct();
            request[field] = if field == "publisher" {
                json!("github:2")
            } else {
                json!("R_2")
            };
            assert!(p.call(&args, &request, 1).contains("mismatch"));
        }
        for (mode, reason) in [
            ("private", "mismatch"),
            ("closed", "duplicate"),
            ("incomplete", "incomplete"),
            ("switch", "mismatch"),
        ] {
            write(&p.home.join("mode"), mode);
            assert!(p.call(&args, &direct(), 1).contains(reason), "{mode}");
        }
        assert_eq!(p.posts(), 0);
    });
}

#[test]
fn direct_and_granted_filings_share_pending_attempts_and_confirmations() {
    play_on_one_terminal(|s| {
        let p = Person::new(s);
        let grant = read(&p.home.join(GRANT));
        write(&p.home.join("mode"), "lost");
        let mut request = direct();
        request["kind"] = json!("improvement");
        p.call(&["direct", HERE], &request, 2);
        let entry: Value = serde_json::from_str(&p.call(&["history"], &Value::Null, 0)).unwrap();
        let id = entry["attempt"].as_str().unwrap();
        request["title"] = json!("Different wording");
        assert!(p.call(&["direct", HERE], &request, 2).contains(id));
        assert!(p.file(2).contains(id));
        write(&p.home.join("mode"), "visible");
        assert!(p.call(&["reconcile", id], &Value::Null, 0).contains(URL));
        write(&p.home.join("mode"), "");
        assert!(p.file(1).contains("duplicate"));
        assert_eq!(p.posts(), 1);
        assert_eq!(read(&p.home.join(GRANT)), grant);
    });
}

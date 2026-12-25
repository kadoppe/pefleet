use crate::common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use common::{
    Silence, Temp, asked, commit, commit_text, git, git_that_counts, info, read, repository,
    run_git, script, warn, write,
};
use pefleet::drivers::git::{Listed, Repo};
use pefleet::drivers::include::{self, Include};
use pefleet::drivers::leftovers::{self, Marks};
use pefleet::drivers::program::Program;
use pefleet::drivers::worktree::{PlainDirectory, UNFINISHED, Worktrees};
use pefleet::drivers::{
    Fact, Foresight, Inspection, Landed, Level, Look, Made, Predecessor, Prepared, Probe, Proof,
    Reached, StartsFrom, Work, Workspace, WorkspaceSpec,
};

static STOP: AtomicBool = AtomicBool::new(true);

struct Fixture {
    t: Temp,
    repo: PathBuf,
    /// Where worktrees go
    root: PathBuf,
    worktrees: Worktrees,
    git: Program,
}

fn fixture() -> Fixture {
    let t = Temp::new();
    let repo = t.join("repo");
    repository(&repo);
    Fixture {
        root: t.join("repo.worktrees"),
        worktrees: Worktrees {
            git: git(),
            root: None,
            copy: String::new(),
            include: None,
            merge_after: true,
            base: "HEAD".into(),
            scratch: t.to_path_buf(),
            fetch_log: t.join("fetch.log"),
            fetch_limit: Duration::from_secs(60),
            limit: Duration::from_secs(60),
            change_limit: Duration::from_secs(60),
            stop: None,
        },
        git: git(),
        repo,
        t,
    }
}

impl Fixture {
    fn spec(&self, id: &str) -> WorkspaceSpec {
        WorkspaceSpec {
            id: id.into(),
            cwd: self.repo.clone(),
            branch: format!("pefleet/{id}"),
            ..WorkspaceSpec::default()
        }
    }

    fn probe(&self, secs: u64) -> Probe<'_> {
        Probe {
            scratch: &self.t,
            limit: Duration::from_secs(secs),
            stop: None,
        }
    }

    fn foresee(&self, spec: &WorkspaceSpec) -> Foresight {
        self.worktrees.foresee(spec, &self.probe(60))
    }

    fn prepare(&self, spec: &WorkspaceSpec) -> (Result<Prepared, String>, Vec<Fact>) {
        let mut facts = Vec::new();
        let result = self.worktrees.prepare(spec, &mut |fact| facts.push(fact));
        (result, facts)
    }

    fn ask<'a>(&'a self, dir: &'a Path) -> Repo<'a> {
        Repo {
            git: &self.git,
            dir,
        }
    }

    fn head(&self) -> String {
        run_git(&self.repo, &["rev-parse", "HEAD"])
    }

    /// A branch with one more commit than main
    fn branch(&self, name: &str, file: &str, text: &str) -> String {
        run_git(&self.repo, &["switch", "-q", "-c", name, "main"]);
        let sha = commit_text(&self.repo, file, text);
        run_git(&self.repo, &["switch", "-q", "main"]);
        sha
    }
}

fn after(branch: &str) -> Predecessor {
    Predecessor {
        branch: branch.into(),
        reached: None,
    }
}

fn base(commit: &str, label: Option<&str>) -> Fact {
    Fact::Base {
        commit: commit.into(),
        label: label.map(Into::into),
    }
}

fn target(branch: &str) -> Fact {
    Fact::Target(branch.into())
}

#[test]
fn new_worktree_and_the_same_again() {
    let mut f = fixture();
    let (repo, wt, head) = (f.repo.clone(), f.root.join("a"), f.head());
    let mut spec = f.spec("a");
    spec.cwd = f.repo.join("sub");
    let (prepared, facts) = f.prepare(&spec);
    let made = |fresh| Prepared {
        dir: wt.join("sub"),
        worktree: Some(Made {
            path: wt.clone(),
            branch: "pefleet/a".into(),
            repo: repo.clone(),
            fresh,
        }),
    };
    assert_eq!(prepared, Ok(made(true)));
    let text = format!(
        "created the worktree {} (branch pefleet/a, from HEAD)",
        wt.display()
    );
    assert_eq!(
        facts,
        [base(&head, Some("HEAD")), info(&text), target("main")]
    );

    // Later the setting for the place has changed, but the goal has its worktree. Unfinished work stays.
    write(&wt.join("draft"), "");
    f.worktrees.root = Some(f.t.join("elsewhere"));
    f.worktrees.copy = "README.txt".into();
    spec.recorded = Some(wt.clone());
    spec.target = Some("release".into());
    let (prepared, facts) = f.prepare(&spec);
    assert_eq!(prepared, Ok(made(false)));
    let text = format!("reusing the existing worktree {}", wt.display());
    assert_eq!(facts, [info(&text), target("release")]);
    assert!(wt.join("draft").exists());

    // That there is none is settled too, whatever branch is checked out by now.
    spec.target = Some(String::new());
    assert_eq!(f.prepare(&spec).1, [info(&text), target("")]);
}

#[test]
fn worktree_on_another_branch() {
    let f = fixture();
    let mut spec = f.spec("a");
    f.prepare(&spec).0.unwrap();
    let wt = f.root.join("a");
    run_git(&wt, &["switch", "-q", "-c", "elsewhere"]);
    let text = format!(
        "the existing worktree is on another branch: {}",
        wt.display()
    );
    let refused = |spec: &WorkspaceSpec, why: &str| {
        let error = f.prepare(spec).0.unwrap_err();
        assert!(error.starts_with(&format!("{text} {why}")), "{error}");
        assert!(error.ends_with(", then use continue"), "{error}");
        assert!(matches!(f.foresee(spec).start, Look::Obstacle(_)));
    };
    refused(&spec, "(elsewhere). No step of the goal");
    spec.may_stray = true;
    assert!(f.prepare(&spec).0.is_ok());
    run_git(&wt, &["switch", "-q", "--detach"]);
    spec.other_branches = vec!["elsewhere".into()];
    refused(&spec, "(detached). To go on, see whether");
}

#[test]
fn worktree_on_another_branch_of_the_goal() {
    let f = fixture();
    let mut spec = f.spec("a");
    f.prepare(&spec).0.unwrap();
    let wt = f.root.join("a");
    let on = || run_git(&wt, &["branch", "--show-current"]);
    spec.other_branches = vec!["part".into()];
    run_git(&wt, &["switch", "-q", "-c", "part"]);

    // Where it may be, it stays, and looking changes nothing.
    spec.may_stray = true;
    f.prepare(&spec).0.unwrap();
    spec.may_stray = false;
    assert!(matches!(f.foresee(&spec).start, Look::Fine(_)));
    assert_eq!(on(), "part");

    // Settings do not hide what is not committed.
    run_git(&wt, &["config", "status.showUntrackedFiles", "no"]);
    write(&wt.join("draft"), "");
    let error = f.prepare(&spec).0.unwrap_err();
    assert!(error.contains("with uncommitted changes: 1"), "{error}");
    fs::remove_file(wt.join("draft")).unwrap();

    // An ignored file that the branch of the goal has too. git would overwrite it without a word.
    run_git(&wt, &["switch", "-q", "pefleet/a"]);
    commit_text(&wt, "notes", "committed");
    run_git(&wt, &["switch", "-q", "part"]);
    commit_text(&wt, ".gitignore", "notes\n");
    write(&wt.join("notes"), "mine");
    let error = f.prepare(&spec).0.unwrap_err();
    assert!(error.starts_with("cannot switch the worktree"), "{error}");
    assert!(error.contains("overwritten by checkout: notes "), "{error}");
    assert!(error.ends_with("then use continue"), "{error}");
    assert_eq!(
        (on().as_str(), read(&wt.join("notes")).as_str()),
        ("part", "mine")
    );
    fs::remove_file(wt.join("notes")).unwrap();

    // Somebody looks at the branch of the goal in the meantime.
    run_git(&f.repo, &["switch", "-q", "pefleet/a"]);
    let error = f.prepare(&spec).0.unwrap_err();
    assert!(error.contains("pefleet/a is in use in"), "{error}");
    assert!(matches!(f.foresee(&spec).start, Look::Obstacle(_)));
    run_git(&f.repo, &["switch", "-q", "main"]);

    // A hook that fails after the switch does not undo it.
    script(
        &f.repo.join(".git/hooks/post-checkout"),
        "#!/bin/sh\nexit 1\n",
    );
    let (prepared, facts) = f.prepare(&spec);
    assert!(!prepared.unwrap().worktree.unwrap().fresh);
    assert_eq!(on(), "pefleet/a");
    let text = format!(
        "reusing the existing worktree {}, switched back from part to pefleet/a",
        wt.display()
    );
    assert_eq!(facts[0], info(&text));
}

#[test]
fn places_that_cannot_be_used() {
    let mut f = fixture();
    write(&f.root.join("a"), "");
    let text = "something else is in the place of the worktree";
    let wt = f.root.join("a");
    assert_eq!(
        f.prepare(&f.spec("a")).0,
        Err(format!("{text}: {}", wt.display()))
    );

    f.worktrees.root = Some(wt.join("below-a-file"));
    let text = "cannot create the directory for worktrees";
    let error = f.prepare(&f.spec("b")).0.unwrap_err();
    assert!(error.starts_with(text), "{error}");

    let mut spec = f.spec("c");
    spec.cwd = f.t.to_path_buf();
    let error = f.prepare(&spec).0.unwrap_err();
    assert!(error.starts_with("not a git repository: "), "{error}");
}

#[test]
fn branch_without_its_worktree_goes_on() {
    let f = fixture();
    let head = f.head();
    let tip = f.branch("pefleet/a", "work.txt", "work");
    let mut spec = f.spec("a");
    let (prepared, facts) = f.prepare(&spec);
    prepared.unwrap();
    let wt = f.root.join("a");
    assert_eq!(f.ask(&wt).commit("HEAD"), Some(tip));
    let text = format!(
        "created the worktree {} from the existing branch pefleet/a",
        wt.display()
    );
    assert_eq!(facts, [info(&text), base(&head, None), target("main")]);

    // A commit that is already known stays
    f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap();
    spec.base_known = true;
    assert_eq!(f.prepare(&spec).1, [info(&text), target("main")]);
}

#[test]
fn another_worktree_with_the_branch_is_described() {
    let f = fixture();
    // A name that the shell would take apart
    let other = f.t.join("of another tool");
    let path = other.to_str().unwrap();
    run_git(&f.repo, &["worktree", "add", "-q", "-b", "mine", path]);
    let mut spec = f.spec("a");
    spec.branch = "mine".into();
    #[track_caller]
    fn says(f: &Fixture, spec: &WorkspaceSpec, parts: &[&str]) {
        let error = f.prepare(spec).0.unwrap_err();
        assert!(error.starts_with("cannot create the worktree: "), "{error}");
        for part in parts {
            assert!(error.contains(part), "{part}: {error}");
        }
    }
    let remove = format!("`git worktree remove '{path}'`");
    let unlock = format!("`git worktree unlock '{path}'` and {remove}");
    let free = format!("`git -C '{path}' switch --detach`");
    let nothing = "no uncommitted changes. It has no commits that are nowhere else";
    says(
        &f,
        &spec,
        &[path, nothing, "If nobody works there", &remove],
    );

    run_git(&f.repo, &["worktree", "lock", path]);
    says(&f, &spec, &[nothing, "It is locked", &unlock]);
    run_git(&f.repo, &["worktree", "unlock", path]);

    // What git was told not to show is found too.
    let name = run_git(&other, &["ls-files"]);
    let name = name.lines().next().unwrap();
    run_git(&other, &["update-index", "--assume-unchanged", name]);
    says(
        &f,
        &spec,
        &["Do not just remove it: git was told not to", &free],
    );
    run_git(&other, &["update-index", "--no-assume-unchanged", name]);

    let first = commit(&other, "one.txt");
    commit(&other, "two.txt");
    says(
        &f,
        &spec,
        &["2 commits that are nowhere else, which stay on this branch"],
    );
    run_git(&f.repo, &["tag", "kept", &first]);
    says(&f, &spec, &["1 commit that is nowhere else, which stays"]);
    write(&other.join("draft"), "");
    says(
        &f,
        &spec,
        &["has 1 uncommitted", "commit or delete these files"],
    );
    fs::remove_file(other.join("draft")).unwrap();

    // git does not list the branch in the middle of a rebase.
    let stop = [
        "-c",
        "sequence.editor=true",
        "rebase",
        "-q",
        "--exec",
        "false",
        "HEAD~1",
    ];
    let mut rebase = std::process::Command::new("git");
    rebase.arg("-C").arg(&other).args(stop);
    assert!(!rebase.output().unwrap().status.success());
    says(&f, &spec, &[nothing, "in the middle of something", &remove]);
    run_git(&other, &["rebase", "--abort"]);

    fs::remove_dir_all(&other).unwrap();
    says(
        &f,
        &spec,
        &["is gone. It has 1 commit", &format!("use {remove}")],
    );
    run_git(&f.repo, &["worktree", "remove", path]);
    f.prepare(&spec).0.unwrap();

    // Nobody can remove the main checkout.
    spec = f.spec("b");
    spec.branch = "main".into();
    says(&f, &spec, &["This checkout has to stay, so switch"]);
    let error = f.prepare(&spec).0.unwrap_err();
    assert!(!error.contains("worktree remove"), "{error}");
}

/// What a lock or a rebase must not hide, and advice that git would refuse
#[test]
fn nobody_is_told_to_remove_a_worktree_that_holds_more() {
    let f = fixture();
    let other = f.t.join("other");
    let path = other.to_str().unwrap();
    run_git(&f.repo, &["worktree", "add", "-q", "-b", "mine", path]);
    let mut spec = f.spec("a");
    spec.branch = "mine".into();
    let said = |spec: &WorkspaceSpec| f.prepare(spec).0.unwrap_err();

    write(&f.repo.join(".git/info/exclude"), "inner\n");
    let inner = other.join("inner");
    let inner = inner.to_str().unwrap();
    run_git(&f.repo, &["worktree", "add", "-q", "-b", "inner", inner]);
    run_git(&f.repo, &["worktree", "lock", path]);
    let error = said(&spec);
    for part in [
        "It is locked",
        "there is another worktree inside",
        "Or set another `branch`",
    ] {
        assert!(error.contains(part), "{part}: {error}");
    }
    assert!(!error.contains("worktree remove"), "{error}");

    // A new branch would not do for work that was taken over.
    spec.adopted = true;
    assert!(!said(&spec).contains("another `branch`"));
    spec.adopted = false;

    // The advice works.
    run_git(&other, &["switch", "-q", "--detach"]);
    f.prepare(&spec).0.unwrap();

    for name in ["one.txt", "two.txt", "three.txt"] {
        commit(&f.repo, name);
    }
    run_git(&f.repo, &["bisect", "start", "HEAD", "HEAD~3"]);
    spec = f.spec("b");
    spec.branch = "main".into();
    let error = said(&spec);
    assert!(error.contains("end the rebase or bisect there"), "{error}");
}

/// The holder can be on a disk that hangs. That is no reason to say less about the goal.
#[test]
fn another_worktree_that_does_not_answer_is_still_named() {
    let mut f = fixture();
    let other = f.t.join("other");
    let path = other.to_str().unwrap();
    run_git(&f.repo, &["worktree", "add", "-q", "-b", "pefleet/a", path]);
    let slow = f.t.join("slow-git");
    let text = format!("#!/bin/sh\n[ \"$2\" = '{path}' ] && exec sleep 30\nexec git \"$@\"");
    script(&slow, &text);
    f.worktrees.git.path = slow.into();
    f.worktrees.limit = Duration::from_secs(2);
    let error = f.prepare(&f.spec("a")).0.unwrap_err();
    for part in [
        path,
        "git does not say whether that worktree",
        "Look at what is there",
    ] {
        assert!(error.contains(part), "{part}: {error}");
    }
}

#[test]
fn adopted_branch_is_never_created() {
    let f = fixture();
    let mut spec = f.spec("a");
    spec.adopted = true;
    let text = "the branch pefleet/a was taken over, but it does not exist any more";
    assert_eq!(f.prepare(&spec), (Err(text.into()), vec![]));
}

#[test]
fn base_of_a_goal() {
    let mut f = fixture();
    let one = f.branch("pefleet/one", "one.txt", "one");
    let later = {
        run_git(&f.repo, &["switch", "-q", "pefleet/one"]);
        let sha = commit(&f.repo, "later.txt");
        run_git(&f.repo, &["switch", "-q", "main"]);
        sha
    };
    let two = f.branch("pefleet/two", "two.txt", "two");
    let start = |f: &Fixture, id: &str, spec: WorkspaceSpec| {
        let (prepared, facts) = f.prepare(&spec);
        prepared.unwrap();
        let commit = f.ask(&f.root.join(id)).commit("HEAD").unwrap();
        let Some(Fact::Base {
            commit: told,
            label,
        }) = facts
            .into_iter()
            .find(|fact| matches!(fact, Fact::Base { .. }))
        else {
            panic!("the base was not told");
        };
        assert_eq!(told, commit);
        (commit, label.unwrap())
    };

    // At the step, not at what came later. Goals without a branch do not count.
    let mut spec = f.spec("a");
    let reached = Predecessor {
        branch: "pefleet/one".into(),
        reached: Some(Reached {
            step: "design".into(),
            commit: one.clone(),
        }),
    };
    spec.after = vec![after("pefleet/none"), reached.clone()];
    assert_eq!(start(&f, "a", spec), (one, "pefleet/one@design".into()));

    // The same if it is merged with the result of another one
    let mut spec = f.spec("m");
    spec.after = vec![reached, after("pefleet/two")];
    let (_, label) = start(&f, "m", spec);
    assert_eq!(label, "pefleet/one@design + pefleet/two");
    let wt = f.root.join("m");
    assert!(wt.join("one.txt").exists() && wt.join("two.txt").exists());
    assert!(!wt.join("later.txt").exists());

    // The base of the goal wins
    let mut spec = f.spec("b");
    spec.after = vec![after("pefleet/one")];
    spec.base = Some("pefleet/two".into());
    assert_eq!(start(&f, "b", spec), (two, "pefleet/two".into()));

    // Several are merged in order, each commit once
    let mut spec = f.spec("c");
    spec.after = ["pefleet/one", "pefleet/one", "pefleet/two"]
        .map(after)
        .into();
    let (merged, label) = start(&f, "c", spec.clone());
    assert_eq!(label, "pefleet/one + pefleet/two");
    assert_ne!(merged, later);
    let wt = f.root.join("c");
    assert!(wt.join("later.txt").exists() && wt.join("two.txt").exists());
    let message = run_git(&wt, &["log", "-1", "--format=%s"]);
    assert_eq!(message, "pefleet: merge pefleet/two into the base of c");

    // One that contains the others needs no commit for that.
    run_git(&f.repo, &["branch", "pefleet/both", &merged]);
    let mut stacked = f.spec("s");
    stacked.after = ["pefleet/one", "pefleet/both"].map(after).into();
    let label = "pefleet/one + pefleet/both".into();
    assert_eq!(start(&f, "s", stacked), (merged, label));

    f.worktrees.merge_after = false;
    (spec.id, spec.branch) = ("d".into(), "pefleet/d".into());
    // An empty base is none
    spec.base = Some(String::new());
    assert_eq!(start(&f, "d", spec), (f.head(), "HEAD".into()));

    let mut spec = f.spec("e");
    spec.base = Some("nowhere".into());
    let text = "cannot resolve the starting commit: nowhere";
    assert_eq!(f.prepare(&spec).0, Err(text.into()));
}

#[test]
fn what_a_goal_will_start_from() {
    let mut f = fixture();
    let one = f.branch("pefleet/one", "one.txt", "one");
    f.branch("pefleet/two", "two.txt", "two");
    let base = |base: &str, merging_off| {
        let base = base.into();
        Some(StartsFrom::Base { base, merging_off })
    };
    let from = |f: &Fixture, spec: &WorkspaceSpec| f.foresee(spec).from;

    let mut spec = f.spec("a");
    assert_eq!(from(&f, &spec), base("main", false));

    // Those that are there, also two with the same commit. One can have only its commit left.
    let reached = Predecessor {
        branch: "pefleet/gone".into(),
        reached: Some(Reached {
            step: "design".into(),
            commit: one,
        }),
    };
    spec.after = vec![after("pefleet/one"), after("pefleet/none"), reached];
    assert_eq!(from(&f, &spec), Some(StartsFrom::Results(vec![0, 2])));
    spec.after = vec![after("pefleet/none")];
    assert_eq!(from(&f, &spec), base("main", false));

    spec.after = vec![after("pefleet/one"), after("pefleet/two")];
    f.worktrees.merge_after = false;
    assert_eq!(from(&f, &spec), base("main", true));
    spec.after.pop();
    assert_eq!(from(&f, &spec), Some(StartsFrom::Results(vec![0])));
    spec.base = Some("pefleet/two".into());
    assert_eq!(from(&f, &spec), base("pefleet/two", false));
    spec.base = Some("nowhere".into());
    assert_eq!(from(&f, &spec), None);

    // The branch is there, then its worktree as well
    let spec = f.spec("one");
    assert_eq!(from(&f, &spec), Some(StartsFrom::Own));
    f.prepare(&spec).0.unwrap();
    assert_eq!(from(&f, &spec), Some(StartsFrom::Own));
    write(&f.root.join("b/file"), "in the way");
    assert_eq!(from(&f, &f.spec("b")), None);
    assert_eq!(
        PlainDirectory.foresee(&f.spec("a"), &f.probe(60)).from,
        None
    );
}

#[test]
fn conflict_leaves_nothing_behind() {
    let f = fixture();
    f.branch("pefleet/one", "same.txt", "one");
    f.branch("pefleet/two", "same.txt", "two");
    let mut spec = f.spec("a");
    spec.after = ["pefleet/one", "pefleet/two"].map(after).into();
    let text = "cannot combine the starting point: merging pefleet/two into pefleet/one failed \
                (conflicts: same.txtsame.txt ). Prepare a merged branch and set it as base";
    assert_eq!(f.prepare(&spec), (Err(text.into()), vec![]));
    assert!(!f.root.join("a").exists());
    assert!(!f.ask(&f.repo).has_branch("pefleet/a"));
}

#[test]
fn remote_branch_is_fetched_first() {
    let f = fixture();
    let remote = f.t.join("remote");
    let (from, to) = (f.repo.to_str().unwrap(), remote.to_str().unwrap());
    run_git(&f.t, &["clone", "-q", from, to]);
    run_git(&f.repo, &["remote", "add", "origin", to]);
    run_git(&f.repo, &["fetch", "-q", "origin"]);
    let known = f.head();
    let new = commit(&remote, "new.txt");

    let mut spec = f.spec("a");
    spec.base = Some("origin/main".into());
    let (_, facts) = f.prepare(&spec);
    assert_eq!(facts[0], base(&new, Some("origin/main")));
    assert_eq!(facts[2], target("main"));

    // Without the remote, the last known commit has to do
    fs::rename(&remote, f.t.join("gone")).unwrap();
    (spec.id, spec.branch) = ("b".into(), "pefleet/b".into());
    let (_, facts) = f.prepare(&spec);
    let log = read(&f.t.join("fetch.log"));
    let why = log.lines().find(|line| line.contains("fatal")).unwrap();
    let text = format!("cannot fetch origin/main, using the last known commit ({why})");
    assert_eq!(facts[..2], [warn(&text), base(&new, Some("origin/main"))]);
    assert_ne!(new, known);
}

#[test]
fn remote_that_does_not_answer_can_be_given_up() {
    let mut f = fixture();
    run_git(&f.repo, &["remote", "add", "origin", "ext::sleep 60"]);
    run_git(&f.repo, &["update-ref", "refs/remotes/origin/main", "main"]);
    let allow = ("GIT_ALLOW_PROTOCOL".into(), Some("ext".into()));
    f.worktrees.git.env.push(allow);
    let mut spec = f.spec("a");
    spec.base = Some("origin/main".into());
    let warned = |facts: &[Fact]| {
        let text = "cannot fetch origin/main, using the last known commit";
        matches!(&facts[0], Fact::Log(Level::Warn, line) if line.starts_with(text))
    };
    let started = Instant::now();
    f.worktrees.fetch_limit = Duration::from_millis(300);
    let (prepared, facts) = f.prepare(&spec);
    assert!(prepared.is_ok() && warned(&facts), "{facts:?}");

    f.worktrees.fetch_limit = Duration::from_secs(60);
    f.worktrees.stop = Some(&STOP);
    (spec.id, spec.branch) = ("b".into(), "pefleet/b".into());
    let (prepared, facts) = f.prepare(&spec);
    assert_eq!(prepared.unwrap_err(), "stopped while fetching origin/main");
    assert!(facts.is_empty(), "{facts:?}");
    // The same for a branch that is there already. The next launch must not take a worktree that is half
    // prepared for one that is in use.
    run_git(&f.repo, &["branch", "pefleet/b"]);
    let (prepared, facts) = f.prepare(&spec);
    assert!(prepared.is_err() && facts.is_empty(), "{facts:?}");
    assert!(!run_git(&f.repo, &["worktree", "list"]).contains("pefleet/b"));
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn untracked_files_are_copied_if_git_ignores_them() {
    let mut f = fixture();
    commit_text(&f.repo, ".gitignore", "*.local\ndeps/\nsub/keep.txt\n");
    write(&f.repo.join("sub/env.local"), "env");
    write(&f.repo.join("deps/lib/x"), "x");
    write(&f.repo.join("seen"), "");
    f.worktrees.copy = "deps/:sub/env.local:/etc/hosts:sub/../../x".into();
    let mut spec = f.spec("a");
    // The paths start at the top of the repository all the same.
    spec.cwd = f.repo.join("sub");
    spec.copy = [
        "deps",
        ".git/config",
        "missing.local",
        "seen",
        "sub/keep.txt",
    ]
    .map(String::from)
    .into();
    let (prepared, facts) = f.prepare(&spec);
    prepared.unwrap();

    let skipped = [
        ("/etc/hosts", "points outside the repository"),
        ("sub/../../x", "points outside the repository"),
        (".git/config", "belongs to git"),
        ("missing.local", "not in the original checkout"),
        ("seen", "not ignored by git (it could get committed)"),
        // Tracked, so git does not ignore it whatever .gitignore says
        (
            "sub/keep.txt",
            "not ignored by git (it could get committed)",
        ),
    ];
    let mut expected: Vec<Fact> = skipped
        .iter()
        .map(|(path, why)| warn(&format!("untracked file not copied: {path} ({why})")))
        .collect();
    expected.push(Fact::Copied {
        paths: vec!["deps".into(), "sub/env.local".into()],
        skipped: skipped.map(|(path, why)| (path.into(), why.into())).into(),
    });
    expected.push(info(
        "copied untracked files into the worktree: deps, sub/env.local",
    ));
    assert_eq!(facts[3..], expected);
    let wt = f.root.join("a");
    assert_eq!(read(&wt.join("deps/lib/x")), "x");
    assert_eq!(read(&wt.join("sub/env.local")), "env");
}

impl Fixture {
    /// What these patterns name in the repository, separated by blanks
    fn named(&self, patterns: &str) -> String {
        let file = self.t.join("patterns");
        write(&file, patterns);
        let names = include::to_copy(self.ask(&self.repo), &file, &self.repo.join(".home"));
        let names = names.unwrap().into_iter();
        let names: Vec<String> = names.map(|name| name.display().to_string()).collect();
        names.join(" ")
    }

    fn include(&mut self, patterns: &str) {
        let file = self.t.join("patterns");
        write(&file, patterns);
        self.worktrees.include = Some(Include {
            patterns: file,
            repo: self.repo.join(".git"),
            never: self.repo.join(".home"),
        });
    }
}

/// Git does the matching. This is about what it is asked, and what is made of its answers.
#[test]
fn patterns_name_ignored_files() {
    let f = fixture();
    let ignored = ".env*\n*.gen\nlink\n.home/\nnode_modules/\ncache/\nconfig/secrets/\nforced/\n.claude/\nbr*/\n";
    write(&f.repo.join(".gitignore"), ignored);
    write(&f.repo.join("forced/tracked"), "");
    run_git(&f.repo, &["add", "-f", ".gitignore", "forced/tracked"]);
    run_git(&f.repo, &["commit", "-q", "-m", "x"]);
    for path in [
        ".env",
        ".env.b",
        "plain",
        // All in `web` is ignored, but for two reasons.
        "web/.env",
        "web/node_modules/x/.env",
        "mixed/.env",
        "mixed/plain",
        "node_modules/x/.env",
        "cache/keep",
        "cache/pkg/x",
        "config/secrets/a.key",
        "config/secrets/b",
        "forced/other",
        "br[a]ck*t/.env",
        ".home/queue.json",
        ".claude/mine.json",
        ".claude/skills/a.md",
    ] {
        write(&f.repo.join(path), "x");
    }
    symlink("cache", f.repo.join("link")).unwrap();
    let nested = f.repo.join(".claude/worktrees/linked");
    run_git(
        &f.repo,
        &["worktree", "add", "-q", &nested.to_string_lossy()],
    );
    repository(&f.repo.join(".claude/other"));
    // Git does not know this one any more.
    write(&f.repo.join(".claude/gone/.git"), "gitdir: /nowhere\n");
    write(&f.repo.join(".claude/gone/deep/.env"), "x");

    for (patterns, expected) in [
        // Ignored directories that no pattern names stay out, also where git names all that is around them.
        (".env", ".env mixed/.env web/.env"),
        ("**/.env", ".env mixed/.env web/.env"),
        ("node_modules/*/.env", "node_modules/x/.env"),
        // Only the pattern that names the directory counts in there.
        (".env\nnode_modules/y", ".env mixed/.env web/.env"),
        ("config/secrets/*.key\nb", "config/secrets/a.key"),
        ("# x\r\n.env*\r\n!.env.b\r\n!mixed/.env", ".env web/.env"),
        ("cache/", "cache/"),
        ("cache/*\n!cache/keep", "cache/pkg/"),
        ("cache/\n!cache/keep", "cache/"),
        ("web", "web/.env web/node_modules/"),
        ("mixed/", "mixed/.env"),
        ("plain\nREADME.txt\nsub/", ""),
        ("forced", "forced/other"),
        ("link", "link"),
        ("link/", ""),
        ("config/secrets/*.key", "config/secrets/a.key"),
        ("config/**/*.key", ""),
        ("br[[]a]ck[*]t", "br[a]ck*t/"),
        ("**/.claude/skills/*.md", ".claude/skills/a.md"),
        // Not the other repositories
        (".claude/", ".claude/mine.json .claude/skills/"),
        (".claude/worktrees/\n.claude/other", ""),
        (".home", ""),
        (".home/*", ""),
        (
            "*",
            ".claude/mine.json .claude/skills/ .env .env.b br[a]ck*t/ cache/ config/secrets/ forced/other link mixed/.env node_modules/ web/.env web/node_modules/",
        ),
    ] {
        assert_eq!(f.named(patterns), expected, "{patterns}");
    }
}

/// The state can be a link, and git lists that as a file.
#[test]
fn a_linked_home_is_not_named() {
    let mut f = fixture();
    // A person can have set how git reads paths.
    let literal = ("GIT_LITERAL_PATHSPECS".into(), Some("1".into()));
    f.git.env.push(literal);
    commit_text(&f.repo, ".gitignore", ".home\nx\n");
    write(&f.t.join("state/queue.json"), "");
    write(&f.repo.join("x"), "");
    symlink(f.t.join("state"), f.repo.join(".home")).unwrap();
    assert_eq!(f.named("*"), "x");
}

const NOT_IGNORED_THERE: &str = "not ignored by git on the branch of the new worktree (it could get committed; \
                                 a line in .git/info/exclude counts for every branch)";

impl Fixture {
    /// What is copied into the worktree of a new goal that starts from this branch, and what is not. Whatever it is,
    /// git must not see any of it.
    fn supplied(
        &self,
        id: &str,
        base: &str,
        copy: &[&str],
    ) -> (Vec<String>, Vec<(String, String)>) {
        let mut spec = self.spec(id);
        spec.base = Some(base.into());
        spec.copy = copy.iter().copied().map(String::from).collect();
        let (prepared, facts) = self.prepare(&spec);
        let dir = prepared.unwrap().dir;
        let seen = run_git(&dir, &["status", "--porcelain", "-uall"]);
        assert_eq!(seen, "", "{facts:?}");
        let copied = facts.into_iter().find_map(|fact| match fact {
            Fact::Copied { paths, skipped } => Some((paths, skipped)),
            _ => None,
        });
        let (paths, skipped) = copied.unwrap();
        for path in &paths {
            assert!(dir.join(path).symlink_metadata().is_ok(), "{path}");
        }
        for (path, _) in &skipped {
            assert!(dir.join(path).symlink_metadata().is_err(), "{path}");
        }
        (paths, skipped)
    }
}

fn because(why: &str, paths: &[&str]) -> Vec<(String, String)> {
    paths
        .iter()
        .map(|path| (path.to_string(), why.into()))
        .collect()
}

/// The rules in the checkout are not those of the branch that the goal starts from.
#[test]
fn what_a_new_worktree_does_not_ignore_stays_out() {
    let mut f = fixture();
    run_git(&f.repo, &["branch", "old"]);
    commit_text(&f.repo, ".gitignore", "*.local\n:x/\nmine/\n.env\n");
    write(&f.repo.join("x.local"), "");
    write(&f.repo.join(":x/y"), "");
    write(&f.repo.join("deep/mine/y"), "");
    write(&f.repo.join(".env"), "");
    f.include("*.local\n:x/\n");
    f.worktrees.copy = ".env".into();
    let all = [":x", "x.local", ".env", "deep/mine"];
    assert_eq!(f.supplied("a", "main", &["deep/mine/"]).0, all);
    let (copied, skipped) = f.supplied("b", "old", &["deep/mine/"]);
    assert!(copied.is_empty(), "{copied:?}");
    assert_eq!(skipped, because(NOT_IGNORED_THERE, &all));
    assert!(
        !f.root.join("b/deep").exists(),
        "nothing is left of the question"
    );
    // What the reason says helps.
    let exclude = f.repo.join(".git/info/exclude");
    write(&exclude, "*.local\n:x/\nmine/\n.env\n");
    assert_eq!(f.supplied("c", "old", &["deep/mine/"]).0, all);
}

/// A rule for what is in a directory is none for the directory, and another one can take some of it back.
#[test]
fn a_directory_is_copied_only_if_it_is_ignored_itself() {
    let mut f = fixture();
    run_git(&f.repo, &["branch", "old"]);
    commit_text(&f.repo, ".gitignore", "cache/\nbuild/\n");
    run_git(&f.repo, &["checkout", "-q", "old"]);
    commit_text(
        &f.repo,
        ".gitignore",
        "cache/*\n!cache/.env\nbuild/*\n!build/.env\n",
    );
    run_git(&f.repo, &["checkout", "-q", "main"]);
    for path in ["cache/.env", "cache/x", "build/.env", "build/x"] {
        write(&f.repo.join(path), "");
    }
    f.include("build/\n");
    let all = ["build", "cache"];
    assert_eq!(f.supplied("a", "main", &["cache"]).0, all);
    let skipped = f.supplied("b", "old", &["cache"]).1;
    assert_eq!(skipped, because(NOT_IGNORED_THERE, &all));
}

/// Git reads such a file where it is copied to, also if it does not track it.
#[test]
fn copied_rules_take_nothing_back() {
    let f = fixture();
    run_git(&f.repo, &["branch", "old"]);
    commit_text(&f.repo, ".gitignore", "cache/\nrules/\n");
    run_git(&f.repo, &["checkout", "-q", "old"]);
    commit_text(&f.repo, ".gitignore", "cache/*\nrules/*\n");
    run_git(&f.repo, &["checkout", "-q", "main"]);
    write(&f.repo.join("cache/.gitignore"), "!.env\n");
    write(&f.repo.join("cache/.env"), "");
    write(&f.repo.join("rules/.gitignore"), "more\n");
    let wishes = ["cache/.gitignore", "cache/.env", "rules/.gitignore"];
    let (copied, skipped) = f.supplied("a", "old", &wishes);
    assert_eq!(copied, wishes[1..]);
    let why = "has rules with `!` (git could stop ignoring other copied files)";
    assert_eq!(skipped, because(why, &wishes[..1]));
    // Git does not read it in a directory that is ignored itself.
    assert_eq!(f.supplied("b", "main", &wishes).0, wishes);
}

/// The branch can have another repository where the checkout has a directory.
#[test]
fn a_path_that_git_cannot_judge_stops_no_other() {
    let f = fixture();
    run_git(&f.repo, &["branch", "old"]);
    commit_text(&f.repo, ".gitignore", "*.local\n");
    run_git(&f.repo, &["checkout", "-q", "old"]);
    commit_text(&f.repo, ".gitignore", "*.local\n");
    let module = format!("160000,{},lib", f.head());
    run_git(&f.repo, &["update-index", "--add", "--cacheinfo", &module]);
    run_git(&f.repo, &["commit", "-q", "-m", "module"]);
    run_git(&f.repo, &["checkout", "-q", "main"]);
    write(&f.repo.join("lib/x.local"), "");
    write(&f.repo.join("z.local"), "");
    let (copied, skipped) = f.supplied("a", "old", &["lib/x.local", "z.local"]);
    assert_eq!(copied, ["z.local"]);
    let why = "git cannot tell whether the new worktree ignores it";
    assert_eq!(skipped, because(why, &["lib/x.local"]));
}

/// The same name can be written with a letter and its accent as one character or as two. Git on macOS makes one of it.
#[cfg(target_os = "macos")]
#[test]
fn accents_are_compared_as_git_status_does() {
    let f = fixture();
    let (one, two) = ("caf\u{e9}.env", "cafe\u{301}.env");
    run_git(&f.repo, &["branch", "old"]);
    commit_text(&f.repo, ".gitignore", one);
    run_git(&f.repo, &["checkout", "-q", "old"]);
    commit_text(&f.repo, ".gitignore", two);
    run_git(&f.repo, &["checkout", "-q", "main"]);
    write(&f.repo.join(two), "");
    assert_eq!(f.supplied("a", "main", &[two]).0, [two]);
    let skipped = f.supplied("b", "old", &[two]).1;
    assert_eq!(skipped, because(NOT_IGNORED_THERE, &[two]));
}

/// The branch can have a link where the checkout has a directory. It can lead out of the worktree.
#[test]
fn nothing_is_copied_through_a_link() {
    let f = fixture();
    run_git(&f.repo, &["branch", "old"]);
    commit_text(&f.repo, ".gitignore", "*.local\n");
    run_git(&f.repo, &["checkout", "-q", "old"]);
    let outside = f.t.join("outside");
    fs::create_dir(&outside).unwrap();
    symlink(&outside, f.repo.join("config")).unwrap();
    write(&f.repo.join(".gitignore"), "*.local\n");
    run_git(&f.repo, &["add", "config", ".gitignore"]);
    run_git(&f.repo, &["commit", "-q", "-m", "link"]);
    run_git(&f.repo, &["checkout", "-q", "main"]);
    write(&f.repo.join("config/x.local"), "");
    write(&f.repo.join("config/dir.local/y"), "");
    write(&f.repo.join("z.local"), "");
    let wishes = ["config/x.local", "config/dir.local", "z.local"];
    let mut spec = f.spec("a");
    spec.base = Some("old".into());
    spec.copy = wishes.map(String::from).into();
    let (prepared, facts) = f.prepare(&spec);
    prepared.unwrap();
    let copied = Fact::Copied {
        paths: vec!["z.local".into()],
        skipped: because("behind a link in the worktree", &wishes[..2]),
    };
    assert!(facts.contains(&copied), "{facts:?}");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

/// There is a limit to what git is told about, and that must not change the answer.
#[test]
fn many_ignored_directories_stay_out() {
    let f = fixture();
    commit_text(&f.repo, ".gitignore", "out/\n.env\n");
    for n in 0..1005 {
        write(&f.repo.join(format!("p/{n}/out/.env")), "");
    }
    write(&f.repo.join("p/7/.env"), "");
    assert_eq!(f.named("**/.env"), "p/7/.env");
}

#[test]
fn what_patterns_name_is_copied_with_what_a_person_lists() {
    let mut f = fixture();
    commit_text(&f.repo, ".gitignore", "*.local\ncache/\n.home/\nlink\n");
    write(&f.repo.join("a b.local"), "blank");
    write(&f.repo.join("cache/pkg/x"), "x");
    write(&f.repo.join("cache/y"), "y");
    write(&f.repo.join("deep/one.local"), "1");
    symlink("cache", f.repo.join("link")).unwrap();
    // A part of it is named by a pattern, all of it by the person, and the other way round for `deep`.
    f.include("*.local\ncache/pkg/\nlink\n");
    f.worktrees.copy = "cache:a b.local:deep".into();
    let mut spec = f.spec("a");
    spec.copy = vec!["deep/one.local".into()];
    let (prepared, facts) = f.prepare(&spec);
    prepared.unwrap();
    let why = "not ignored by git (it could get committed)";
    let list = ["a b.local", "deep/one.local", "link", "cache"];
    assert_eq!(
        facts[3..],
        [
            warn(&format!("untracked file not copied: deep ({why})")),
            Fact::Copied {
                paths: list.map(String::from).into(),
                skipped: vec![("deep".into(), why.into())],
            },
            info(&format!(
                "copied untracked files into the worktree: {}",
                list.join(", ")
            )),
        ]
    );
    let wt = f.root.join("a");
    let changed = |dir: &Path| {
        dir.join("a b.local")
            .metadata()
            .unwrap()
            .modified()
            .unwrap()
    };
    assert_eq!(changed(&wt), changed(&f.repo));
    assert_eq!(read(&wt.join("a b.local")), "blank");
    assert_eq!(read(&wt.join("cache/pkg/x")), "x");
    assert_eq!(read(&wt.join("cache/y")), "y");
    assert_eq!(
        fs::read_link(wt.join("link")).unwrap(),
        Path::new("cache"),
        "a link stays one"
    );
}

#[test]
fn patterns_are_for_one_repository() {
    let mut f = fixture();
    let other = f.t.join("other");
    repository(&other);
    for repo in [&f.repo, &other] {
        commit_text(repo, ".gitignore", "*.local\n");
        write(&repo.join("x.local"), "x");
    }
    f.include("*.local\n");
    let mut spec = f.spec("a");
    spec.cwd = other;
    let (prepared, facts) = f.prepare(&spec);
    let dir = prepared.unwrap().dir;
    assert!(!dir.join("x.local").exists(), "{facts:?}");
    assert!(!facts.iter().any(|fact| matches!(fact, Fact::Copied { .. })));
    // From inside another worktree of the same one, it is still the same.
    let linked = f.t.join("linked");
    run_git(
        &f.repo,
        &["worktree", "add", "-q", &linked.to_string_lossy()],
    );
    write(&linked.join("y.local"), "y");
    spec.cwd = linked;
    spec.id = "b".into();
    let (prepared, _) = f.prepare(&spec);
    assert!(prepared.unwrap().dir.join("y.local").exists());
}

/// The queue is written often, so it must not get a list of thousands of files.
#[test]
fn a_long_list_is_cut() {
    let mut f = fixture();
    commit_text(&f.repo, ".gitignore", "*.o\nmine\n");
    for n in 100..205 {
        write(&f.repo.join(format!("{n}.o")), "");
    }
    write(&f.repo.join("mine"), "");
    f.include("*.o\n");
    f.worktrees.copy = "mine".into();
    let (prepared, facts) = f.prepare(&f.spec("a"));
    let dir = prepared.unwrap().dir;
    assert!(dir.join("204.o").exists());
    let Fact::Copied { paths, .. } = &facts[3] else {
        panic!("{facts:?}");
    };
    assert_eq!(
        (paths.len(), &*paths[99], &*paths[100]),
        (101, "199.o", "mine")
    );
    let Fact::Log(_, text) = &facts[4] else {
        panic!("{facts:?}");
    };
    assert!(text.ends_with("199.o, mine and 5 more"), "{text}");
}

#[test]
fn patterns_that_cannot_be_read_stop_nothing() {
    let mut f = fixture();
    commit_text(&f.repo, ".gitignore", "*.local\n");
    write(&f.repo.join("x.local"), "x");
    f.include("*\n");
    fs::remove_file(f.t.join("patterns")).unwrap();
    f.worktrees.copy = "x.local".into();
    let (prepared, facts) = f.prepare(&f.spec("a"));
    assert!(prepared.unwrap().dir.join("x.local").exists());
    let Fact::Log(Level::Warn, text) = &facts[3] else {
        panic!("{facts:?}");
    };
    assert!(text.starts_with("cannot tell which files match "), "{text}");
}

#[test]
fn base_is_told_even_if_the_directory_is_missing() {
    let f = fixture();
    let new = f.repo.join("new");
    fs::create_dir(&new).unwrap();
    let mut spec = f.spec("a");
    spec.cwd = new;
    let (prepared, facts) = f.prepare(&spec);
    let text = "the working directory does not exist in the worktree: new";
    assert_eq!(prepared, Err(text.into()));
    assert_eq!(facts[0], base(&f.head(), Some("HEAD")));
}

#[test]
fn removing_keeps_what_is_not_committed() {
    let f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    write(&wt.join("draft"), "");
    let inspection = |branch: Option<&str>, uncommitted| {
        let branch = branch.map(String::from);
        Some(Inspection {
            branch,
            uncommitted,
        })
    };
    let found = f.worktrees.inspect(&wt);
    assert_eq!(found, Ok(inspection(Some("pefleet/a"), 1)));
    let error = f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap_err();
    assert!(error.contains("untracked files"), "{error}");
    assert!(wt.join("draft").exists());
    fs::remove_file(wt.join("draft")).unwrap();
    run_git(&wt, &["switch", "-q", "--detach"]);
    assert_eq!(f.worktrees.inspect(&wt), Ok(inspection(None, 0)));
    f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap();
    assert!(!wt.exists() && f.ask(&f.repo).has_branch("pefleet/a"));
}

#[test]
fn removing_keeps_commits_that_nothing_else_contains() {
    let f = fixture();
    let wt = f.root.join("a");
    let detached = || {
        f.prepare(&f.spec("a")).0.unwrap();
        run_git(&wt, &["switch", "-q", "--detach"]);
        commit(&wt, "new.txt")
    };
    let remove = || f.worktrees.remove(&f.repo, &wt, &Marks::new());

    // Also if the directory is gone: git still knows the commit then, and would forget it.
    let tip = detached();
    for _ in 0..2 {
        let error = remove().unwrap_err();
        assert!(error.contains(&tip[..7]), "{error}");
        let _ = fs::remove_dir_all(&wt);
    }
    run_git(&f.repo, &["tag", "kept", &tip]);
    remove().unwrap();
    assert_eq!(f.ask(&f.repo).worktrees().len(), 1);

    let pushed = detached();
    run_git(&wt, &["commit", "-q", "--allow-empty", "-m", "on top"]);
    assert!(remove().is_err());
    run_git(&f.repo, &["update-ref", "refs/remotes/origin/a", &pushed]);
    assert!(remove().is_err() && wt.exists(), "only its parent is there");
    run_git(&wt, &["update-ref", "refs/remotes/origin/a", "HEAD"]);
    remove().unwrap();
    assert!(!wt.exists());
}

#[test]
fn worktree_that_is_gone_counts_as_removed() {
    let f = fixture();
    let wt = f.root.join("a");
    f.prepare(&f.spec("a")).0.unwrap();
    f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap();
    f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap();

    // Without an answer of git, nobody knows.
    let error = f
        .worktrees
        .remove(&f.t.join("elsewhere"), &wt, &Marks::new())
        .unwrap_err();
    assert!(error.contains("elsewhere"), "{error}");
    // Something else is there now.
    write(&wt.join("draft"), "");
    assert!(f.worktrees.remove(&f.repo, &wt, &Marks::new()).is_err());
    assert!(wt.join("draft").exists());
}

#[test]
fn nothing_is_removed_if_git_does_not_list_the_worktrees() {
    let mut f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    let mute = r#"#!/bin/sh
case "$*" in *"worktree list"*) exit 1 ;; esac
exec git "$@""#;
    f.worktrees.git.path = script(&f.t.join("mute-git"), mute).path;
    assert!(f.worktrees.remove(&f.repo, &wt, &Marks::new()).is_err() && wt.exists());
}

#[test]
fn questions_about_a_repository() {
    let f = fixture();
    let first = f.head();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    let tip = commit_text(&wt, "README.txt", "from a");
    let sub = wt.join("sub");
    let (main, linked) = (f.ask(&f.repo), f.ask(&sub));

    assert_eq!(linked.toplevel(), Some(wt.clone()));
    let found = linked.toplevel_and_prefix();
    assert_eq!(found, Some((wt.clone(), "sub".into())));
    let odd = f.repo.join("a\nb");
    fs::create_dir(&odd).unwrap();
    let found = f.ask(&odd).toplevel_and_prefix();
    assert_eq!(found, Some((f.repo.clone(), "a\nb".into())));
    let found = main.toplevel_and_prefix();
    assert_eq!(found, Some((f.repo.clone(), "".into())));
    assert_eq!(linked.main_checkout(), Some(f.repo.clone()));
    let listed = |path: &Path, branch: Option<&str>| Listed {
        locked: false,
        path: path.into(),
        branch: branch.map(Into::into),
        head: Some(run_git(path, &["rev-parse", "HEAD"])),
    };
    let both = [
        listed(&f.repo, Some("main")),
        listed(&wt, Some("pefleet/a")),
    ];
    assert_eq!(linked.worktrees(), both);
    assert!(main.has_branch("pefleet/a"));
    assert!(!main.has_branch("pefleet/A") && !main.has_branch("pefleet"));
    assert_eq!(main.branch_tip("pefleet/a"), Some(tip.clone()));
    assert_eq!(main.merge_base("main", &tip), Some(first.clone()));
    assert!(main.is_ancestor(&first, &tip) && !main.is_ancestor(&tip, &first));
    assert_eq!(main.target_from("pefleet/a"), Some("pefleet/a".into()));
    assert_eq!(main.target_from(&tip), None);
    assert!(main.is_inside_work_tree());
    assert!(!f.ask(&f.repo.join(".git")).is_inside_work_tree());
    assert_eq!(f.ask(&f.t).main_checkout(), None);
    assert_eq!(f.ask(&f.t).toplevel_and_prefix(), None);

    // git does not list the branch during a rebase
    assert_eq!(main.rebasing(), Some(vec![]));
    commit_text(&f.repo, "README.txt", "from main");
    let rebase = ["-C", wt.to_str().unwrap(), "rebase", "main"];
    assert!(!f.git.succeeds(&rebase), "it has a conflict");
    assert_eq!(main.worktrees()[1], listed(&wt, None));
    assert_eq!(main.rebasing(), Some(vec!["pefleet/a".into()]));
    assert_eq!(linked.rebasing(), Some(vec!["pefleet/a".into()]));
}

#[test]
fn plain_directory_is_used_as_it_is() {
    let f = fixture();
    let spec = f.spec("a");
    let prepared = PlainDirectory.prepare(&spec, &mut |_| panic!("nothing to tell"));
    let (dir, worktree) = (f.repo.clone(), None);
    assert_eq!(prepared, Ok(Prepared { dir, worktree }));
    assert_eq!(PlainDirectory.inspect(&f.repo), Ok(None));
    PlainDirectory
        .remove(&f.repo, &f.repo, &Marks::new())
        .unwrap();
    assert!(f.repo.exists());
}

// --- What a removal must not lose although git would ---

/// What else git can say about a worktree is no change.
#[test]
fn only_changes_are_counted_and_the_branch_has_its_own_name() {
    let f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    run_git(&f.repo, &["tag", "pefleet/a"]);
    run_git(&f.repo, &["config", "status.showStash", "true"]);
    run_git(&f.repo, &["branch", "-q", "-u", "main", "pefleet/a"]);
    write(&wt.join("README.txt"), "stashed");
    run_git(&wt, &["stash", "-q"]);
    run_git(&wt, &["mv", "README.txt", "# branch.head x"]);
    write(&wt.join("# draft"), "");
    let found = f.worktrees.inspect(&wt).unwrap().unwrap();
    assert_eq!(found.branch.as_deref(), Some("pefleet/a"));
    assert_eq!(found.uncommitted, 2);
}

#[test]
fn removing_keeps_files_that_a_setting_hides() {
    let f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    run_git(&f.repo, &["config", "status.showUntrackedFiles", "no"]);
    write(&wt.join("draft"), "");
    let error = f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap_err();
    let expected = format!("uncommitted or untracked files in {}", wt.display());
    assert_eq!(error, expected);
    assert!(wt.join("draft").exists());
}

#[test]
fn removing_does_not_begin_if_git_does_not_answer() {
    if Silence::run_elsewhere() {
        return;
    }
    let mut f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    f.worktrees.limit = Duration::from_millis(300);
    let silence = Silence::new(&f.repo);
    let error = f
        .worktrees
        .removable(&f.repo, &wt, &Marks::new())
        .unwrap_err();
    assert!(error.contains("git does not list the worktrees"), "{error}");
    silence.end();
    f.worktrees.limit = Duration::from_secs(60);
    assert_eq!(f.worktrees.removable(&f.repo, &wt, &Marks::new()), Ok(()));
}

#[test]
fn removing_keeps_changes_that_git_was_told_to_ignore() {
    for option in ["--skip-worktree", "--assume-unchanged"] {
        let f = fixture();
        f.prepare(&f.spec("a")).0.unwrap();
        let wt = f.root.join("a");
        run_git(&wt, &["update-index", option, "README.txt"]);
        write(&wt.join("README.txt"), "my own");
        let found = f.worktrees.inspect(&wt).unwrap().unwrap();
        assert_eq!(found.uncommitted, 0);
        let error = f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap_err();
        assert!(error.contains("README.txt (skip-worktree"), "{error}");
        assert_eq!(read(&wt.join("README.txt")), "my own");
    }
}

#[test]
fn removing_works_with_files_that_are_left_out() {
    let f = fixture();
    commit(&f.repo, "big.txt");
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    let sparse = ["sparse-checkout", "set", "--no-cone", "/README.txt"];
    run_git(&wt, &sparse);
    assert!(!wt.join("big.txt").exists());
    f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap();
    assert!(!wt.exists());
}

#[test]
fn removing_keeps_another_worktree_inside() {
    let f = fixture();
    commit_text(&f.repo, ".gitignore", "inner\n");
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    run_git(&wt, &["worktree", "add", "-q", "-b", "b", "inner"]);
    write(&wt.join("inner/draft"), "");
    let error = f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap_err();
    assert!(error.contains("another worktree inside"), "{error}");
    assert!(wt.join("inner/draft").exists());
}

/// The same answers come before anything is changed, so that a worker keeps its place if its worktree stays.
#[test]
fn what_git_would_refuse_is_known_before() {
    let f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    let removable = || f.worktrees.removable(&f.repo, &wt, &Marks::new());
    assert_eq!(removable(), Ok(()));
    assert!(wt.exists(), "asking changes nothing");

    write(&wt.join("draft"), "");
    let error = removable().unwrap_err();
    assert!(error.contains("uncommitted or untracked"), "{error}");
    fs::remove_file(wt.join("draft")).unwrap();

    let shown = wt.to_str().unwrap();
    for reason in [&["--reason", "on a disk"][..], &[]] {
        let lock = [&["worktree", "lock"], reason, &[shown]].concat();
        run_git(&f.repo, &lock);
        let error = removable().unwrap_err();
        assert!(error.contains("it is locked"), "{error}");
        assert!(f.worktrees.remove(&f.repo, &wt, &Marks::new()).is_err() && wt.exists());
        run_git(&f.repo, &["worktree", "unlock", shown]);
    }

    let error = f
        .worktrees
        .removable(&f.repo, &f.root, &Marks::new())
        .unwrap_err();
    assert!(error.contains("is not a worktree"), "{error}");
    f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap();
    assert_eq!(removable(), Ok(()), "it is gone already");
}

#[test]
fn removing_keeps_submodules_that_somebody_works_in() {
    let f = fixture();
    let library = f.root.join("library");
    run_git(&f.repo, &["clone", "-q", ".", library.to_str().unwrap()]);
    let file = ["-c", "protocol.file.allow=always", "submodule", "-q"];
    let add = ["add", library.to_str().unwrap(), "library"];
    run_git(&f.repo, &[&file[..], &add].concat());
    run_git(&f.repo, &["commit", "-q", "-m", "a library"]);
    for (id, init) in [("a", false), ("b", true)] {
        f.prepare(&f.spec(id)).0.unwrap();
        let wt = f.root.join(id);
        if init {
            run_git(&wt, &[&file[..], &["update", "--init"]].concat());
        }
        let removed = f.worktrees.removable(&f.repo, &wt, &Marks::new());
        assert_eq!(removed.is_err(), init, "{removed:?}");
        assert_eq!(f.worktrees.remove(&f.repo, &wt, &Marks::new()), removed);
        assert_eq!(wt.exists(), init);
    }
}

/// The marks of what a setup leaves that does this
fn left_by(f: &Fixture, wt: &Path, earlier: &Marks, setup: impl FnOnce()) -> Marks {
    let repo = f.ask(wt);
    let before = leftovers::before(&repo, earlier).unwrap();
    setup();
    leftovers::after(&repo, &before).unwrap()
}

#[test]
fn what_the_setup_has_left_does_not_keep_a_worktree_until_somebody_changes_it() {
    let f = fixture();
    commit_text(&f.repo, ".gitattributes", "*.sh text\n");
    let wt = f.root.join("a");
    let skill = wt.join("skills/one/a \"b\" ü.md");
    type Change = fn(&Path);
    let changes: [(&str, Change); 9] = [
        ("", |_| {}),
        ("another file", |wt| write(&wt.join("skills/one/mine"), "")),
        ("another text", |wt| write(&wt.join("run.sh"), "mine")),
        ("other line ends", |wt| {
            write(&wt.join("run.sh"), "true\r\n")
        }),
        ("a tracked file", |wt| write(&wt.join("README.txt"), "mine")),
        ("another link", |wt| {
            fs::remove_file(wt.join("link")).unwrap();
            symlink("elsewhere", wt.join("link")).unwrap();
        }),
        ("another mode", |wt| {
            fs::set_permissions(wt.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        }),
        // Only the index still has that.
        ("something staged", |wt| {
            write(&wt.join("run.sh"), "mine");
            run_git(wt, &["add", "run.sh"]);
            write(&wt.join("run.sh"), "true\n");
        }),
        ("a repository", |wt| {
            run_git(wt, &["init", "-q", "inner"]);
            write(&wt.join("inner/mine"), "");
        }),
    ];
    for (what, change) in changes {
        f.prepare(&f.spec("a")).0.unwrap();
        let left = left_by(&f, &wt, &Marks::new(), || {
            write(&skill, "a skill");
            write(&wt.join("run.sh"), "true\n");
            symlink("README.txt", wt.join("link")).unwrap();
        });
        assert_eq!(left.len(), 3, "{left:?}");
        let error = f.worktrees.removable(&f.repo, &wt, &Marks::new());
        assert!(error.is_err(), "nobody has said where they are from");
        change(&wt);
        let removable = f.worktrees.removable(&f.repo, &wt, &left);
        assert_eq!(removable.is_ok(), what.is_empty(), "{what}");
        assert_eq!(f.worktrees.remove(&f.repo, &wt, &left), removable, "{what}");
        assert_eq!(wt.exists(), !what.is_empty(), "{what}");
        if wt.exists() {
            assert!(skill.exists(), "{what}: all of it stays");
            run_git(&f.repo, &["worktree", "remove", "-f", wt.to_str().unwrap()]);
        }
    }
}

#[test]
fn what_was_there_before_the_setup_is_not_from_it() {
    let f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    write(&wt.join("draft"), "mine");
    let first = left_by(&f, &wt, &Marks::new(), || {
        write(&wt.join("draft"), "mine, and more");
        write(&wt.join("same"), "");
        write(&wt.join("edited"), "");
    });
    assert_eq!(first.keys().collect::<Vec<_>>(), ["edited", "same"]);

    // It runs again, for example after a failure.
    write(&wt.join("edited"), "mine");
    let second = left_by(&f, &wt, &first, || {
        write(&wt.join("same"), "another version");
        write(&wt.join("new"), "");
    });
    assert_eq!(second.keys().collect::<Vec<_>>(), ["new", "same"]);
    assert_ne!(second["same"], first["same"]);
}

#[test]
fn too_many_files_of_a_setup_are_not_remembered() {
    let f = fixture();
    let repo = f.ask(&f.repo);
    let before = leftovers::before(&repo, &Marks::new()).unwrap();
    for number in 0..501 {
        write(&f.repo.join(format!("packages/{number}")), "");
    }
    let error = leftovers::after(&repo, &before).unwrap_err();
    assert_eq!(error, "501 files are too many");
}

/// git has the last word, so what somebody writes at the last moment is not lost, and the rest is as it was.
#[test]
fn what_somebody_writes_while_a_worktree_goes_keeps_it() {
    // git looks at the files for the question before, for the last one, and once they are aside.
    let after_the_last_look = r#"hash-object"*) git "$@"; echo >> "$0.asked"
        [ "$(wc -l < "$0.asked")" -ne 2 ] || WRITE
        [ "$(wc -l < "$0.asked")" -ne 3 ] || git -C "$2" status --porcelain > "$0.shown"
        exit ;; *"never"#;
    for (moment, file) in [
        ("worktree remove", "draft"),
        ("worktree remove", "skill"),
        (after_the_last_look, "skill"),
    ] {
        let mut f = fixture();
        f.prepare(&f.spec("a")).0.unwrap();
        let wt = f.root.join("a");
        let left = left_by(&f, &wt, &Marks::new(), || {
            for name in ["skill", "more/skill"] {
                write(&wt.join(name), "from the setup");
            }
            symlink("skill", wt.join("link")).unwrap();
        });
        let write = format!("echo mine > '{}'", wt.join(file).display());
        let words = moment.replace("WRITE", &write);
        f.worktrees.git = busy_git(&f, &words, &write);
        let what = format!("{file} during {words}");
        assert!(f.worktrees.remove(&f.repo, &wt, &left).is_err(), "{what}");
        assert_eq!(read(&wt.join(file)), "mine\n", "{what}");
        assert_eq!(read(&wt.join("more/skill")), "from the setup", "{what}");
        assert!(wt.join("link").is_symlink(), "{what}");
        // Nobody has deleted the other version, and git shows it.
        let aside = wt.join(".pefleet-left-1");
        let is_replaced = (moment, file) == ("worktree remove", "skill");
        assert_eq!(aside.join("skill").exists(), is_replaced, "{what}");
        assert_eq!(aside.exists(), is_replaced, "{what}");
        assert!(!aside.join(".gitignore").exists(), "{what}");
        if moment == after_the_last_look {
            let shown = read(&f.t.join("busy-git.shown"));
            let why = "if pefleet is killed here, the worktree stays";
            assert!(shown.contains(".pefleet-left-1/"), "{why}: {shown}");
        }
    }
}

/// Without them, git would show what they hide, and refuse after the place of the worker is closed.
#[test]
fn rules_for_git_that_the_setup_has_left_keep_a_worktree() {
    let f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    let left = left_by(&f, &wt, &Marks::new(), || {
        write(&wt.join(".gitignore"), "/notes/\n");
        write(&wt.join("skill"), "");
    });
    write(&wt.join("notes/mine"), "");
    let removable = f.worktrees.removable(&f.repo, &wt, &left);
    assert!(removable.is_err());
    assert!(wt.join("skill").exists());
}

/// It may well belong in a commit.
#[test]
fn what_the_setup_has_changed_in_a_tracked_file_keeps_a_worktree() {
    let f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    let left = left_by(&f, &wt, &Marks::new(), || {
        write(&wt.join("README.txt"), "from the setup");
        write(&wt.join("skill"), "");
    });
    assert_eq!(left.keys().collect::<Vec<_>>(), ["skill"]);
    assert!(f.worktrees.removable(&f.repo, &wt, &left).is_err());
}

/// For git, a carriage return at the end of a line does not belong to the name.
#[test]
fn a_name_that_git_reads_as_another_one_is_not_remembered() {
    let f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    let left = left_by(&f, &wt, &Marks::new(), || {
        write(&wt.join("x"), "");
        write(&wt.join("x\r"), "");
    });
    assert_eq!(left.keys().collect::<Vec<_>>(), ["x"]);
}

// --- Is it merged? ---

impl Fixture {
    fn landed(&self, work: &Work) -> Landed {
        let found = self
            .worktrees
            .landed(&self.repo, std::slice::from_ref(work));
        found.unwrap().remove(0).unwrap()
    }

    /// Why nobody can tell about this one
    fn unclear(&self, work: &Work) -> String {
        let found = self
            .worktrees
            .landed(&self.repo, std::slice::from_ref(work));
        found.unwrap().remove(0).unwrap_err()
    }

    fn proof(&self, work: &Work) -> Proof {
        match self.landed(work) {
            Landed::In(proof) => proof,
            other => panic!("{other:?}"),
        }
    }

    fn delete(&self, proof: &Proof) -> bool {
        let deleted = self.worktrees.delete_branch(&self.repo, proof, "test");
        deleted.unwrap()
    }

    fn branches(&self) -> String {
        let list = ["for-each-ref", "--format=%(refname:short)", "refs/heads"];
        run_git(&self.repo, &list).replace('\n', " ")
    }

    /// Change main, which is checked out.
    fn on_main(&self, args: &[&str]) {
        run_git(&self.repo, &["switch", "-q", "main"]);
        run_git(&self.repo, args);
    }
}

fn work(branch: &str) -> Work {
    Work {
        branch: branch.into(),
        target: Some("main".into()),
        ..Work::default()
    }
}

fn not_yet() -> Landed {
    let into = "main".into();
    Landed::NotYet { into }
}

#[test]
fn only_a_commit_in_the_target_is_merged() {
    let f = fixture();
    let start = f.head();
    for (name, args) in [
        ("merged", &["merge", "-q", "--no-ff", "-m", "m"][..]),
        ("forward", &["merge", "-q", "--ff-only"]),
        ("squashed", &["merge", "-q", "--squash"]),
        ("rebased", &["cherry-pick", "-x"]),
        ("open", &[]),
    ] {
        // `git branch` starts each from where main is.
        f.branch(name, &format!("{name}.txt"), name);
        match args {
            [] => f.on_main(&["status"]),
            args => f.on_main(&[args, &[name]].concat()),
        }
        if name == "squashed" {
            f.on_main(&["commit", "-q", "-m", "squashed"]);
        }
    }
    let works = ["merged", "squashed", "forward", "rebased", "open"].map(work);
    let found = f.worktrees.landed(&f.repo, &works).unwrap();
    let is_in: Vec<bool> = found
        .iter()
        .map(|l| matches!(l, Ok(Landed::In(_))))
        .collect();
    assert_eq!(is_in, [true, false, true, false, false], "{found:?}");
    assert_eq!(found[1], Ok(not_yet()));

    // An empty branch is in the target too, and says so.
    run_git(&f.repo, &["branch", "empty", &start]);
    let started = |work: Work| Work {
        started: Some(start.clone()),
        ..work
    };
    assert!(!f.proof(&started(work("empty"))).has_commits);
    assert!(f.proof(&started(work("merged"))).has_commits);
    assert!(!f.proof(&work("merged")).has_commits, "nobody knows");

    assert!(f.delete(&f.proof(&work("merged"))) && f.delete(&f.proof(&work("forward"))));
    assert_eq!(f.branches(), "empty main open rebased squashed");
}

#[test]
fn what_somebody_else_has_found_to_be_merged_counts_for_exactly_that_commit() {
    let f = fixture();
    let start = f.head();
    let tip = f.branch("a", "a.txt", "a");
    // The last one of several branches into which the work was divided: other commits, the same files
    run_git(&f.repo, &["branch", "last", &start]);
    run_git(&f.repo, &["switch", "-q", "last"]);
    run_git(&f.repo, &["merge", "-q", "--squash", "a"]);
    run_git(&f.repo, &["commit", "-q", "-m", "divided"]);
    f.branch("other", "other.txt", "other");
    f.on_main(&["merge", "-q", "--squash", "a"]);
    f.on_main(&["commit", "-q", "-m", "squashed"]);
    let dir = f.repo.with_file_name("place");
    run_git(
        &f.repo,
        &["worktree", "add", "-q", dir.to_str().unwrap(), "a"],
    );
    let said = |commit: &str| Work {
        merged: Some(commit.into()),
        worktree: Some(dir.clone()),
        ..work("a")
    };
    let merged = Landed::Said {
        into: "main".into(),
    };
    assert_eq!(f.landed(&work("a")), not_yet());
    assert_eq!(f.landed(&said(&start)), not_yet(), "an older commit");
    assert_eq!(f.landed(&said(&tip)), merged);
    run_git(&f.repo, &["branch", "first", &start]);
    let places = [
        ("last", merged.clone()),
        ("first", merged),
        ("other", not_yet()),
    ];
    for (branch, expected) in places {
        run_git(&dir, &["switch", "-q", branch]);
        assert_eq!(f.landed(&said(&tip)), expected, "{branch}");
    }
    run_git(&dir, &["switch", "-q", "a"]);
    run_git(&dir, &["commit", "-q", "--allow-empty", "-m", "more"]);
    assert_eq!(f.landed(&said(&tip)), not_yet(), "a commit on top");
    // A proof of git is worth more, because the branch can go then.
    run_git(&dir, &["reset", "-q", "--hard", &tip]);
    f.on_main(&["merge", "-q", "--no-ff", "-m", "m", "a"]);
    assert_eq!(f.proof(&said(&tip)).commit, tip);
}

#[test]
fn a_merge_on_the_remote_counts_after_a_fetch() {
    let f = fixture();
    let tip = f.branch("a", "a.txt", "a");
    run_git(&f.repo, &["remote", "add", "origin", "/nowhere"]);
    run_git(&f.repo, &["remote", "add", "fork", "/nowhere"]);
    f.on_main(&["update-ref", "refs/remotes/origin/a", &tip]);
    let by_base = |base: &str| Work {
        base: Some(base.into()),
        ..work("a")
    };
    // It was only pushed, also if somebody has set that as the upstream of main.
    f.on_main(&["config", "branch.main.remote", "origin"]);
    f.on_main(&["config", "branch.main.merge", "refs/heads/a"]);
    for base in ["origin/a", "a", "main"] {
        assert_eq!(f.landed(&by_base(base)), not_yet(), "{base}");
    }
    f.on_main(&["update-ref", "refs/remotes/origin/main", &tip]);
    f.on_main(&["update-ref", "refs/remotes/origin/next/main", &tip]);
    assert_eq!(f.landed(&by_base("origin/next/main")), not_yet());
    assert_eq!(f.landed(&by_base("fork/main")), not_yet());
    assert_eq!(f.proof(&by_base("origin/main")).into, "origin/main");
    assert_eq!(f.landed(&work("a")), not_yet());
    f.on_main(&["config", "branch.main.merge", "refs/heads/main"]);
    let proof = f.proof(&work("a"));
    assert_eq!(proof.target, "refs/remotes/origin/main");
    // Somebody has pushed over it.
    f.on_main(&["update-ref", "refs/remotes/origin/main", "main"]);
    assert!(!f.delete(&proof));
    assert_eq!(f.branches(), "a main");
}

#[test]
fn a_branch_that_is_no_branch_of_its_own_proves_nothing() {
    let f = fixture();
    let tip = f.branch("a", "a.txt", "a");
    f.on_main(&["symbolic-ref", "refs/heads/alias", "refs/heads/main"]);
    let unknown = |work: &Work, why: &str| match f.landed(work) {
        Landed::Unknown(found) => assert!(found.contains(why), "{found}"),
        other => panic!("{other:?}"),
    };
    unknown(&work("alias"), "another name for refs/heads/main");
    unknown(&work("main"), "target branch main itself");
    let to = |target: &str| Work {
        target: Some(target.into()),
        ..work("a")
    };
    unknown(&to("A"), "itself");
    unknown(&to(""), "no target");
    unknown(&to("gone"), "does not exist");
    // The target stands for the work.
    f.on_main(&["symbolic-ref", "refs/heads/release", "refs/heads/a"]);
    unknown(&to("release"), "does not exist");
    // Where the file system ignores case, git finds this one, and would delete main.
    assert_eq!(f.landed(&work("MAIN")), Landed::NoBranch);
    let elsewhere = Work {
        target: Some("a".into()),
        ..work("MAIN")
    };
    assert_eq!(f.landed(&elsewhere), Landed::NoBranch);
    // Names that begin like the one that is asked for
    run_git(&f.repo, &["branch", "x/a", "main"]);
    run_git(&f.repo, &["branch", "a-b", "main"]);
    assert_eq!(f.landed(&work("x")), Landed::NoBranch);
    assert_eq!(f.landed(&work("a")), not_yet());
    assert_eq!(f.landed(&work("gone")), Landed::NoBranch);

    let mut proof = f.proof(&work("a-b"));
    // What must never happen in any case: deleting what a wrong proof names.
    proof.commit = f.head();
    for branch in ["alias", "MAIN", "main", "x", "release"] {
        proof.branch = branch.into();
        assert!(!f.delete(&proof), "{branch}");
    }
    assert_eq!(f.branches(), "a a-b alias main release x/a");
    assert_eq!(run_git(&f.repo, &["rev-parse", "a"]), tip);
}

#[test]
fn a_branch_stays_if_anything_has_moved_since_the_proof() {
    let f = fixture();
    let before = f.head();
    f.branch("a", "a.txt", "a");
    f.on_main(&["merge", "-q", "--ff-only", "a"]);
    let proof = f.proof(&work("a"));

    f.on_main(&["reset", "-q", "--hard", &before]);
    assert!(!f.delete(&proof), "the target was moved back");
    f.on_main(&["reset", "-q", "--hard", "a"]);

    let wt = f.t.join("wt").to_string_lossy().into_owned();
    f.on_main(&["worktree", "add", "-q", &wt, "a"]);
    let checked_out = f.proof(&work("a")).in_use.unwrap();
    assert!(checked_out.contains("checked out in"), "{checked_out}");
    assert!(!f.delete(&proof), "it is checked out");
    // Where the file system ignores case, this is the same branch.
    run_git(Path::new(&wt), &["symbolic-ref", "HEAD", "refs/heads/A"]);
    assert!(
        !f.delete(&proof),
        "it is checked out under another spelling"
    );
    run_git(Path::new(&wt), &["symbolic-ref", "HEAD", "refs/heads/a"]);
    let tip = commit(Path::new(&wt), "more.txt");
    run_git(Path::new(&wt), &["switch", "-q", "--detach"]);
    assert!(!f.delete(&proof), "it has another commit");
    run_git(&f.repo, &["branch", "-f", "a", &proof.commit]);

    // Somebody is faster, between the look and the deletion.
    let racing = |reference: &str, commit: &str| {
        let mut racing = Worktrees {
            git: git(),
            scratch: f.t.to_path_buf(),
            ..fixture().worktrees
        };
        let race = format!(
            r#"#!/bin/sh
case "$*" in *update-ref*--stdin*) git -C "{0}" update-ref {reference} {commit} ;; esac
exec git "$@""#,
            f.repo.display()
        );
        racing.git.path = script(&f.t.join("racing-git"), &race).path;
        assert_eq!(racing.delete_branch(&f.repo, &proof, "test"), Ok(false));
    };
    racing("refs/heads/main", &before);
    assert_eq!(run_git(&f.repo, &["rev-parse", "a"]), proof.commit);
    run_git(&f.repo, &["update-ref", "refs/heads/main", &proof.commit]);
    racing("refs/heads/a", &tip);
    assert_eq!(run_git(&f.repo, &["rev-parse", "a"]), tip);
    assert!(f.branches().contains("a "));
}

#[test]
fn a_branch_in_a_rebase_stays() {
    let f = fixture();
    f.branch("a", "README.txt", "from a");
    f.on_main(&["merge", "-q", "--no-ff", "-m", "m", "a"]);
    run_git(&f.repo, &["switch", "-q", "-c", "onto", "main~1"]);
    commit_text(&f.repo, "README.txt", "other");
    let wt = f.t.join("wt").to_string_lossy().into_owned();
    f.on_main(&["worktree", "add", "-q", &wt, "a"]);
    let proof = Proof {
        in_use: None,
        ..f.proof(&work("a"))
    };
    let rebase = git().merged(&["-C", &wt, "rebase", "onto"]);
    assert!(!rebase.0, "{}", rebase.1);
    let found = f.proof(&work("a")).in_use;
    assert_eq!(found.as_deref(), Some("it is in the middle of a rebase"));
    assert!(!f.delete(&proof));
    assert_eq!(f.branches(), "a main onto");
}

#[test]
fn other_work_in_the_worktree_is_not_merged() {
    let f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    commit(&wt, "a.txt");
    f.on_main(&["merge", "-q", "pefleet/a"]);
    let it = Work {
        worktree: Some(wt.clone()),
        ..work("pefleet/a")
    };
    f.proof(&it);
    run_git(&wt, &["switch", "-q", "-c", "part"]);
    f.proof(&it);
    commit(&wt, "b.txt");
    assert_eq!(f.landed(&it), not_yet());
    f.on_main(&["merge", "-q", "part"]);
    f.proof(&it);
}

/// git is asked several times. What happens in between must not look like work that is not merged.
#[test]
fn a_branch_that_changes_during_the_look_is_looked_at_again() {
    let mut f = fixture();
    f.branch("a", "a.txt", "a");
    f.branch("b", "b.txt", "b");
    f.on_main(&["merge", "-q", "--no-edit", "a"]);
    let before_the_question = |f: &mut Fixture, question: &str, action: &str| {
        let git = format!(
            "#!/bin/sh\ncase \"$*\" in *\"{question}\"*) cd '{}' && {action} ;; esac\nexec git \"$@\"",
            f.repo.display()
        );
        f.worktrees.git.path = script(&f.t.join("busy-git"), &git).path;
    };
    // It is asked the second one only about what is not in the first answer, so nobody can tell after either.
    for question in ["--no-merged", "--merged"] {
        run_git(&f.repo, &["branch", "-f", "done", "a"]);
        before_the_question(&mut f, question, "git update-ref -d refs/heads/done");
        // What has not changed still gets its answer.
        let found = f.worktrees.landed(&f.repo, &["done", "a", "b"].map(work));
        let found = found.unwrap();
        assert_eq!(found[0], Ok(Landed::NoBranch), "{question}: {found:?}");
        assert!(matches!(found[1], Ok(Landed::In(_))), "{found:?}");
        assert_eq!(found[2], Ok(not_yet()));
    }

    let commit = "git update-ref refs/heads/b $(git commit-tree -p b -m more 'b^{tree}')";
    before_the_question(&mut f, "--no-merged", commit);
    let found = f.worktrees.landed(&f.repo, &[work("a"), work("b")]);
    let found = found.unwrap();
    assert!(
        matches!(found[0], Ok(Landed::In(_))),
        "only b is unclear: {found:?}"
    );
    let why = found[1].as_ref().unwrap_err();
    assert!(
        why.contains("does not say whether its branch is merged"),
        "{why}"
    );
}

/// Every round looks at goals that wait for their merge.
#[test]
fn git_is_asked_little_as_long_as_nothing_is_merged() {
    let mut f = fixture();
    f.branch("a", "a.txt", "a");
    f.branch("b", "b.txt", "b");
    run_git(&f.repo, &["remote", "add", "origin", "."]);
    run_git(&f.repo, &["fetch", "-q", "origin"]);
    run_git(&f.repo, &["branch", "-q", "-u", "origin/main", "main"]);
    let (git, file) = git_that_counts(&f.t.join("counts"));
    f.worktrees.git.path = git.path;
    let at_remote = |branch| Work {
        base: Some("origin/main".into()),
        worktree: Some(f.repo.clone()),
        ..work(branch)
    };
    let commands = |asked: Vec<String>| -> Vec<String> {
        let command = |line: &String| line.split(' ').next().unwrap().into();
        asked.iter().map(command).collect()
    };

    let found = f.worktrees.landed(&f.repo, &[work("a"), work("b")]);
    assert_eq!(found, Ok(vec![Ok(not_yet()), Ok(not_yet())]));
    // The upstream of main counts too.
    let expected = ["for-each-ref"; 3];
    assert_eq!(commands(asked(&file)), expected);

    let found = f
        .worktrees
        .landed(&f.repo, &[at_remote("a"), at_remote("b")]);
    assert_eq!(found, Ok(vec![Ok(not_yet()), Ok(not_yet())]));
    let expected = ["for-each-ref", "remote", "for-each-ref"];
    assert_eq!(commands(asked(&file)), expected);
}

/// The same question twice while nothing can have changed only takes time.
#[test]
fn git_is_asked_once_before_a_worktree_is_made() {
    let mut f = fixture();
    let (git, file) = git_that_counts(&f.t.join("counts"));
    f.worktrees.git.path = git.path;
    f.prepare(&f.spec("a")).0.unwrap();
    let questions = asked(&file);
    let made = questions
        .iter()
        .position(|it| it.starts_with("worktree add"));
    let before = &questions[..made.unwrap()];
    let expected = [
        "rev-parse --show-prefix --is-inside-work-tree --show-toplevel",
        "worktree list --porcelain",
        "rev-parse -q --verify refs/heads/pefleet/a^{commit}",
        "rev-parse -q --verify HEAD^{commit}",
    ];
    assert_eq!(before, expected);

    f.foresee(&f.spec("b"));
    let lists = asked(&file).into_iter();
    let lists = lists.filter(|it| it.starts_with("worktree list"));
    assert_eq!(lists.count(), 1);

    f.worktrees.inspect(&f.root.join("a")).unwrap().unwrap();
    assert_eq!(asked(&file).len(), 1);
}

/// These questions are only about one goal.
#[test]
fn if_git_is_silent_about_one_goal_nobody_can_tell_about_this_one() {
    let mut f = fixture();
    let start = f.head();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    commit(&wt, "a.txt");
    f.on_main(&["merge", "-q", "pefleet/a"]);
    f.on_main(&["commit", "-q", "--allow-empty", "-m", "later"]);
    run_git(&wt, &["switch", "-q", "--detach", "main"]);
    let it = Work {
        worktree: Some(wt),
        started: Some(start),
        ..work("pefleet/a")
    };
    assert!(f.proof(&it).has_commits);
    for (silent, what) in [
        ("merge-base", "what its worktree has checked out is merged"),
        ("reflog", "it has commits"),
    ] {
        let mute =
            format!("#!/bin/sh\ncase \"$*\" in *{silent}*) exit 128 ;; esac\nexec git \"$@\"");
        f.worktrees.git.path = script(&f.t.join("mute-git"), &mute).path;
        let why = f.unclear(&it);
        assert!(why.contains(what), "{why}");
    }
}

/// A person is faster than pefleet, after it has looked.
#[test]
fn a_worktree_that_somebody_else_has_just_removed_is_gone() {
    let mut f = fixture();
    f.prepare(&f.spec("a")).0.unwrap();
    let wt = f.root.join("a");
    let faster =
        "#!/bin/sh\ncase \"$*\" in *'worktree remove'*) git \"$@\" ;; esac\nexec git \"$@\"";
    f.worktrees.git.path = script(&f.t.join("busy-git"), faster).path;
    assert_eq!(f.worktrees.remove(&f.repo, &wt, &Marks::new()), Ok(()));
    assert!(!wt.exists());
}

#[test]
fn without_an_answer_of_git_nothing_is_merged() {
    let mut f = fixture();
    f.branch("a", "a.txt", "a");
    f.on_main(&["merge", "-q", "a"]);
    let proof = f.proof(&work("a"));
    let at_remote = Work {
        base: Some("origin/main".into()),
        ..work("a")
    };
    assert!(
        f.worktrees
            .landed(&f.t.join("elsewhere"), &[work("a")])
            .is_err()
    );
    for silent in [
        "worktree list",
        "refs/heads",
        "repo remote",
        "--merged",
        "--no-merged",
    ] {
        let mute =
            // It may say something before it stops.
            format!("#!/bin/sh\ncase \"$*\" in *\"{silent}\"*) echo 'worktree /x'; exit 1 ;; esac\nexec git \"$@\"");
        f.worktrees.git.path = script(&f.t.join("mute-git"), &mute).path;
        assert!(
            f.worktrees
                .landed(&f.repo, std::slice::from_ref(&at_remote))
                .is_err(),
            "{silent}"
        );
        if ["worktree list", "refs/heads"].contains(&silent) {
            assert!(f.worktrees.delete_branch(&f.repo, &proof, "x").is_err());
        }
    }
    f.worktrees.git = git();
    assert_eq!(f.branches(), "a main");
}

#[test]
fn deleting_a_branch_runs_no_hook_and_forgets_its_settings() {
    let f = fixture();
    f.branch("a", "a.txt", "a");
    f.on_main(&["merge", "-q", "a"]);
    f.on_main(&["config", "branch.a.remote", "origin"]);
    let hook = f.repo.join(".git/hooks/reference-transaction");
    script(&hook, "#!/bin/sh\nexit 1");
    assert!(f.delete(&f.proof(&work("a"))));
    assert_eq!(f.branches(), "main");
    assert!(!git().succeeds(&["-C", &f.repo.to_string_lossy(), "config", "branch.a.remote"]));

    fs::remove_file(&hook).unwrap();

    // git refuses for a reason that lasts: somebody has to hear of it.
    run_git(&f.repo, &["branch", "b", "main"]);
    let proof = f.proof(&work("b"));
    write(&f.repo.join(".git/refs/heads/b.lock"), "");
    assert!(f.worktrees.delete_branch(&f.repo, &proof, "test").is_err());
    assert_eq!(f.branches(), "b main");
}

// --- Worktrees whose creation or removal was cut off ---

/// A git that does something else first when it is called with these words
fn busy_git(f: &Fixture, words: &str, action: &str) -> Program {
    let text =
        format!("#!/bin/bash\ncase \"$*\" in *\"{words}\"*) {action} ;; esac\nexec git \"$@\"");
    // With the settings of the tests, or a merge needs a name that a machine without one does not have.
    let path = script(&f.t.join("busy-git"), &text).path;
    Program { path, ..git() }
}

fn hook(f: &Fixture, text: &str) -> PathBuf {
    let hook = f.repo.join(".git/hooks/post-checkout");
    script(&hook, &format!("#!/bin/bash\n{text}"));
    hook
}

fn ignored_env(f: &mut Fixture) {
    commit_text(&f.repo, ".gitignore", ".env\n");
    write(&f.repo.join(".env"), "secret");
    f.worktrees.copy = ".env".into();
}

fn is_locked(f: &Fixture) -> bool {
    f.ask(&f.repo).worktrees()[1].locked
}

#[test]
fn a_creation_that_hangs_is_cut_off_and_the_next_one_begins_anew() {
    let mut f = fixture();
    ignored_env(&mut f);
    let pid = f.t.join("pid");
    let hook = hook(&f, &format!("echo $$ > '{}'; sleep 60", pid.display()));
    f.worktrees.change_limit = Duration::from_secs(2);
    let begun = Instant::now();
    let (prepared, facts) = f.prepare(&f.spec("a"));
    let why = prepared.unwrap_err();
    assert!(begun.elapsed() < Duration::from_secs(30));
    for part in [
        "`git worktree add` was not ready after 2s",
        "hook",
        "continue",
    ] {
        assert!(why.contains(part), "{why}");
    }
    let pid: i32 = read(&pid).trim().parse().unwrap();
    // SAFETY: signal 0 only asks whether there is such a process.
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "the hook still runs");
    // The branch is there, and the next launch does not look for where it comes from.
    assert_eq!(facts, [base(&f.head(), Some("HEAD"))]);

    fs::remove_file(hook).unwrap();
    f.worktrees.change_limit = Duration::from_secs(60);
    assert!(f.prepare(&f.spec("a")).0.unwrap().worktree.unwrap().fresh);
    assert_eq!(read(&f.root.join("a/.env")), "secret");
    assert!(!is_locked(&f));
}

/// pefleet has died in the middle, so nobody has written down more than the lock.
#[test]
fn an_unfinished_worktree_is_neither_used_nor_deleted_with_something_in_it() {
    let mut f = fixture();
    ignored_env(&mut f);
    let (wt, spec) = (f.root.join("a"), f.spec("a"));
    let place = wt.to_str().unwrap();
    let lock = ["worktree", "lock", "--reason", UNFINISHED, place];
    run_git(
        &f.repo,
        &["worktree", "add", "-q", "-b", "pefleet/a", place],
    );
    run_git(&f.repo, &lock);
    write(&wt.join("draft"), "");
    let why = f.prepare(&spec).0.unwrap_err();
    for part in ["is no whole worktree", "untracked files", "delete this"] {
        assert!(why.contains(part), "{why}");
    }
    assert!(matches!(f.foresee(&spec).start, Look::Obstacle(_)));
    assert!(wt.join("draft").exists() && !wt.join(".env").exists());

    // What the person is told to do is enough.
    fs::remove_dir_all(&wt).unwrap();
    f.prepare(&spec).0.unwrap();
    assert_eq!(read(&wt.join(".env")), "secret");

    // With nothing in it, nobody has to do anything.
    fs::remove_file(wt.join(".env")).unwrap();
    run_git(&f.repo, &lock);
    assert!(f.prepare(&spec).0.unwrap().worktree.unwrap().fresh);
    assert_eq!(read(&wt.join(".env")), "secret");

    // The lock of a person means something else.
    run_git(&f.repo, &["worktree", "lock", "--reason", "mine", place]);
    assert!(!f.prepare(&spec).0.unwrap().worktree.unwrap().fresh);
    assert!(is_locked(&f));
}

#[test]
fn a_worktree_is_marked_until_everything_is_copied() {
    let mut f = fixture();
    ignored_env(&mut f);
    let mut locked = Vec::new();
    let spec = f.spec("a");
    f.worktrees
        .prepare(&spec, &mut |fact| {
            if matches!(fact, Fact::Copied { .. }) {
                locked.push(is_locked(&f));
            }
        })
        .unwrap();
    assert_eq!((locked, is_locked(&f)), (vec![true], false));
}

/// Otherwise the next launch would take the branch for a complete starting point.
#[test]
fn a_branch_is_there_only_once_everything_is_merged() {
    let mut f = fixture();
    f.branch("pefleet/one", "one.txt", "one");
    f.branch("pefleet/two", "two.txt", "two");
    let mut spec = f.spec("a");
    spec.after = ["pefleet/one", "pefleet/two"].map(after).into();
    f.worktrees.git = busy_git(&f, "merge --no-edit", "sleep 60");
    f.worktrees.change_limit = Duration::from_secs(2);
    let (prepared, facts) = f.prepare(&spec);
    let why = prepared.unwrap_err();
    assert!(why.contains("`git merge` was not ready"), "{why}");
    assert_eq!(facts, []);
    assert!(!f.ask(&f.repo).has_branch("pefleet/a"));

    f.worktrees.git = git();
    f.worktrees.change_limit = Duration::from_secs(60);
    f.prepare(&spec).0.unwrap();
    let wt = f.root.join("a");
    assert!(wt.join("one.txt").exists() && wt.join("two.txt").exists());
    let branch = f.ask(&wt).current_branch();
    assert_eq!(branch.as_deref(), Some("pefleet/a"));
}

/// The merge is there, but no branch has it yet. Nobody has to do anything about that.
#[test]
fn merges_of_pefleet_itself_do_not_keep_an_unfinished_worktree() {
    let mut f = fixture();
    f.branch("pefleet/one", "one.txt", "one");
    f.branch("pefleet/two", "two.txt", "two");
    let mut spec = f.spec("a");
    spec.after = ["pefleet/one", "pefleet/two"].map(after).into();
    f.worktrees.git = busy_git(&f, "switch -q -c", "sleep 60");
    f.worktrees.change_limit = Duration::from_secs(2);
    let why = f.prepare(&spec).0.unwrap_err();
    assert!(why.contains("`git switch` was not ready"), "{why}");

    f.worktrees.git = git();
    f.worktrees.change_limit = Duration::from_secs(60);
    let wt = f.root.join("a");
    run_git(&wt, &["commit", "-q", "--allow-empty", "-m", "mine"]);
    let why = f.prepare(&spec).0.unwrap_err();
    assert!(why.contains("its HEAD is detached"), "{why}");
    run_git(&wt, &["reset", "-q", "--hard", "HEAD^"]);
    f.prepare(&spec).0.unwrap();
    assert!(wt.join("two.txt").exists());
}

#[test]
fn a_git_that_is_too_old_is_named() {
    let mut f = fixture();
    let old = "echo \"error: unknown option \\`reason'\" >&2; echo usage >&2; exit 129";
    f.worktrees.git = busy_git(&f, "--reason", old);
    let why = f.prepare(&f.spec("a")).0.unwrap_err();
    assert!(why.contains("needs 2.33 or later"), "{why}");
}

/// No answer must not look like a goal before it that has no branch.
#[test]
fn nothing_is_created_if_git_does_not_answer_about_the_starting_point() {
    let mut f = fixture();
    f.branch("pefleet/one", "one.txt", "one");
    let mut spec = f.spec("a");
    spec.after = vec![after("pefleet/one")];
    f.worktrees.git = busy_git(&f, "refs/heads/pefleet/one^", "sleep 60");
    f.worktrees.limit = Duration::from_secs(2);
    let (prepared, facts) = f.prepare(&spec);
    let why = prepared.unwrap_err();
    assert!(why.starts_with("git does not answer in "), "{why}");
    assert_eq!(facts, []);
    assert!(!f.root.join("a").exists() && !f.ask(&f.repo).has_branch("pefleet/a"));
}

#[test]
fn a_removal_that_hangs_is_cut_off_and_what_is_left_is_not_used() {
    let mut f = fixture();
    let (wt, spec) = (f.root.join("a"), f.spec("a"));
    f.prepare(&spec).0.unwrap();
    let half = format!("rm '{}/README.txt'; sleep 60", wt.display());
    f.worktrees.git = busy_git(&f, "worktree remove", &half);
    f.worktrees.change_limit = Duration::from_secs(2);
    let why = f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap_err();
    let told = [
        "is no whole worktree: `git worktree remove` was not ready after 2s",
        "delete this directory",
    ];
    for part in told {
        assert!(why.contains(part), "{why}");
    }
    f.worktrees.git = git();
    f.worktrees.change_limit = Duration::from_secs(60);
    // The same words, so that nobody is told twice.
    assert_eq!(
        f.worktrees.removable(&f.repo, &wt, &Marks::new()),
        Err(why.clone())
    );
    let error = f.prepare(&spec).0.unwrap_err();
    assert!(error.contains(&why), "{error}");

    fs::remove_dir_all(&wt).unwrap();
    f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap();
    assert_eq!(f.ask(&f.repo).worktrees().len(), 1);
}

/// git has looked and has not begun, so the worktree is as whole as before.
#[test]
fn a_removal_that_git_refuses_leaves_no_mark() {
    let mut f = fixture();
    let (wt, spec) = (f.root.join("a"), f.spec("a"));
    f.prepare(&spec).0.unwrap();
    // If pefleet died now, the mark would be there.
    let mark = f.repo.join(".git/worktrees/a/pefleet-unfinished");
    let draft = format!(
        "[ -e '{}' ] && echo > '{}/draft'",
        mark.display(),
        wt.display()
    );
    f.worktrees.git = busy_git(&f, "worktree remove", &draft);
    let why = f.worktrees.remove(&f.repo, &wt, &Marks::new()).unwrap_err();
    assert!(why.starts_with("uncommitted or untracked files"), "{why}");
    assert!(!f.prepare(&spec).0.unwrap().worktree.unwrap().fresh);
}

// --- A tag with the name of a branch ---

/// git calls the branch `heads/pefleet/a` then, if it is asked for a short name.
#[test]
fn a_tag_with_the_name_of_the_branch_changes_nothing() {
    let f = fixture();
    let spec = f.spec("a");
    let made = f.prepare(&spec).0.unwrap().worktree.unwrap();
    f.on_main(&["tag", "pefleet/a"]);
    let again = f.prepare(&spec).0.unwrap().worktree.unwrap();
    assert!(!again.fresh);
    assert_eq!(again.path, made.path);
    let branch = f.ask(&made.path).hear_current_branch();
    assert_eq!(branch, Ok(Some("pefleet/a".into())));
    run_git(&made.path, &["switch", "-q", "--detach"]);
    assert_eq!(f.ask(&made.path).hear_current_branch(), Ok(None));
}

/// No answer is neither a base that does not exist nor somebody who cannot commit.
#[test]
fn what_git_does_not_say_in_time_nobody_can_foresee() {
    let mut f = fixture();
    for question in ["--show-toplevel", "HEAD^{commit}", "GIT_COMMITTER_IDENT"] {
        f.worktrees.git = busy_git(&f, question, "sleep 60");
        let begun = Instant::now();
        let found = f.worktrees.foresee(&f.spec("a"), &f.probe(1));
        assert!(begun.elapsed() < Duration::from_secs(30), "{question}");
        let why = format!("git did not answer within 1s in {}", f.repo.display());
        assert_eq!(found, Look::Unclear(why).into(), "{question}");
    }
}

/// Otherwise a person would be told to delete it, only because git is slow there.
#[test]
fn no_answer_about_an_unfinished_worktree_is_no_obstacle() {
    let mut f = fixture();
    let (wt, spec) = (f.root.join("a"), f.spec("a"));
    let place = wt.to_str().unwrap();
    f.on_main(&["worktree", "add", "-q", "-b", "pefleet/a", place]);
    f.on_main(&["worktree", "lock", "--reason", UNFINISHED, place]);
    assert!(matches!(f.foresee(&spec).start, Look::Fine(_)));
    f.worktrees.git = busy_git(&f, "status --porcelain", "sleep 60");
    let found = f.worktrees.foresee(&spec, &f.probe(1));
    assert!(matches!(found.start, Look::Unclear(_)), "{found:?}");
}

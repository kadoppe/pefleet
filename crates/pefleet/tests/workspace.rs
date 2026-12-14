mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use common::{
    Temp, commit, commit_text, git, info, read, repository, run_git, script, warn, write,
};
use pefleet::drivers::git::{Listed, Repo};
use pefleet::drivers::include::{self, Include};
use pefleet::drivers::program::Program;
use pefleet::drivers::worktree::{PlainDirectory, Worktrees};
use pefleet::drivers::{
    Fact, Inspection, Level, Made, Predecessor, Prepared, Reached, StartsFrom, Workspace,
    WorkspaceSpec,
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
            fetch_log: t.join("fetch.log"),
            fetch_limit: Duration::from_secs(60),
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
    assert_eq!(f.prepare(&spec).0, Err(format!("{text} (elsewhere)")));
    spec.may_stray = true;
    assert!(f.prepare(&spec).0.is_ok());
    run_git(&wt, &["switch", "-q", "--detach"]);
    assert_eq!(f.prepare(&spec).0, Err(format!("{text} (detached)")));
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
    f.worktrees.remove(&f.repo, &wt).unwrap();
    spec.base_known = true;
    assert_eq!(f.prepare(&spec).1, [info(&text), target("main")]);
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
    spec.after = vec![after("pefleet/none"), reached];
    assert_eq!(start(&f, "a", spec), (one, "pefleet/one@design".into()));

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
    let from = |f: &Fixture, spec: &WorkspaceSpec| f.worktrees.foresee(spec).from;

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
    assert_eq!(PlainDirectory.foresee(&f.spec("a")).from, None);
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

/// The rules in the checkout are not those of the branch that the goal starts from.
#[test]
fn what_a_new_worktree_does_not_ignore_stays_out() {
    let mut f = fixture();
    run_git(&f.repo, &["branch", "old"]);
    commit_text(&f.repo, ".gitignore", "*.local\n:x/\n");
    write(&f.repo.join("x.local"), "");
    write(&f.repo.join(":x/y"), "");
    f.include("*.local\n:x/\n");
    let mut spec = f.spec("a");
    let (prepared, facts) = f.prepare(&spec);
    let dir = prepared.unwrap().dir;
    assert!(
        dir.join("x.local").exists() && dir.join(":x/y").exists(),
        "{facts:?}"
    );
    spec = f.spec("b");
    spec.base = Some("old".into());
    let (prepared, facts) = f.prepare(&spec);
    let dir = prepared.unwrap().dir;
    assert!(!dir.join("x.local").exists() && !dir.join(":x").exists());
    let why = "not ignored by git (it could get committed)";
    assert!(
        facts.contains(&Fact::Copied {
            paths: vec![],
            skipped: [":x", "x.local"]
                .map(|path| (path.into(), why.into()))
                .into(),
        })
    );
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
    assert_eq!(found, inspection(Some("pefleet/a"), 1));
    let error = f.worktrees.remove(&f.repo, &wt).unwrap_err();
    assert!(error.contains("untracked files"), "{error}");
    assert!(wt.join("draft").exists());
    fs::remove_file(wt.join("draft")).unwrap();
    run_git(&wt, &["switch", "-q", "--detach"]);
    assert_eq!(f.worktrees.inspect(&wt), inspection(None, 0));
    f.worktrees.remove(&f.repo, &wt).unwrap();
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
    let remove = || f.worktrees.remove(&f.repo, &wt);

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
    f.worktrees.remove(&f.repo, &wt).unwrap();
    f.worktrees.remove(&f.repo, &wt).unwrap();

    // Without an answer of git, nobody knows.
    let error = f.worktrees.remove(&f.t.join("elsewhere"), &wt).unwrap_err();
    assert!(error.contains("elsewhere"), "{error}");
    // Something else is there now.
    write(&wt.join("draft"), "");
    assert!(f.worktrees.remove(&f.repo, &wt).is_err());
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
    assert!(f.worktrees.remove(&f.repo, &wt).is_err() && wt.exists());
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
    assert_eq!((linked.prefix(), main.prefix()), ("sub".into(), "".into()));
    assert_eq!(linked.main_checkout(), Some(f.repo.clone()));
    let listed = |path: &Path, branch: Option<&str>| Listed {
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

    // git does not list the branch during a rebase
    assert_eq!(main.rebasing(), [""; 0]);
    commit_text(&f.repo, "README.txt", "from main");
    let rebase = ["-C", wt.to_str().unwrap(), "rebase", "main"];
    assert!(!f.git.succeeds(&rebase), "it has a conflict");
    assert_eq!(main.worktrees()[1], listed(&wt, None));
    assert_eq!(main.rebasing(), ["pefleet/a"]);
    assert_eq!(linked.rebasing(), ["pefleet/a"]);
}

#[test]
fn plain_directory_is_used_as_it_is() {
    let f = fixture();
    let spec = f.spec("a");
    let prepared = PlainDirectory.prepare(&spec, &mut |_| panic!("nothing to tell"));
    let (dir, worktree) = (f.repo.clone(), None);
    assert_eq!(prepared, Ok(Prepared { dir, worktree }));
    assert_eq!(PlainDirectory.inspect(&f.repo), None);
    PlainDirectory.remove(&f.repo, &f.repo).unwrap();
    assert!(f.repo.exists());
}

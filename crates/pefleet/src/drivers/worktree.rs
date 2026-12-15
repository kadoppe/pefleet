//! Where a worker works: a git worktree of its own, or the directory as it is.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::git::{Listed, Repo};
use super::include::{self, Include};
use super::leftovers::{self, Aside, Marks};
use super::program::{End, Program, Run, quoted};
use super::{
    Fact, Foresight, Inspection, Landed, Level, Look, Made, Obstacle, Predecessor, Prepared, Probe,
    Proof, StartsFrom, Tell, Work, Workspace, WorkspaceSpec, last_words, merges, version_in,
};

#[derive(Clone)]
pub struct Worktrees {
    pub git: Program,
    /// Where worktrees go. `None` is `<repository>.worktrees` next to the repository.
    pub root: Option<PathBuf>,
    /// Untracked files to copy into every new worktree, separated by colons.
    pub copy: String,
    /// More of them, by patterns
    pub include: Option<Include>,
    /// Start a goal that builds on several others from a merge of their results.
    pub merge_after: bool,
    /// Where goals start from if nothing else says so.
    pub base: String,
    /// A directory for short-lived files
    pub scratch: PathBuf,
    pub fetch_log: PathBuf,
    /// The time limit for getting the latest state of a remote branch.
    pub fetch_limit: Duration,
    /// The one for each question
    pub limit: Duration,
    /// The one for each call that changes something, and for finding untracked files and copying a directory of them.
    /// Single files are copied without a program, and nobody can end that.
    pub change_limit: Duration,
    /// Set when pefleet is told to end, to end that as well. It does not get the signals of pefleet.
    pub stop: Option<&'static AtomicBool>,
}

/// How long git may take to create a worktree, to merge into it, or to remove one. Everything else waits meanwhile. But a
/// large repository or a hook that downloads something can take many minutes, and if that was cut off, no goal could
/// start there.
pub const LIMIT: Duration = Duration::from_secs(30 * 60);

/// The reason with which a worktree is locked (`git worktree lock`) from its creation until everything is in it. So it
/// shows whether one is whole, however pefleet or git has ended, and nobody removes it by accident.
pub const UNFINISHED: &str = "pefleet is still preparing it";

/// A file beside what git knows about a worktree that says the same. git does not remove one that is locked, so this is
/// there during a removal. What is in it says what has happened, if somebody could still write that down.
const MARK: &str = "pefleet-unfinished";

/// How the message of a commit begins that merges a result into the starting point of a goal
const OUR_MERGE: &str = "pefleet: merge ";

/// Why a change by git did not come about
enum Failed {
    /// git has ended by itself, and has said this.
    Refused(String),
    /// It was ended, for this reason, and nobody knows how far it got.
    CutOff(String),
}

/// Without this, the setting of a user can hide untracked files, and git would delete them with a worktree.
const SHOW_ALL: [&str; 2] = ["-c", "status.showUntrackedFiles=normal"];

/// A commit to start from, and what people call it.
struct Start {
    commit: String,
    label: String,
}

impl Worktrees {
    fn repo<'a>(&'a self, dir: &'a Path) -> Repo<'a> {
        Repo {
            git: &self.git,
            dir,
        }
    }

    /// git with a time limit. In a [`Worktrees::patient`], that is its own, so that it also hears of a missing answer.
    fn for_questions(&self) -> Program {
        match self.git.patience {
            Some(_) => self.git.clone(),
            None => self.git.within(self.limit, &self.scratch),
        }
    }

    /// Both outputs of git in a directory, and whether it succeeded.
    fn git_in(&self, dir: &Path, args: &[&str]) -> (bool, String) {
        self.git.merged(&self.repo(dir).args(args))
    }

    /// The same, with this time limit for each question
    fn patient(&self, limit: Duration) -> Worktrees {
        Worktrees {
            git: self.git.within(limit, &self.scratch),
            ..self.clone()
        }
    }

    /// Fails if git has left a question of a [`Worktrees::patient`] without an answer. That looks like a no, and something
    /// wrong would follow from it: a goal would start without the results that it builds on.
    fn need_answers(&self, dir: &Path) -> Result<(), String> {
        match self.git.was_silent() {
            true => Err(format!(
                "git does not answer in {}. Find out what holds it up, then use continue",
                dir.display()
            )),
            false => Ok(()),
        }
    }

    /// Let git change something.
    fn change(
        &self,
        dir: &Path,
        args: &[&str],
        stop: Option<&'static AtomicBool>,
    ) -> Result<(), Failed> {
        let probe = Probe {
            scratch: &self.scratch,
            limit: self.change_limit,
            stop,
        };
        let (end, said) = self.git.change(&self.repo(dir).args(args), &probe);
        // The command, without the settings before it
        let at = args.iter().position(|arg| *arg == "worktree").unwrap_or(0);
        let words = if args[at] == "worktree" { 2 } else { 1 };
        let what = format!("`git {}`", args[at..][..words].join(" "));
        Err(match end {
            End::Exited(0) => return Ok(()),
            End::TimedOut => {
                let secs = self.change_limit.as_secs();
                Failed::CutOff(format!(
                    "{what} was not ready after {secs}s and was stopped"
                ))
            }
            End::Stopped => Failed::CutOff(format!("pefleet was stopped during {what}")),
            // git itself says no with 128, with 129 if it does not know an option, and with 255.
            End::Exited(code @ 130..=192) => {
                Failed::CutOff(format!("a signal has ended {what} (exit code {code})"))
            }
            End::Exited(_) | End::NoDirectory | End::ArgumentsTooLong => Failed::Refused(said),
        })
    }

    /// Where git keeps what it knows about a linked worktree, also if that one is gone. Fails if nobody can tell.
    fn record_of(&self, repo: &Path, place: &Path) -> Result<Option<PathBuf>, String> {
        let common = self.repo(repo).common();
        let common = common.ok_or_else(|| format!("git does not answer in {}", repo.display()))?;
        let dir = common.join("worktrees");
        let unreadable = |path: &Path, error| format!("cannot read {}: {error}", path.display());
        let all = match fs::read_dir(&dir) {
            Ok(all) => all,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(unreadable(&dir, error)),
        };
        let place = real(place);
        for entry in all {
            let record = entry.map_err(|error| unreadable(&dir, error))?.path();
            let Some(link) = read_if_there(&record.join("gitdir"))? else {
                continue;
            };
            let link = record.join(OsStr::from_bytes(link.trim_ascii_end()));
            if link.parent().is_some_and(|dir| real(dir) == place) {
                return Ok(Some(record));
            }
        }
        Ok(None)
    }

    /// Why a worktree is not whole, if it is not. Fails if nobody can tell.
    pub fn unfinished(&self, repo: &Path, place: &Path) -> Result<Option<String>, String> {
        let Some(record) = self.record_of(repo, place)? else {
            return Ok(None);
        };
        let story = read_if_there(&record.join(MARK))?;
        if story.is_none() && !is_locked_by_us(&record)? {
            return Ok(None);
        }
        let story = String::from_utf8_lossy(&story.unwrap_or_default()).into_owned();
        Ok(Some(match story.is_empty() {
            true => "pefleet has ended while git created or removed it, and git may still be at it"
                .into(),
            false => story,
        }))
    }

    /// Write down why a worktree is not whole. Without that, it is still known that it is not.
    fn tell_story(&self, repo: &Path, place: &Path, story: &str) {
        if let Ok(Some(record)) = self.record_of(repo, place) {
            let _ = fs::write(record.join(MARK), story);
        }
    }

    /// Create a worktree that counts as unfinished until [`Worktrees::finish`].
    fn add(&self, top: &Path, place: &Path, args: &[&str]) -> Result<(), String> {
        let add = ["worktree", "add", "--lock", "--reason", UNFINISHED];
        let made = self.change(top, &[&add, args].concat(), self.stop);
        made.map_err(|failed| match failed {
            // The name of the option is the same in every language.
            Failed::Refused(said) if said.contains("`reason'") => {
                "cannot create the worktree: this git is too old. pefleet needs 2.33 or later"
                    .into()
            }
            Failed::Refused(said) => format!("cannot create the worktree: {}", last_line(&said)),
            Failed::CutOff(why) => self.cut_off(top, place, &why),
        })
    }

    /// The reason for a person if the preparation of a worktree was cut off
    fn cut_off(&self, top: &Path, place: &Path, why: &str) -> String {
        self.tell_story(top, place, why);
        format!(
            "cannot create the worktree: {why}. Find out what it waited for, such as a hook or a slow disk, then use \
             continue"
        )
    }

    /// From now on, the worktree is whole.
    fn finish(&self, top: &Path, place: &Path) -> Result<(), String> {
        let unlock = ["worktree", "unlock", &place.to_string_lossy()];
        self.change(top, &unlock, None)
            .map_err(|failed| match failed {
                Failed::Refused(said) => {
                    format!("cannot unlock the worktree: {}", last_line(&said))
                }
                Failed::CutOff(why) => self.cut_off(top, place, &why),
            })
    }

    /// Remove a worktree. git refuses if there are uncommitted changes or untracked files. If this is cut off, what is
    /// left counts as unfinished. What the setup has left goes first.
    fn take_away(&self, repo: &Path, place: &Path, left: &Marks) -> Result<(), Failed> {
        let refused = |why: String| Failed::Refused(why);
        let record = self.record_of(repo, place).map_err(refused)?;
        let record = record.ok_or_else(|| {
            refused(format!(
                "git does not say what it knows about {}",
                place.display()
            ))
        })?;
        let mark = record.join(MARK);
        let locked = is_locked_by_us(&record).map_err(refused)?;
        let was_whole = !locked && !mark.exists();
        if !mark.exists() {
            fs::write(&mark, "")
                .map_err(|error| refused(format!("cannot write {}: {error}", mark.display())))?;
        }
        let path = place.to_string_lossy();
        // Nobody may end this early but the time limit: half a worktree is work for a person.
        if locked {
            self.change(repo, &["worktree", "unlock", &path], None)?;
        }
        let remove = [&SHOW_ALL[..], &["worktree", "remove", &path]].concat();
        let mut aside = Aside::default();
        let cleared = self.clear(place, left, &mut aside);
        let removed = cleared.and_then(|()| self.change(repo, &remove, None));
        if let Err(Failed::Refused(_)) = &removed {
            aside.put_back(&self.repo(place));
        }
        match &removed {
            // It looks before it begins, so nothing is missing.
            Err(Failed::Refused(_)) if was_whole => {
                let _ = fs::remove_file(&mark);
            }
            Err(Failed::CutOff(why)) if record.is_dir() => {
                let _ = fs::write(&mark, why);
            }
            _ => {}
        }
        removed
    }

    /// Put aside what the setup has left, so that git has no reason to refuse. With `--force`, it would not look any more,
    /// and something could be lost that somebody writes at this moment. If there is anything else, all of it stays.
    fn clear(&self, place: &Path, left: &Marks, aside: &mut Aside) -> Result<(), Failed> {
        if left.is_empty() {
            return Ok(());
        }
        let repo = self.repo(place);
        let found = leftovers::only(&repo, left).map_err(Failed::Refused)?;
        match found.filter(|found| !found.is_empty()) {
            Some(found) => aside.take(&repo, found, left).map_err(Failed::Refused),
            None => Ok(()),
        }
    }

    /// Where new worktrees of a repository go.
    pub fn root_of(&self, main: &Path) -> PathBuf {
        self.root.clone().unwrap_or_else(|| {
            let mut root = main.as_os_str().to_owned();
            root.push(".worktrees");
            root.into()
        })
    }

    /// If the ref is a branch of a remote (origin/main), get its latest state. A remote that cannot be
    /// reached does not stop the goal: it starts from the last known commit, and the log says so.
    ///
    /// Fails only if pefleet has been told to end: what was cut off says nothing about the remote.
    fn fetch(&self, top: &Path, reference: &str, tell: Tell) -> Result<(), String> {
        let remotes = match reference.contains('/') {
            true => self.repo(top).remotes(),
            false => Vec::new(),
        };
        let Some((remote, branch)) = remotes.iter().find_map(|remote| {
            let branch = reference.strip_prefix(remote.as_str())?.strip_prefix('/')?;
            Some((remote, branch))
        }) else {
            return Ok(());
        };
        let _ = fs::write(&self.fetch_log, "");
        let mut git = self.git.clone();
        // Nobody is there to enter a password.
        git.env
            .push(("GIT_TERMINAL_PROMPT".into(), Some("0".into())));
        let args = self.repo(top).args(&["fetch", "-q", remote, branch]);
        let end = Run {
            limit: self.fetch_limit,
            stop: self.stop,
            ..Run::new(&git, &args, &self.fetch_log)
        }
        .run();
        match end {
            End::Exited(0) => return Ok(()),
            End::Stopped => return Err(format!("stopped while fetching {reference}")),
            _ => {}
        }
        let log = fs::read(&self.fetch_log).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        let is_error = |line: &&str| {
            let line = line.to_lowercase();
            line.contains("fatal") || line.contains("error")
        };
        let why = log.lines().find(is_error).or(log.lines().last());
        let why = why.unwrap_or_default();
        let text = format!("cannot fetch {reference}, using the last known commit ({why})");
        tell(Fact::Log(Level::Warn, text));
        Ok(())
    }

    /// What a goal starts from. The first commit is the starting one, and the following ones are
    /// merged on top of it in order. Empty if the base does not exist.
    ///
    /// - The goal has a base: only that.
    /// - The goal builds on others: their results. For one that had to reach a step, that is the
    ///   commit at which it did. Work done after that is left out even if it has moved on, so the
    ///   starting point does not depend on when the goal starts. Goals without a branch are skipped.
    /// - Neither: the base of the setting.
    fn plan(&self, spec: &WorkspaceSpec, top: &Path, tell: Tell) -> Result<Vec<Start>, String> {
        let repo = self.repo(top);
        let mut starts: Vec<Start> = Vec::new();
        for (_, start) in self.results(spec, &repo) {
            if !starts.iter().any(|known| known.commit == start.commit) {
                starts.push(start);
            }
        }
        if starts.is_empty() {
            let label = self.base_of(spec).to_string();
            self.fetch(top, &label, tell)?;
            starts.extend(repo.commit(&label).map(|commit| Start { commit, label }));
        }
        Ok(starts)
    }

    /// The results that a goal builds on, each with its position in `after`. Those that are not there are left out.
    fn results(&self, spec: &WorkspaceSpec, repo: &Repo) -> Vec<(usize, Start)> {
        if own_base(spec).is_some() || self.merging_off(spec) {
            return Vec::new();
        }
        let result = |goal: &Predecessor| {
            let reached = goal.reached.as_ref().and_then(|reached| {
                let commit = repo.commit(&reached.commit)?;
                let label = format!("{}@{}", goal.branch, reached.step);
                Some(Start { commit, label })
            });
            reached.or_else(|| {
                let commit = repo.branch_tip(&goal.branch)?;
                let label = goal.branch.clone();
                Some(Start { commit, label })
            })
        };
        let all = spec.after.iter().enumerate();
        all.filter_map(|(at, goal)| Some((at, result(goal)?)))
            .collect()
    }

    /// Would there be results to merge if that were not switched off?
    fn merging_off(&self, spec: &WorkspaceSpec) -> bool {
        spec.after.len() > 1 && !self.merge_after
    }

    /// What a goal without a branch starts from, as far as it is there now
    fn starts_from(&self, spec: &WorkspaceSpec, top: &Path) -> StartsFrom {
        let repo = self.repo(top);
        let results = self.results(spec, &repo);
        if !results.is_empty() {
            return StartsFrom::Results(results.into_iter().map(|(at, _)| at).collect());
        }
        let base = match self.base_of(spec) {
            "HEAD" => repo.current_branch().unwrap_or_else(|| "HEAD".into()),
            base => base.into(),
        };
        let merging_off = own_base(spec).is_none() && self.merging_off(spec);
        StartsFrom::Base { base, merging_off }
    }

    /// The branch that the work is meant for, unless the goal knows it already.
    fn target_of(&self, spec: &WorkspaceSpec) -> Option<String> {
        let target = spec.target.clone();
        target.or_else(|| self.repo(&spec.cwd).target_from(self.base_of(spec)))
    }

    /// The worktree that the goal has already, if it is still there
    fn recorded(&self, spec: &WorkspaceSpec, listed: &[PathBuf]) -> Option<PathBuf> {
        let recorded = spec.recorded.clone();
        recorded.filter(|place| place.is_dir() && listed.contains(place))
    }

    /// How the goal gets its worktree in this place, or what is in the way
    fn way(
        &self,
        spec: &WorkspaceSpec,
        repo: &Repo,
        place: &Path,
        listed: &[PathBuf],
    ) -> Result<Way, Obstacle> {
        let (wt, branch) = (place.display(), &spec.branch);
        let in_the_way = |why, repair: &str| {
            let repair = repair.into();
            Err(Obstacle { why, repair })
        };
        if listed.iter().any(|known| known == place) {
            match self.unfinished(repo.dir, place) {
                Ok(None) => {}
                Ok(Some(_)) => return Ok(Way::Anew),
                Err(why) => return in_the_way(why, "see whether the disk is there"),
            }
            let current = self.repo(place).current_branch();
            let usable = match &current {
                Some(current) => current == branch || spec.may_stray,
                None => false,
            };
            return Ok(match usable {
                true => Way::Reuse,
                false => self.way_back(spec, place, current),
            });
        }
        if place.exists() {
            return in_the_way(
                format!("something else is in the place of the worktree: {wt}"),
                "look at what it is, and move it away",
            );
        }
        if repo.branch_tip(branch).is_some() {
            return Ok(Way::Continue);
        }
        if spec.adopted {
            // A new branch under the name of, say, an open pull request would be a trap.
            return in_the_way(
                format!("the branch {branch} was taken over, but it does not exist any more"),
                "create the branch again, or remove the goal",
            );
        }
        Ok(Way::Create)
    }

    /// The worktree is not on the branch of the goal, and has to be. Can it be switched without taking anything from
    /// somebody?
    fn way_back(&self, spec: &WorkspaceSpec, place: &Path, current: Option<String>) -> Way {
        let (wt, branch) = (place.display(), &spec.branch);
        let on = current.as_deref().unwrap_or("detached");
        let on = format!("the existing worktree is on another branch: {wt} ({on})");
        let switch = format!("switch it to {branch}, or remove it with `git worktree remove`");
        let (why, repair) = match current {
            None => (
                on,
                format!(
                    "see whether a branch has the commit that is checked out there, then {switch}"
                ),
            ),
            Some(from) if !spec.other_branches.contains(&from) => (
                format!("{on}. No step of the goal is known to have ended there"),
                format!("see who uses it, then {switch}"),
            ),
            Some(_) if self.repo(place).branch_tip(branch).is_none() => (
                format!("{on}, and there is no branch {branch} any more"),
                "create that branch again, or remove the goal".into(),
            ),
            Some(from) => match self.repo(place).changes() {
                Some(0) => {
                    let worktrees = self.repo(place).worktrees();
                    let mut holders = worktrees.iter();
                    let holder = holders.find(|known| known.branch.as_ref() == Some(branch));
                    let Some(holder) = holder else {
                        return Way::Back { from };
                    };
                    let holder = holder.path.display();
                    (
                        format!("{on}, and {branch} is in use in {holder}"),
                        format!("switch to another branch in {holder}"),
                    )
                }
                // After a switch that was cut off, they are no work of anybody.
                Some(changes) => (
                    format!("{on}, with uncommitted changes: {changes}"),
                    format!(
                        "commit them there, or remove them if `git diff {branch}` shows that they are only what a switch \
                         to {branch} has left behind"
                    ),
                ),
                None => (
                    format!("{on}, and git does not say whether everything is committed there"),
                    "see what `git status` says there".into(),
                ),
            },
        };
        Way::Elsewhere(Obstacle { why, repair })
    }

    /// Switch a worktree without uncommitted changes to the branch of its goal. If somebody changes a file at this very
    /// moment, git keeps that change or refuses.
    fn switch_back(&self, place: &Path, from: &str, branch: &str) -> Result<(), String> {
        // An ignored file can be in the way of one that the other branch has, and git would overwrite it.
        let switch = [
            "switch",
            "-q",
            "--no-guess",
            "--no-overwrite-ignore",
            branch,
        ];
        // Being told to end does not cut it off, because half a switch is work for a person.
        let why = match self.change(place, &switch, None) {
            Ok(()) => return Ok(()),
            // Only a hook has failed, after the switch.
            Err(Failed::Refused(_))
                if self.repo(place).current_branch().as_deref() == Some(branch) =>
            {
                return Ok(());
            }
            // The last line alone can be no more than "Aborting". The files that are in the way come before it.
            Err(Failed::Refused(said)) => {
                let lines = said.lines().map(str::trim).filter(|line| !line.is_empty());
                let lines: Vec<&str> = lines.collect();
                let rest = lines.len().saturating_sub(10);
                let first = lines[..lines.len() - rest].join(" ");
                match rest {
                    0 => first,
                    _ => format!("{first} (and {rest} more lines)"),
                }
            }
            Err(Failed::CutOff(why)) => why,
        };
        let wt = place.display();
        Err(format!(
            "cannot switch the worktree {wt} from {from} back to {branch}: {why}. To go on, put that right there, \
             without losing a file that you need, then use continue"
        ))
    }

    /// Does the start need a commit that merges the results of several goals?
    fn merges(&self, spec: &WorkspaceSpec) -> bool {
        own_base(spec).is_none() && spec.after.len() > 1 && self.merge_after
    }

    /// Is there something to start from, and is that about the branch or the worktree of this goal? This goes the way of
    /// `prepare`, but makes nothing and does not fetch.
    fn foresee_start(
        &self,
        spec: &WorkspaceSpec,
        top: &Path,
        main: &Path,
        worktrees: &[Listed],
    ) -> (Look, bool) {
        let repo = self.repo(top);
        let listed: Vec<PathBuf> = worktrees.iter().map(|known| known.path.clone()).collect();
        let place = self.recorded(spec, &listed).unwrap_or_else(|| {
            let root = self.root_of(main);
            root.canonicalize().unwrap_or(root).join(&spec.id)
        });
        // Without an ID it is about a goal that does not exist yet.
        let way = match spec.id.is_empty() {
            true => Ok(Way::Create),
            false => self.way(spec, &repo, &place, &listed),
        };
        match way {
            Err(obstacle) => return (Look::Obstacle(obstacle), true),
            Ok(Way::Elsewhere(obstacle)) => return (Look::Obstacle(obstacle), true),
            Ok(Way::Reuse | Way::Back { .. }) => return (Look::Fine(START.into()), true),
            Ok(Way::Anew) => {
                let look = match self.removable(main, &place, &Marks::new()) {
                    Ok(()) => Look::Fine(START.into()),
                    Err(why) => Look::obstacle(why, "then use `pefleet continue`"),
                };
                return (look, true);
            }
            Ok(Way::Continue) => {
                let branch = &spec.branch;
                let holds = |known: &&Listed| known.branch.as_ref() == Some(branch);
                let holder = worktrees.iter().find(holds);
                if holder.is_none() && !repo.rebasing().is_some_and(|all| all.contains(branch)) {
                    return (Look::Fine(START.into()), true);
                }
                let place = holder.map_or(top, |known| &known.path).display();
                let look = Look::obstacle(
                    format!(
                        "the branch {branch} is in use in {place}, and git gives it to only one worktree"
                    ),
                    "switch to another branch there",
                );
                return (look, true);
            }
            Ok(Way::Create) => {}
        }
        (self.foresee_base(spec, top), false)
    }

    /// Is there something to make a new branch from? This follows `plan`.
    fn foresee_base(&self, spec: &WorkspaceSpec, top: &Path) -> Look {
        let repo = self.repo(top);
        if own_base(spec).is_none() && !spec.after.is_empty() && !self.merging_off(spec) {
            return Look::Fine(START.into());
        }
        let base = self.base_of(spec);
        if repo.commit(base).is_some() {
            return Look::Fine(START.into());
        }
        let place = top.display();
        let of_remote = |remote: &String| {
            let branch = base.strip_prefix(remote.as_str());
            branch.is_some_and(|branch| branch.starts_with('/'))
        };
        if repo.remotes().iter().any(of_remote) {
            return Look::Unclear(format!(
                "{base} is not known in {place} yet. The first goal fetches it. See whether `git fetch` can"
            ));
        }
        if repo.commit("HEAD").is_none() {
            return Look::obstacle(
                format!("nothing has been committed in {place}, so there is nothing to start from"),
                "commit something, for example a README",
            );
        }
        let repair = match own_base(spec) {
            Some(_) => "set another base for the goal",
            None => "set PEFLEET_BASE to a branch that exists",
        };
        Look::obstacle(
            format!("there is no {base} in {place} to start from"),
            repair,
        )
    }

    fn base_of<'a>(&'a self, spec: &'a WorkspaceSpec) -> &'a str {
        own_base(spec).unwrap_or(&self.base)
    }

    /// If git has refused a worktree because another one uses the branch: what is in that one, and what a person can do.
    /// pefleet does nothing about it itself, because it can belong to another tool, which may still need it.
    fn about_holder(
        &self,
        spec: &WorkspaceSpec,
        top: &Path,
        place: &Path,
        refusal: &str,
    ) -> Option<String> {
        // With a limit of its own. If the holder does not answer, that must not hide why the goal cannot start.
        let mut git = self.git.within(self.limit, &self.scratch);
        // Somebody may be using git there at this moment.
        git.env
            .push(("GIT_OPTIONAL_LOCKS".into(), Some("0".into())));
        let asking = Worktrees {
            git,
            ..self.clone()
        };
        let repo = asking.repo(top);
        let listed = repo.worktrees();
        // In a rebase or a bisect, the list does not say which branch that is, but the refusal has the path.
        let others = || listed.iter().filter(|known| known.path != place);
        let has_branch = |known: &&Listed| known.branch.as_ref() == Some(&spec.branch);
        let is_named = |known: &&Listed| refusal.contains(&format!("'{}'", known.path.display()));
        let holder = others()
            .find(has_branch)
            .or_else(|| others().find(is_named))?;
        let dir = &holder.path;

        let gone = is_gone(dir);
        let changes = match gone {
            true => None,
            false => asking.repo(dir).changes(),
        };
        let files = match changes {
            _ if gone => "The directory of that worktree is gone".into(),
            Some(0) => "That worktree has no uncommitted changes".into(),
            Some(1) => "That worktree has 1 uncommitted or untracked file".into(),
            Some(n) => format!("That worktree has {n} uncommitted or untracked files"),
            None => "git does not say whether that worktree has uncommitted changes".into(),
        };
        let branch = holder.branch.as_deref();
        let head = holder.head.as_deref().unwrap_or("HEAD");
        let commits = match (repo.commits_only_on(head, branch), branch) {
            (Some(0), _) => "It has no commits that are nowhere else".into(),
            (Some(1), Some(_)) => {
                "It has 1 commit that is nowhere else, which stays on this branch".into()
            }
            (Some(n), Some(_)) => {
                format!("It has {n} commits that are nowhere else, which stay on this branch")
            }
            (Some(n), None) => format!("Commits there that no branch or tag has: {n}"),
            (None, _) => "git does not say whether it has commits that are nowhere else".into(),
        };

        let path = quoted(dir);
        let (lock, unlock) = match holder.locked {
            true => (
                "It is locked, and `git worktree list --verbose` may say why. ",
                format!("`git worktree unlock {path}` and "),
            ),
            false => ("", String::new()),
        };
        let remove = format!(
            "{unlock}`git worktree remove {path}`, which also deletes the files that git ignores"
        );
        // The main checkout, or the one that the goal starts from
        let has_to_stay = listed.first() == Some(holder) || dir == top;
        let advice = if has_to_stay {
            let end = match branch {
                Some(_) => "",
                None => "end the rebase or bisect there, and ",
            };
            format!("This checkout has to stay, so {end}switch to another branch there")
        } else if gone {
            format!("{lock}If it is not on a disk that is missing now, use {remove}")
        } else if branch.is_none() {
            format!(
                "{lock}It is in the middle of something, such as a rebase. End that there first. Then, if nobody works \
                 there, use {remove}"
            )
        } else if changes.is_none() {
            format!("{lock}Look at what is there. If nobody needs it, use {remove}")
        } else if changes != Some(0) {
            format!("{lock}If nobody works there, commit or delete these files, then use {remove}")
        } else if let Err(why) = match holder.locked {
            // Nobody has to hear of the lock twice, but of all that it would hide.
            true => asking.loses_nothing(top, dir, &Marks::new(), true),
            false => asking.removable(top, dir, &Marks::new()),
        } {
            // This works whatever is in there, and nothing is lost.
            format!(
                "{lock}Do not just remove it: {why}. If nobody works there, `git -C {path} switch --detach` frees the \
                 branch and leaves everything in place"
            )
        } else {
            format!("{lock}If nobody works there, use {remove}")
        };
        // Nobody may make a new branch for work that was taken over.
        let other_branch = match spec.adopted {
            true => "",
            false => {
                " Or set another `branch` for the goal in queue.json, which starts without the commits of this one."
            }
        };
        Some(format!(
            "{files}. {commits}. {advice}.{other_branch} Then use continue"
        ))
    }

    /// Continue from a branch whose worktree is gone.
    fn continue_branch(
        &self,
        spec: &WorkspaceSpec,
        top: &Path,
        place: &Path,
        tell: Tell,
    ) -> Result<(), String> {
        let wt = place.to_string_lossy();
        let branch = &spec.branch;
        // This can take a while and be cut short. Nothing is there yet then, so the next launch does it all again.
        let start = match spec.base_known {
            true => None,
            false => self.plan(spec, top, tell)?.into_iter().next(),
        };
        self.need_answers(top)?;
        self.add(top, place, &[&wt, branch]).map_err(|why| {
            match self.about_holder(spec, top, place, &why) {
                Some(more) => format!("{why}. {more}"),
                None => why,
            }
        })?;
        let text = format!("created the worktree {wt} from the existing branch {branch}");
        tell(Fact::Log(Level::Info, text));
        if let Some(first) = start
            && let Some(commit) = self.repo(place).merge_base("HEAD", &first.commit)
        {
            let label = None;
            tell(Fact::Base { commit, label });
        }
        Ok(())
    }

    /// Create the branch together with its worktree. With several predecessors, merge the remaining
    /// results in order. Conflicts are not resolved here: nothing of the new worktree stays, and a
    /// person has to decide.
    ///
    /// With something to merge, the branch comes last. Whoever finds it later takes it for a complete starting point.
    fn create_branch(
        &self,
        spec: &WorkspaceSpec,
        top: &Path,
        place: &Path,
        tell: Tell,
    ) -> Result<(), String> {
        let starts = self.plan(spec, top, tell)?;
        let Some((first, others)) = starts.split_first() else {
            let base = self.base_of(spec);
            return Err(format!("cannot resolve the starting commit: {base}"));
        };
        let (wt, branch) = (place.to_string_lossy(), &spec.branch);
        self.need_answers(top)?;
        let repo = self.repo(top);
        // git makes the branch first, so it can be there although the rest has failed. The next launch goes on with it, and
        // would not know where it comes from.
        let left = |commit: &str, label: &str, tell: Tell| {
            if repo.branch_tip(branch).as_deref() == Some(commit) {
                let (commit, label) = (commit.into(), Some(label.into()));
                tell(Fact::Base { commit, label });
            }
        };
        let add: &[&str] = match others {
            [] => &["-b", branch, &wt, &first.commit],
            _ => &["--detach", &wt, &first.commit],
        };
        if let Err(why) = self.add(top, place, add) {
            left(&first.commit, &first.label, tell);
            return Err(why);
        }
        let mut labels = first.label.clone();
        for Start { commit, label } in others {
            let message = format!("{OUR_MERGE}{label} into the base of {}", spec.id);
            let merge = ["merge", "--no-edit", "--no-verify", "-m", &message, commit];
            // This is not ended early, because half a merge cannot be told from the work of a person.
            let out = match self.change(place, &merge, None) {
                Ok(()) => {
                    labels = format!("{labels} + {label}");
                    continue;
                }
                Err(Failed::CutOff(why)) => return Err(self.cut_off(top, place, &why)),
                Err(Failed::Refused(out)) => out,
            };
            let why = self.conflicts(place).unwrap_or_else(|| last_line(&out));
            let _ = self.change(place, &["merge", "--abort"], None);
            let _ = self.take_away(top, place, &Marks::new());
            return Err(format!(
                "cannot combine the starting point: merging {label} into {labels} failed ({why}). \
                 Prepare a merged branch and set it as base"
            ));
        }
        let commit = self.repo(place).commit("HEAD").unwrap_or_default();
        self.need_answers(place)?;
        if !others.is_empty() {
            let switched = self.change(place, &["switch", "-q", "-c", branch], None);
            if let Err(failed) = switched {
                left(&commit, &labels, tell);
                return Err(match failed {
                    Failed::Refused(out) => {
                        let _ = self.take_away(top, place, &Marks::new());
                        format!("cannot create the branch {branch}: {}", last_line(&out))
                    }
                    Failed::CutOff(why) => self.cut_off(top, place, &why),
                });
            }
        }
        let label = Some(labels.clone());
        tell(Fact::Base { commit, label });
        let text = format!("created the worktree {wt} (branch {branch}, from {labels})");
        tell(Fact::Log(Level::Info, text));
        Ok(())
    }

    /// The first files with a conflict, for a message.
    fn conflicts(&self, place: &Path) -> Option<String> {
        let args = ["diff", "--name-only", "--diff-filter=U"];
        let files = self.git.stdout(&self.repo(place).args(&args));
        let files: String = files.lines().take(3).map(|f| format!("{f} ")).collect();
        // The names come twice, which is a known mistake in the text.
        (!files.is_empty()).then(|| format!("conflicts: {}{files}", files.trim_end_matches(' ')))
    }

    /// A worktree contains only tracked files. Local settings, installed packages and other untracked
    /// files that the work needs are copied from the original checkout, if the user lists them or has allowed a
    /// file that does. A file that cannot be copied stops nothing, and this fails only if the copying was cut off.
    fn supply(
        &self,
        spec: &WorkspaceSpec,
        top: &Path,
        place: &Path,
        tell: Tell,
    ) -> Result<(), String> {
        let mut wishes: Vec<Wish> = Vec::new();
        wishes.extend(self.included(top, tell).into_iter().map(|path| Wish {
            path,
            by_pattern: true,
        }));
        let setting = self.copy.split([':', '\n']);
        let own = spec.copy.iter().flat_map(|path| path.split('\n'));
        for path in setting.chain(own).map(|path| path.trim_end_matches('/')) {
            let path = PathBuf::from(path);
            if path.to_string_lossy().trim().is_empty() {
                continue;
            }
            match wishes.iter_mut().find(|wish| wish.path == path) {
                // It counts as theirs.
                Some(wish) => wish.by_pattern = false,
                None => wishes.push(Wish {
                    path,
                    by_pattern: false,
                }),
            }
        }
        if wishes.is_empty() {
            return Ok(());
        }
        let (mut copied, mut skipped) = (Told::default(), Told::default());
        let mut skip = |wish: &Wish, why: &str, tell: Tell| {
            let path = wish.shown();
            let text = format!("untracked file not copied: {path} ({why})");
            if skipped.add(wish, (path, why.to_string())) {
                tell(Fact::Log(Level::Warn, text));
            }
        };
        let checks = wishes.iter().map(|wish| self.check(wish, top, place));
        let checks: Vec<_> = checks.collect();
        let possible = wishes.iter().zip(&checks);
        let possible = possible.filter_map(|(wish, check)| check.is_ok().then_some(wish));
        let possible: Vec<&Wish> = possible.collect();
        let mut judged = self.judge(&possible, top, place).into_iter();
        let mut fine = Vec::new();
        for (wish, check) in wishes.iter().zip(checks) {
            match check.and_then(|()| judged.next().unwrap_or(Err(NOT_IGNORED_THERE))) {
                Ok(()) => fine.push(wish),
                Err(why) => skip(wish, why, tell),
            }
        }
        // What is in a directory that is copied comes with it.
        let paths: BTreeSet<&Path> = fine.iter().map(|wish| &*wish.path).collect();
        let comes_along = |wish: &Wish| wish.path.ancestors().skip(1).any(|it| paths.contains(it));
        for wish in fine.iter().filter(|wish| !comes_along(wish)) {
            let path = wish.bare();
            match self.copy(&top.join(path), &place.join(path)) {
                Ok(()) => {
                    copied.add(wish, wish.shown());
                }
                Err(Failed::Refused(why)) => skip(wish, &why, tell),
                Err(Failed::CutOff(why)) => return Err(self.cut_off(top, place, &why)),
            }
        }
        if skipped.more > 0 {
            let text = format!("untracked files not copied: {} more", skipped.more);
            tell(Fact::Log(Level::Warn, text));
        }
        let mut list = copied.list.join(", ");
        if copied.more > 0 {
            list += &format!(" and {} more", copied.more);
        }
        tell(Fact::Copied {
            paths: copied.list,
            skipped: skipped.list,
        });
        if !list.is_empty() {
            let text = format!("copied untracked files into the worktree: {list}");
            tell(Fact::Log(Level::Info, text));
        }
        Ok(())
    }

    fn copy(&self, from: &Path, to: &Path) -> Result<(), Failed> {
        let refused = |why: &str| Err(Failed::Refused(why.into()));
        // Where the file system ignores case, another wish can have brought it.
        if to.symlink_metadata().is_ok() {
            return refused(IN_PLACE);
        }
        let made = to
            .parent()
            .is_some_and(|dir| fs::create_dir_all(dir).is_ok());
        // With thousands of files, a process for each takes long.
        let copied = match from.symlink_metadata() {
            Ok(about) if about.is_file() => copy_file(from, to).is_ok(),
            _ => {
                let probe = Probe {
                    scratch: &self.scratch,
                    limit: self.change_limit,
                    stop: self.stop,
                };
                let args = ["-Rp".as_ref(), from.as_os_str(), to.as_os_str()];
                let what = from.display();
                match Program::new("cp").finish(&args, &probe) {
                    End::TimedOut => {
                        let secs = self.change_limit.as_secs();
                        let why =
                            format!("copying {what} was not ready after {secs}s and was stopped");
                        return Err(Failed::CutOff(why));
                    }
                    End::Stopped => {
                        let why = format!("pefleet was stopped while it copied {what}");
                        return Err(Failed::CutOff(why));
                    }
                    end => end == End::Exited(0),
                }
            }
        };
        match made && copied {
            true => Ok(()),
            false => refused("copying failed"),
        }
    }

    /// What the patterns name in this checkout. They are meant for one repository, and a goal can be in another one.
    fn included(&self, top: &Path, tell: Tell) -> Vec<PathBuf> {
        let Some(include) = &self.include else {
            return Vec::new();
        };
        // As text, because the record of what was allowed is JSON
        let same = |repo: PathBuf| repo.to_string_lossy() == include.repo.to_string_lossy();
        if !self.repo(top).common().is_some_and(same) {
            return Vec::new();
        }
        let found = include::to_copy(self.repo(top), &include.patterns, &include.never);
        found.unwrap_or_else(|why| {
            let patterns = include.patterns.display();
            let why = last_words(&why);
            let text =
                format!("cannot tell which files match {patterns}, so none is copied ({why})");
            tell(Fact::Log(Level::Warn, text));
            Vec::new()
        })
    }

    fn check(&self, wish: &Wish, top: &Path, place: &Path) -> Result<(), &'static str> {
        let path = &wish.path;
        if path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
            return Err("points outside the repository");
        }
        if path.starts_with(".git") {
            return Err("belongs to git");
        }
        if top.join(path).symlink_metadata().is_err() {
            return Err("not in the original checkout");
        }
        // Otherwise the worker could commit the copy. For a pattern, git has just said so.
        let ignored = || {
            let mut args = self.repo(top).args(&["check-ignore", "-q", "--"]);
            args.push(path.into());
            self.git.succeeds(&args)
        };
        if !wish.by_pattern && !ignored() {
            return Err(NOT_IGNORED);
        }
        if place.join(path).symlink_metadata().is_ok() {
            return Err(IN_PLACE);
        }
        let mut above = path.ancestors().skip(1);
        if above.any(|dir| dir != Path::new("") && place.join(dir).is_symlink()) {
            return Err("behind a link in the worktree");
        }
        Ok(())
    }

    /// Does git ignore them in the new worktree too? Its branch can have other rules than the original checkout.
    ///
    /// A directory has to be there for the question. Going by the name alone, git also says yes for `cache/*`, and
    /// then a rule such as `!cache/.env` can take back what is in it. If the directory itself is ignored, no rule can.
    fn judge(&self, wishes: &[&Wish], top: &Path, place: &Path) -> Vec<Result<(), &'static str>> {
        // Rules count as soon as they are copied, and git is asked about the other paths before that. Those that take
        // something back do nothing only in a directory that is ignored itself.
        let risky = |wish: &&Wish| wish.is_rules() && takes_back(&top.join(wish.bare()));
        let subjects = wishes.iter().map(|wish| match risky(wish) {
            true => (*wish, wish.bare().parent().unwrap_or(wish.bare()), true),
            false => (*wish, wish.bare(), false),
        });
        let subjects: Vec<(&Wish, &Path, bool)> = subjects.collect();
        let mut made = Vec::new();
        for (_, path, _) in &subjects {
            let from = top.join(path).symlink_metadata();
            if !from.is_ok_and(|about| about.is_dir()) {
                continue;
            }
            let dirs: Vec<&Path> = path.ancestors().collect();
            for dir in dirs.into_iter().rev().map(|dir| place.join(dir)) {
                if fs::create_dir(&dir).is_ok() {
                    made.push(dir);
                }
            }
        }
        let repo = self.repo(place);
        // There can be thousands of them.
        let by_pattern = subjects.iter().filter(|(wish, ..)| wish.by_pattern);
        let by_pattern: Vec<&Path> = by_pattern.map(|(_, path, _)| *path).collect();
        let mut ignored = BTreeSet::new();
        if !by_pattern.is_empty() {
            ignored.extend(repo.ignores(&by_pattern));
        }
        let answers = subjects.iter().map(|(wish, path, risky)| {
            // One at a time, because git gives up at a path that it cannot judge. And in an argument, git composes
            // the letters of a name on macOS, as `git status` does. The names for patterns are from git itself.
            let answer = match wish.by_pattern {
                true => Some(ignored.contains(*path)),
                false => repo.is_ignored(&Path::new(".").join(path)),
            };
            match answer {
                Some(true) => Ok(()),
                _ if *risky => Err(TAKES_BACK),
                Some(false) => Err(NOT_IGNORED_THERE),
                None => Err("git cannot tell whether the new worktree ignores it"),
            }
        });
        let answers = answers.collect();
        for dir in made.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        answers
    }

    /// What [`Workspace::removable`] asks, without a word about a worktree that is not whole
    fn loses_nothing(
        &self,
        repo: &Path,
        dir: &Path,
        left: &Marks,
        unfinished: bool,
    ) -> Result<(), String> {
        let git = &self.for_questions();
        let asked = Repo { git, dir: repo };
        let listed = asked.worktrees();
        // It has at least the main checkout. Without an answer, nobody knows what would be lost.
        if listed.is_empty() {
            let repo = repo.display();
            return Err(format!("git does not list the worktrees of {repo}"));
        }
        let place = real(dir);
        match listed.iter().find(|listed| real(&listed.path) == place) {
            // It is gone, and nobody has worked there.
            Some(_) if unfinished && is_gone(dir) => return Ok(()),
            Some(Listed { locked: true, .. }) if !unfinished => {
                return Err("it is locked (git worktree lock)".into());
            }
            Some(Listed {
                branch: None, head, ..
            }) => {
                let head = head.as_deref().unwrap_or_default();
                let is_kept =
                    asked.is_on_a_ref(head) || unfinished && only_our_merges(&asked, head);
                if !is_kept {
                    let short = head.get(..7).unwrap_or(head);
                    return Err(format!(
                        "its HEAD is detached at {short}, and git finds no branch or tag with that commit"
                    ));
                }
            }
            None if is_gone(dir) => return Ok(()),
            None => return Err(format!("{} is not a worktree", dir.display())),
            _ => {}
        }
        let paths = listed.iter().map(|listed| real(&listed.path));
        let mut inside = paths.filter(|path| *path != place && path.starts_with(&place));
        if let Some(other) = inside.next() {
            let other = other.display();
            return Err(format!("there is another worktree inside: {other}"));
        }
        if is_gone(dir) {
            return Ok(());
        }
        let (worktree, shown) = (Repo { git, dir }, dir.display());
        // Otherwise git would speak about a repository around it.
        if unfinished && is_gone(&dir.join(".git")) {
            return Err("its .git is missing".into());
        }
        let hidden = worktree.hidden_files();
        let hidden = hidden.ok_or_else(|| format!("git does not list the files of {shown}"))?;
        if let Some(file) = hidden.first() {
            let file = file.display();
            return Err(format!(
                "git was told not to show changes in {file} (skip-worktree or assume-unchanged)"
            ));
        }
        if worktree.has_submodules() {
            return Err("git does not remove a worktree with initialised submodules".into());
        }
        let status = ["status", "--porcelain", "--ignore-submodules=none"];
        match git.merged(&worktree.args(&[&SHOW_ALL[..], &status].concat())) {
            (true, changes) if changes.is_empty() => Ok(()),
            (true, _) => {
                let only_left = !left.is_empty() && leftovers::only(&worktree, left)?.is_some();
                match only_left {
                    true => Ok(()),
                    false => Err(format!("uncommitted or untracked files in {shown}")),
                }
            }
            (false, out) => Err(last_line(&out)),
        }
    }

    /// What [`Workspace::foresee`] says. This is for a [`Worktrees::patient`].
    fn foresee_now(&self, spec: &WorkspaceSpec) -> Foresight {
        if !spec.cwd.is_dir() {
            return no_directory(&spec.cwd).into();
        }
        let cwd = self.repo(&spec.cwd);
        let places = cwd.toplevel().and_then(|top| {
            let worktrees = self.repo(&top).worktrees();
            let main = worktrees.first()?.path.clone();
            Some((top, main, worktrees))
        });
        let Some((top, main, worktrees)) = places else {
            let place = spec.cwd.display();
            if self.git.was_silent() {
                return Look::Unclear(format!("git does not answer in {place}")).into();
            }
            let (_, why) = self.git_in(&spec.cwd, &["rev-parse", "--show-toplevel"]);
            return Look::obstacle(
                format!("no repository with files to work on: {place} ({})", why.lines().next().unwrap_or_default()),
                "run `git init` there and commit something, or set PEFLEET_WORKTREE=0 to work without worktrees",
            )
            .into();
        };
        let (start, own) = self.foresee_start(spec, &top, &main, &worktrees);
        let from = match &start {
            Look::Obstacle(_) => None,
            _ if own => Some(StartsFrom::Own),
            _ => Some(self.starts_from(spec, &top)),
        };
        let target = self
            .target_of(spec)
            .filter(|target| !target.is_empty())
            .ok_or_else(|| match self.base_of(spec) {
                // `prepare` does not look again.
                _ if spec.target.is_some() => {
                    "there was no branch to aim at when the goal first got its worktree".into()
                }
                "HEAD" => format!("no branch is checked out in {}", top.display()),
                base => format!("{base} is not a branch"),
            });
        let cannot_commit = cwd.identity().err().map(|why| Obstacle {
            why: format!(
                "git does not know who commits in {}: {}",
                top.display(),
                last_words(&why)
            ),
            repair: "git config --global user.name \"Your Name\", and the same with user.email"
                .into(),
        });
        Foresight {
            target: matches!(start, Look::Fine(_)).then_some(target),
            start,
            own,
            cannot_commit,
            merges: self.merges(spec),
            from,
        }
    }

    /// Prepare the place of a goal. This is for a [`Worktrees::patient`].
    fn prepare_now(&self, spec: &WorkspaceSpec, tell: Tell) -> Result<Prepared, String> {
        let cwd = self.repo(&spec.cwd);
        let not_git = || {
            let cwd = spec.cwd.display();
            format!(
                "not a git repository: {cwd} (set PEFLEET_WORKTREE=0 to work without worktrees)"
            )
        };
        let (top, prefix) = cwd.toplevel_and_prefix().ok_or_else(not_git)?;
        let repo = self.repo(&top);
        let list = || -> Vec<PathBuf> { repo.worktrees().into_iter().map(|w| w.path).collect() };
        let listed = list();
        let main = listed.first().cloned().ok_or_else(not_git)?;
        let find = |listed: &[PathBuf]| {
            let place = match self.recorded(spec, listed) {
                Some(place) => place,
                None => {
                    let root = self.root_of(&main);
                    let made = fs::create_dir_all(&root).and_then(|()| root.canonicalize());
                    let failed = |_| {
                        let root = root.display();
                        format!("cannot create the directory for worktrees: {root}")
                    };
                    made.map_err(failed)?.join(&spec.id)
                }
            };
            let way = self.way(spec, &repo, &place, listed);
            self.need_answers(&top)?;
            Ok::<_, String>((way.map_err(|obstacle| obstacle.why)?, place))
        };
        let (mut way, mut place) = find(&listed)?;
        if matches!(way, Way::Anew) {
            self.remove(&main, &place, &Marks::new())
                .map_err(|why| format!("{why}, and use continue"))?;
            let text = format!("removed an unfinished worktree: {}", place.display());
            tell(Fact::Log(Level::Info, text));
            (way, place) = find(&list())?;
        }

        let (wt, branch) = (place.display(), &spec.branch);
        let fresh = match way {
            Way::Reuse => {
                let text = format!("reusing the existing worktree {wt}");
                tell(Fact::Log(Level::Info, text));
                false
            }
            Way::Back { from } => {
                self.switch_back(&place, &from, branch)?;
                let text = format!(
                    "reusing the existing worktree {wt}, switched back from {from} to {branch}"
                );
                tell(Fact::Log(Level::Info, text));
                false
            }
            Way::Elsewhere(Obstacle { why, repair }) => {
                return Err(format!("{why}. To go on, {repair}, then use continue"));
            }
            Way::Continue => {
                self.continue_branch(spec, &top, &place, tell)?;
                true
            }
            Way::Create => {
                self.create_branch(spec, &top, &place, tell)?;
                true
            }
            // Somebody else is at it.
            Way::Anew => return Err(format!("the worktree is still unfinished: {wt}")),
        };

        let target = self.target_of(spec).unwrap_or_default();
        self.need_answers(&top)?;
        tell(Fact::Target(target));
        // Copy only into a new worktree. A reused one may hold unfinished work.
        if fresh {
            // In a large checkout, it takes long to find the files.
            let patient = self.patient(self.change_limit);
            patient.supply(spec, &top, &place, tell)?;
            patient.need_answers(&top)?;
            self.finish(&top, &place)?;
        }
        let dir = if prefix.is_empty() {
            place.clone()
        } else {
            place.join(&prefix)
        };
        if !dir.is_dir() {
            return Err(format!(
                "the working directory does not exist in the worktree: {prefix}"
            ));
        }
        Ok(Prepared {
            dir,
            worktree: Some(Made {
                path: place,
                branch: branch.clone(),
                repo: main,
                fresh,
            }),
        })
    }
}

const TAKES_BACK: &str = "has rules with `!` (git could stop ignoring other copied files)";
const NOT_IGNORED: &str = "not ignored by git (it could get committed)";
const NOT_IGNORED_THERE: &str = "not ignored by git on the branch of the new worktree (it could get committed; \
                                 a line in .git/info/exclude counts for every branch)";
const IN_PLACE: &str = "already in the worktree";

/// Does a file with rules for git take any of them back? Also if nobody can tell.
fn takes_back(rules: &Path) -> bool {
    fs::read(rules).map_or(true, |rules| {
        let rules = rules.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&rules);
        rules
            .split(|byte| *byte == b'\n')
            .any(|line| line.starts_with(b"!"))
    })
}

/// With its permissions and the time of its last change
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let changed = from.metadata()?.modified()?;
    fs::copy(from, to)?;
    File::open(to)?.set_modified(changed)
}

/// Something to copy into a new worktree, from the top of the repository
struct Wish {
    path: PathBuf,
    /// Or did the person name it?
    by_pattern: bool,
}

impl Wish {
    /// Without a slash at its end. `cp` can take `a/` for what is in `a`.
    fn bare(&self) -> &Path {
        let path = self.path.as_os_str().as_bytes();
        Path::new(OsStr::from_bytes(path.strip_suffix(b"/").unwrap_or(path)))
    }

    /// Is it a file with rules for git?
    fn is_rules(&self) -> bool {
        let name = self.path.file_name();
        name.is_some_and(|name| name.eq_ignore_ascii_case(".gitignore"))
    }

    fn shown(&self) -> String {
        let path = self.path.to_string_lossy();
        path.trim_end_matches('/').into()
    }
}

/// What is written down. A pattern can match thousands of files, and the queue is written often.
struct Told<T> {
    list: Vec<T>,
    by_pattern: usize,
    /// How many are not in the list
    more: usize,
}

const MOST_BY_PATTERN: usize = 100;

impl<T> Default for Told<T> {
    fn default() -> Self {
        Told {
            list: Vec::new(),
            by_pattern: 0,
            more: 0,
        }
    }
}

impl<T> Told<T> {
    /// Is there room for it?
    fn add(&mut self, wish: &Wish, what: T) -> bool {
        self.by_pattern += usize::from(wish.by_pattern);
        let room = !wish.by_pattern || self.by_pattern <= MOST_BY_PATTERN;
        match room {
            true => self.list.push(what),
            false => self.more += 1,
        }
        room
    }
}

impl Workspace for Worktrees {
    fn root(&self, cwd: &Path) -> PathBuf {
        self.root_of(cwd)
    }

    fn look(&self, probe: &Probe) -> Option<Look> {
        Some(match self.git.limited(&["--version"], probe) {
            (End::Exited(0), answer) => {
                let version = version_in(&answer).unwrap_or_default();
                Look::Fine(format!("git {version}").trim_end().into())
            }
            // On macOS there is a git that only asks for the installation of the real one.
            (_, answer) => Look::obstacle(
                format!("git does not work: {}", last_words(&answer)),
                "install git, so that `git --version` works",
            ),
        })
    }

    fn foresee(&self, spec: &WorkspaceSpec, probe: &Probe) -> Foresight {
        // Not with the scratch directory of the settings: before `init`, it does not exist.
        let patient = Worktrees {
            git: self.git.within(probe.limit, probe.scratch),
            scratch: probe.scratch.into(),
            limit: probe.limit,
            ..self.clone()
        };
        let found = patient.foresee_now(spec);
        match patient.git.was_silent() {
            // What was made of a missing answer says nothing.
            true => {
                let (secs, dir) = (probe.limit.as_secs(), spec.cwd.display());
                Look::Unclear(format!("git did not answer within {secs}s in {dir}")).into()
            }
            false => found,
        }
    }

    /// An existing worktree is used as it is, so that unfinished work is not lost. The recorded one
    /// comes first: it may be somewhere else, because it was taken over or the setting for the place
    /// has changed. But nobody has worked in one whose creation or removal was cut off, so if nothing would be lost, it is
    /// made anew.
    fn prepare(&self, spec: &WorkspaceSpec, tell: Tell) -> Result<Prepared, String> {
        let patient = self.patient(self.limit);
        let prepared = patient.prepare_now(spec, tell);
        // What was made of a missing answer says nothing.
        prepared.map_err(|why| patient.need_answers(&spec.cwd).err().unwrap_or(why))
    }

    fn inspect(&self, dir: &Path) -> Result<Option<Inspection>, String> {
        let git = &self.for_questions();
        let repo = Repo { git, dir };
        let (branch, uncommitted) = match repo.hear_branch_and_changes() {
            Ok(found) => found,
            // There is nothing to commit in a directory that is gone.
            Err(_) if !dir.exists() => (None, 0),
            Err(why) => return Err(why),
        };
        Ok(Some(Inspection {
            branch,
            uncommitted,
        }))
    }

    /// git does the removal, without --force: it refuses if there are uncommitted changes or untracked
    /// files. Those that the setup has left are put aside before that. What it does not mind is looked for first: commits that only a detached HEAD holds, changes that git
    /// was told not to show, and other worktrees in an ignored directory of this one.
    ///
    /// A worktree that is gone, and that git does not list any more, counts as removed: pefleet may have
    /// died before it could write that down.
    fn removable(&self, repo: &Path, dir: &Path, left: &Marks) -> Result<(), String> {
        let patient = Worktrees {
            git: self.for_questions(),
            ..self.clone()
        };
        let unfinished = match patient.unfinished(repo, dir) {
            Ok(unfinished) => unfinished,
            Err(why) => {
                let lost = self.loses_nothing(repo, dir, left, false);
                return Err(lost.err().unwrap_or(why));
            }
        };
        let safe = self.loses_nothing(repo, dir, left, unfinished.is_some());
        safe.map_err(|why| match &unfinished {
            None => why,
            Some(story) => {
                let dir = dir.display();
                format!(
                    "{dir} is no whole worktree: {story}. pefleet does not delete what is left ({why}). See whether \
                     something in it is of use, then delete this directory yourself"
                )
            }
        })
    }

    fn remove(&self, repo: &Path, dir: &Path, left: &Marks) -> Result<(), String> {
        let why_not = || self.removable(repo, dir, left).err();
        self.removable(repo, dir, left)?;
        let place = real(dir);
        let git = &self.for_questions();
        // It may be gone already, see above. Without an answer, nobody knows.
        let has_gone = || {
            let listed = Repo { git, dir: repo }.worktrees();
            let is_listed = listed.iter().any(|listed| real(&listed.path) == place);
            is_gone(dir) && !listed.is_empty() && !is_listed
        };
        if has_gone() {
            return Ok(());
        }
        // git looks once more for uncommitted changes and untracked files.
        match self.patient(self.limit).take_away(repo, dir, left) {
            Ok(()) => Ok(()),
            // A person was faster.
            Err(_) if has_gone() => Ok(()),
            // git gives the advice to use --force here.
            Err(Failed::Refused(out)) => Err(why_not().unwrap_or(last_line(&out))),
            // The next look says the same, so a person hears of it once.
            Err(Failed::CutOff(why)) => Err(why_not().unwrap_or(why)),
        }
    }

    fn landed(&self, repo: &Path, works: &[Work]) -> Result<Vec<Result<Landed, String>>, String> {
        // Every round asks, so a disk that does not answer must not hold up the other goals for good.
        let git = self.git.within(Duration::from_secs(30), &self.scratch);
        merges::landed(
            &Repo {
                git: &git,
                dir: repo,
            },
            works,
        )
    }

    fn delete_branch(&self, repo: &Path, proof: &Proof, note: &str) -> Result<bool, String> {
        let git = self.git.within(merges::LIMIT, &self.scratch);
        merges::delete_branch(
            &Repo {
                git: &git,
                dir: repo,
            },
            proof,
            note,
        )
    }
}

fn own_base(spec: &WorkspaceSpec) -> Option<&str> {
    spec.base.as_deref().filter(|base| !base.is_empty())
}

/// How a goal gets its worktree
enum Way {
    /// It is there already.
    Reuse,
    /// It is there, on another branch that the goal has worked on, with nothing uncommitted.
    Back {
        from: String,
    },
    /// It is there, on another branch, and only a person can tell what that means.
    Elsewhere(Obstacle),
    /// Its branch is.
    Continue,
    Create,
    /// It is there, but not whole. It has to go first.
    Anew,
}

/// What `foresee` calls the thing that it has found
const START: &str = "starting point";

fn no_directory(dir: &Path) -> Look {
    let why = format!("the working directory does not exist: {}", dir.display());
    Look::obstacle(why, "create it, or give the goal another cwd")
}

fn is_locked_by_us(record: &Path) -> Result<bool, String> {
    let reason = read_if_there(&record.join("locked"))?;
    Ok(reason.is_some_and(|reason| reason.trim_ascii_end() == UNFINISHED.as_bytes()))
}

/// `None` only if there is certainly no such file.
fn read_if_there(file: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(file) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot read {}: {error}", file.display())),
    }
}

/// Are the commits that no branch or tag has only those that pefleet makes before there is a branch? The next launch
/// makes them again.
fn only_our_merges(repo: &Repo, head: &str) -> bool {
    let others = ["--not", "--branches", "--remotes", "--tags"];
    let log = [&["log", "--format=%p %s", head], &others[..]].concat();
    let (known, commits) = repo.git.output(&repo.args(&log));
    let is_ours = |line: &str| {
        // The parents, then the message
        let message = line.split_once(OUR_MERGE);
        message.is_some_and(|(parents, _)| parents.split_whitespace().count() == 2)
    };
    known && !commits.is_empty() && commits.lines().all(is_ours)
}

/// The path without symbolic links, also if its last part does not exist.
fn real(path: &Path) -> PathBuf {
    let parent = || Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?));
    let real = path.canonicalize().ok().or_else(parent);
    real.unwrap_or_else(|| path.into())
}

/// Is there certainly nothing at this path? Not being able to look is no answer.
fn is_gone(path: &Path) -> bool {
    let found = path.symlink_metadata();
    found.is_err_and(|error| error.kind() == ErrorKind::NotFound)
}

fn last_line(out: &str) -> String {
    out.lines().last().unwrap_or_default().into()
}

/// The directory as it is, shared with whoever else uses it.
pub struct PlainDirectory;

impl Workspace for PlainDirectory {
    fn root(&self, cwd: &Path) -> PathBuf {
        cwd.into()
    }

    fn look(&self, _probe: &Probe) -> Option<Look> {
        None
    }

    fn foresee(&self, spec: &WorkspaceSpec, _probe: &Probe) -> Foresight {
        match spec.cwd.is_dir() {
            true => Look::Fine("working directory".into()).into(),
            false => no_directory(&spec.cwd).into(),
        }
    }

    fn prepare(&self, spec: &WorkspaceSpec, _tell: Tell) -> Result<Prepared, String> {
        Ok(Prepared {
            dir: spec.cwd.clone(),
            worktree: None,
        })
    }

    fn inspect(&self, _dir: &Path) -> Result<Option<Inspection>, String> {
        Ok(None)
    }

    fn removable(&self, _repo: &Path, _dir: &Path, _left: &Marks) -> Result<(), String> {
        Ok(())
    }

    fn remove(&self, _repo: &Path, _dir: &Path, _left: &Marks) -> Result<(), String> {
        Ok(())
    }

    fn landed(&self, _repo: &Path, _works: &[Work]) -> Result<Vec<Result<Landed, String>>, String> {
        Err("there are no branches".into())
    }

    fn delete_branch(&self, _repo: &Path, _proof: &Proof, _note: &str) -> Result<bool, String> {
        Ok(false)
    }
}

//! Where the state is. In a git repository there is one queue: `.pefleet` in the main checkout, or the place that
//! `git config pefleet.home` names. pefleet works as if it had been started at the top of the main checkout, and
//! only the paths that a person types start where they are.
//!
//! `PEFLEET_HOME` switches this off, and outside of a repository there is nothing to find. Then everything starts
//! at the current directory. In a [`Sandbox`], it is the same, and the queue is in there.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::drivers::Obstacle;
use crate::drivers::git::{self, ABOUT_ANOTHER, Repo};
use crate::drivers::program::{Program, quoted};
use crate::project;
use crate::sandbox::Sandbox;
use crate::scratch::temp_dir;
use crate::settings::{Given, Settings};

const STATE: &str = ".pefleet";

#[derive(Clone, Debug)]
pub struct Place {
    pub home: PathBuf,
    /// Where pefleet works: the main checkout, or else the current directory
    pub cwd: PathBuf,
    /// The current directory, as the shell calls it. But if the shell came through a link into the middle of the
    /// repository, its name says nothing about the top, and this is the name that the system knows.
    pub here: PathBuf,
    /// The top of the working tree that the person is in. Only if the place was found through the repository
    pub top: Option<PathBuf>,
    /// The same, if that is a linked worktree and there is a main checkout
    pub linked: Option<PathBuf>,
    /// Is `cwd` a main checkout?
    main: bool,
    /// The working tree that `home` may be a part of, as git knows it: the main checkout, or else the one that the
    /// person is in
    checkout: Option<PathBuf>,
    /// The directory that all working trees of the repository share, with links resolved
    common: Option<PathBuf>,
    /// For questions about the repository, also later. Every round asks some, so it has a time limit.
    git: Program,
    /// `PEFLEET_HOME` as it was given, but absolute
    pub given: Option<PathBuf>,
    /// Was the place found through the repository? Then another queue may have been the one in use before.
    pub found: bool,
    /// Did the local Git setting select the queue directory?
    pub(crate) from_git_config: bool,
}

pub fn find(given: &Given) -> Result<Place, String> {
    let here = given.logical_dir();
    let mut place = Place {
        home: here.join(STATE),
        cwd: here.clone(),
        here,
        top: None,
        linked: None,
        main: false,
        checkout: None,
        common: None,
        git: git(given),
        given: None,
        found: false,
        from_git_config: false,
    };
    place.limit(git::LIMIT);
    // A sandbox has one place, so git is not called either.
    if let Some(sandbox) = Sandbox::of(given)? {
        let home = given.variable("PEFLEET_HOME");
        place.home = home.map_or_else(|| sandbox.home(), |home| place.here.join(home));
        sandbox.need("PEFLEET_HOME", &place.home)?;
        place.given = Some(place.home.clone());
        return Ok(place);
    }
    // git is not called then, so a wrapper also works where git does not.
    if let Some(home) = given.variable("PEFLEET_HOME") {
        place.home = place.here.join(home);
        place.given = Some(place.home.clone());
        return Ok(place);
    }
    let git = git(given);
    let Some(repository) = repository(&git, given, &place.here)? else {
        return Ok(place);
    };
    place.found = true;
    if let Some(top) = &repository.top
        && !place.here.ancestors().any(|dir| is_same(dir, top))
    {
        place.here.clone_from(&given.dir);
        place.cwd.clone_from(&given.dir);
    }
    let named = |path: &Path| name(&place.here, path);
    place.top = repository.top.as_deref().map(named);
    place.checkout = repository.main.clone().or(repository.top);
    place.common = repository.common;
    let wish = wish(&git, &place.here)?;
    place.from_git_config = wish.is_some();
    let Some(main) = repository.main else {
        place.home = without_main(&place.here, wish)?;
        return Ok(place);
    };
    let top = place.top.clone();
    place.linked = top.filter(|top| !is_same(top, &main));
    place.cwd = named(&main);
    place.main = true;
    place.home = match wish {
        // From the path that git knows. After a link, `..` would lead elsewhere than from another worktree.
        Some(wish) => logical(&main.join(wish)),
        None => place.cwd.join(STATE),
    };
    Ok(place)
}

/// Why a directory is part of the repository
#[derive(Debug)]
pub struct Tracked {
    tree: PathBuf,
    /// A file that git tracks, from the top of the working tree
    file: PathBuf,
    /// The directory as git calls it. `None` if more than that would have to be taken out of git: it is the top of
    /// the working tree, or a link or submodule above it is tracked.
    part: Option<PathBuf>,
}

/// Whose the directory of the queue is now
#[derive(Debug)]
pub enum Standing {
    Own,
    /// It is part of the repository. The text says why, and what a person can do.
    Tracked(String),
    /// git is changing the working tree, and nobody can tell before this file is gone.
    Busy(PathBuf),
    /// git cannot tell. The text says why.
    Unknown(String),
}

/// A working tree that a path may be a part of
struct Tree {
    top: PathBuf,
    /// Those that lead there
    ways: Vec<Way>,
    /// See [`Repo::index_lock`]. `None` if git has not said it yet.
    lock: Option<PathBuf>,
}

struct Repository {
    top: Option<PathBuf>,
    /// `None` if it is bare, or if git cannot tell
    main: Option<PathBuf>,
    /// The directory that all working trees share
    common: Option<PathBuf>,
}

/// The environment is the given one, because tests do this inside their own process. Variables that tell git about
/// a repository or its index, as in a hook, would make it answer for that one. And the texts are compared, so no
/// translation.
fn git(given: &Given) -> Program {
    let all = given.environment.iter();
    let mut env: Vec<(OsString, Option<OsString>)> = all
        .map(|(name, value)| (name.clone(), Some(value.clone())))
        .collect();
    for name in ABOUT_ANOTHER {
        env.push((name.into(), None));
    }
    env.push(("LC_ALL".into(), Some("C".into())));
    Program {
        path: "git".into(),
        env,
        patience: None,
    }
}

/// A clone can contain a directory that looks like a bare repository, with a configuration of its own. With this
/// setting, git does not take the current directory for one. Worktrees of a bare repository still work.
fn in_dir(dir: &Path, words: &[&str]) -> Vec<OsString> {
    let only_named = "safe.bareRepository=explicit";
    let mut args = vec!["-c".into(), only_named.into(), "-C".into(), dir.into()];
    args.extend(words.iter().map(OsString::from));
    args
}

/// `None` outside of a repository. Fails if there is one, but git does not say anything about it: a guess could be
/// the copy of the state in some worktree.
fn repository(git: &Program, given: &Given, here: &Path) -> Result<Option<Repository>, String> {
    let words = [
        "rev-parse",
        "--git-dir",
        "--git-common-dir",
        "--show-toplevel",
    ];
    // Without a working tree, git prints the first two and fails.
    let (_, answer) = git.output(&in_dir(here, &words));
    let mut lines = answer.lines();
    let (Some(own), Some(common)) = (lines.next(), lines.next()) else {
        let why = git.merged(&in_dir(here, &words)).1;
        let outside = why.contains("not a git repository (or any")
            || !git.succeeds(&["--version"]) && !looks_like_a_repository(given, here);
        return if outside {
            Ok(None)
        } else {
            Err(format!(
                "git cannot tell where the main checkout is:\n{why}\nTo go on without git, name the directory of the queue: PEFLEET_HOME=DIR pefleet ..."
            ))
        };
    };
    let top = lines.next().map(PathBuf::from);
    let main = if top.is_some() && is_same(&here.join(own), &here.join(common)) {
        top.clone()
    } else {
        // For a submodule, git lists its directory inside of .git, but knows the working tree of that. For a bare
        // repository or with --separate-git-dir, there is none.
        let listed = Repo { git, dir: here }.main_checkout();
        listed.and_then(|dir| Repo { git, dir: &dir }.toplevel())
    };
    let common = here.join(common).canonicalize().ok();
    Ok(Some(Repository { top, main, common }))
}

/// Without git, only the files can tell. Like git, this does not look into the directories of
/// `GIT_CEILING_DIRECTORIES` or above.
fn looks_like_a_repository(given: &Given, here: &Path) -> bool {
    let ceilings = given.variable("GIT_CEILING_DIRECTORIES");
    let ceilings: Vec<PathBuf> = ceilings
        .map(|all| std::env::split_paths(all).collect())
        .unwrap_or_default();
    here.ancestors()
        .take_while(|dir| *dir == here || !ceilings.iter().any(|ceiling| is_same(ceiling, dir)))
        .any(|dir| dir.join(".git").exists())
}

/// What the person has set for this repository. Only its own configuration counts, which is never part of a clone,
/// and no file that it includes, because that can be a tracked one: `pefleet.conf` in this place is a script.
fn wish(git: &Program, here: &Path) -> Result<Option<PathBuf>, String> {
    let words = ["config", "--local", "--type=path", "--get", "pefleet.home"];
    let args = in_dir(here, &words);
    match git.answer(&args) {
        (Some(0), value) => Ok((!value.is_empty()).then(|| value.into())),
        // It is not set.
        (Some(1), _) => Ok(None),
        _ => {
            let why = git.merged(&args).1;
            Err(format!("cannot read git config pefleet.home:\n{why}"))
        }
    }
}

fn without_main(here: &Path, wish: Option<PathBuf>) -> Result<PathBuf, String> {
    let why = "this repository has no main checkout that git can name";
    match wish {
        Some(wish) if wish.is_absolute() => Ok(wish),
        Some(wish) => Err(format!(
            "{why}, so git config pefleet.home has to be an absolute path: {}",
            wish.display()
        )),
        None => {
            let before = here.join(STATE);
            let example = if has_queue(&before) {
                quoted(&before)
            } else {
                "/absolute/path".into()
            };
            Err(format!(
                "{why}. Say once where its queue is: git config pefleet.home {example}"
            ))
        }
    }
}

impl Place {
    /// How long git may take for an answer. Only tests want another time.
    pub fn limit(&mut self, limit: Duration) {
        // Not in the home: this is about whether that can be used.
        self.git = self.git.within(limit, &temp_dir());
    }

    /// Fails if the repository brings the directory of the queue with it, or anything in there. `pefleet.conf` and
    /// the extensions are programs, and a clone or a pull must not choose what runs here. Nobody is asked about a
    /// directory that a person has named with `PEFLEET_HOME`.
    pub fn refuse_tracked(&self) -> Result<(), String> {
        match self.tracked(&self.home)? {
            Some(tracked) => Err(self.why_not(&tracked)),
            None => Ok(()),
        }
    }

    fn why_not(&self, tracked: &Tracked) -> String {
        // The repository has chosen this name, and it could contain something that changes what a terminal shows.
        let file = tracked.file.to_string_lossy();
        let home = self.home.display();
        let mut why = format!(
            "{home} is part of the repository, because git tracks {}. pefleet runs programs from this directory, so everybody who can change the repository could run programs on your machine.\n",
            file.escape_debug()
        );
        if let Some(part) = &tracked.part {
            // It leaves the files where they are, also with -f, which changed files need.
            why += &format!(
                "If you have added it yourself, take it out of git: git -C {} rm -r -f --cached -- {}\nThen put it into .gitignore, and commit both.\n",
                quoted(&tracked.tree),
                quoted(part)
            );
        }
        format!(
            "{why}If it came with the repository, keep your queue elsewhere: git config pefleet.home DIR\n\
             Files for the whole team belong into {}, where each person looks at them and allows them.\n\
             To use it anyway, read what is in it first: {}",
            project::DIR,
            self.anyway(&self.home)
        )
    }

    /// The same question for a process that has been running for a while. Files can have come meanwhile.
    pub fn standing(&self) -> Standing {
        let trees = match self.trees(&self.home) {
            Err(why) => return Standing::Unknown(why),
            Ok(trees) => trees,
        };
        match self.tracked_in(&trees, &self.home) {
            Err(why) => return Standing::Unknown(why),
            Ok(Some(tracked)) => return Standing::Tracked(self.why_not(&tracked)),
            Ok(None) => {}
        }
        // While git changes a working tree, the new files are there already, but only this file beside the index
        // tells. It goes away when the new index appears. So look for it after the question and not before. Where it
        // would be is known from before, as a path that does not lead through the home: git may be replacing that.
        match self.lock_of_git(trees) {
            Err(why) => Standing::Unknown(why),
            Ok(Some(lock)) => Standing::Busy(lock),
            Ok(None) => Standing::Own,
        }
    }

    fn lock_of_git(&self, trees: Vec<Tree>) -> Result<Option<PathBuf>, String> {
        let git = &self.git;
        for Tree { top, lock, .. } in trees {
            let lock = match lock {
                Some(lock) => Some(lock),
                None => Repo { git, dir: &top }.index_lock()?,
            };
            if let Some(lock) = lock.filter(|lock| lock.exists()) {
                return Ok(Some(lock));
            }
        }
        Ok(None)
    }

    fn anyway(&self, home: &Path) -> String {
        format!("PEFLEET_HOME={} pefleet ...", quoted(home))
    }

    /// What makes a file or directory, if the place was found through the repository, a part of that. Fails if git
    /// cannot tell.
    pub fn tracked(&self, path: &Path) -> Result<Option<Tracked>, String> {
        self.tracked_in(&self.trees(path)?, path)
    }

    fn tracked_in(&self, trees: &[Tree], path: &Path) -> Result<Option<Tracked>, String> {
        let git = &self.git;
        for Tree { top, ways, .. } in trees {
            let files = Repo { git, dir: top }.tracked().map_err(|why| {
                format!(
                    "git cannot tell whether {} is part of the repository:\n{why}\nTo use it without asking git: {}",
                    path.display(),
                    self.anyway(&self.home)
                )
            })?;
            if let Some((file, part)) = ways.iter().find_map(|way| first_on(way, top, &files)) {
                let (tree, file) = (top.clone(), file.clone());
                return Ok(Some(Tracked { tree, file, part }));
            }
        }
        Ok(None)
    }

    /// The working trees of the repository that a path may be a part of, and the ways that lead there. Fails if git
    /// gives no answer, because one that is missing could be the one that has the path.
    fn trees(&self, path: &Path) -> Result<Vec<Tree>, String> {
        if !self.found {
            return Ok(Vec::new());
        }
        // With links resolved as well: the own link of a person can lead to a tracked directory.
        let resolved = path.canonicalize().ok();
        let dir = resolved.as_deref().and_then(|path| match path.is_dir() {
            true => Some(path),
            false => path.parent(),
        });
        let own = match dir {
            Some(dir) => self.tree_of(dir)?,
            None => None,
        };
        let is_own = |top: &PathBuf| own.as_ref().is_some_and(|(own, _)| own == top);
        let checkout = self.checkout.clone().filter(|top| !is_own(top));
        let trees = checkout.map(|top| (top, None)).into_iter().chain(own);
        let trees = trees.map(|(top, lock)| {
            let paths = [Some(path), resolved.as_deref()].into_iter().flatten();
            let ways = paths.filter_map(|path| way(&top, path)).collect();
            Tree { top, ways, lock }
        });
        Ok(trees.filter(|tree| !tree.ways.is_empty()).collect())
    }

    /// The working tree that a directory is in, if it belongs to this repository: a worktree, or a submodule, also
    /// one that git has left behind. Another repository, such as the notes of a person, is theirs. With the tree comes
    /// where [`Repo::index_lock`] would be.
    fn tree_of(&self, dir: &Path) -> Result<Option<(PathBuf, Option<PathBuf>)>, String> {
        let words = [
            "rev-parse",
            "--show-toplevel",
            "--git-common-dir",
            // It says true here. The paths around it can have line breaks.
            "--is-inside-work-tree",
            "--git-path",
            "index.lock",
        ];
        let (code, answer) = self.git.answer(&in_dir(dir, &words));
        if code.is_none() {
            return Err(format!("git does not answer in {}", dir.display()));
        }
        let is_ours = |common: &str| {
            let common = dir.join(common).canonicalize().ok()?;
            Some(common.starts_with(self.common.as_ref()?))
        };
        let parts = || {
            let (trees, lock) = answer.rsplit_once("\ntrue\n")?;
            let (top, common) = trees.split_once('\n')?;
            Some((top, common, lock))
        };
        let ours =
            parts().filter(|(_, common, _)| code == Some(0) && is_ours(common) == Some(true));
        Ok(ours.map(|(top, _, lock)| {
            // git has named it as seen from this directory, which can be a link a moment later.
            let lock = dir.join(lock);
            let place = lock.parent().and_then(|place| place.canonicalize().ok());
            (top.into(), place.map(|place| place.join("index.lock")))
        }))
    }

    /// What a person calls the project of this queue. It is the same from everywhere in a repository.
    pub fn project(&self) -> String {
        self.name_by(above_state)
    }

    /// What the session is called in which a person looks after this queue. Only `.pefleet` stands for its project here,
    /// because a second queue of that project needs a session of its own.
    pub fn session(&self) -> String {
        self.name_by(|home| match home.parent() {
            Some(above) if home.ends_with(STATE) => above,
            _ => home,
        })
    }

    fn name_by(&self, above: fn(&Path) -> &Path) -> String {
        if self.main {
            return project_in(&self.cwd);
        }
        let mut home = logical(&self.home);
        if !home.ends_with(STATE) {
            // It may be a link to such a directory.
            home = fs::canonicalize(&home).unwrap_or(home);
        }
        project_in(above(&home))
    }

    /// Another queue, the nearest from here up to the top of the working tree, or else the one at the usual place.
    /// It may be a copy for a worker, or the one that the person used before pefleet looked in the main checkout, or
    /// before they set another place. Nothing here can tell.
    pub fn other(&self, home: &Path) -> Option<PathBuf> {
        if !self.found {
            return None;
        }
        let top = self.top.as_ref().unwrap_or(&self.here);
        let dirs = self.here.ancestors().take_while(|dir| dir.starts_with(top));
        let usual = self.main.then_some(&*self.cwd);
        dirs.chain(usual)
            .map(|dir| dir.join(STATE))
            .find(|state| has_queue(state) && !is_same(state, home))
    }

    /// For a person who may have expected the other queue. The one in `home` exists and is used.
    pub fn note(home: &Path, other: &Path) -> String {
        format!(
            "pefleet: using {}. There is another queue in {}. To use that one: PEFLEET_HOME={} pefleet ...",
            home.display(),
            other.display(),
            quoted(other)
        )
    }

    /// The same for a queue that is part of the repository. Nothing here may suggest to use that one.
    pub fn note_tracked(home: &Path, other: &Path) -> String {
        format!(
            "pefleet: using {}. There is another queue in {}, but that one is part of the repository.",
            home.display(),
            other.display()
        )
    }

    /// Why nothing happens if there is only the other queue. An empty one beside it would look as if all goals
    /// were gone.
    pub fn refusal(&self, home: &Path, other: &Path) -> String {
        let why = format!(
            "there is no queue in {}, where pefleet looks now, but there is one in {}.",
            home.display(),
            other.display()
        );
        // The setting is for all worktrees, and a linked one may be removed.
        let in_linked = |dir: &PathBuf| other.starts_with(dir);
        let use_it = if !self.main || self.linked.as_ref().is_some_and(in_linked) {
            format!(
                "To use that one: PEFLEET_HOME={} pefleet ...",
                quoted(other)
            )
        } else {
            let path = other.strip_prefix(&self.cwd).unwrap_or(other);
            format!(
                "To use that one in the whole repository: git config pefleet.home {}",
                quoted(path)
            )
        };
        let home = quoted(home);
        format!("{why}\n{use_it}\nTo begin a new one: PEFLEET_HOME={home} pefleet init")
    }
}

/// `pefleet.conf` alone does not make one. If the repository has that file, every worktree does. But it can give the
/// queue another name. Then there is at least the log.
fn has_queue(state: &Path) -> bool {
    let has = |name| state.join(name).is_file();
    has("queue.json") || has("pefleet.log")
}

/// What to do if git would take the queue, the log or one of the `others` into a commit. It says nothing if git ignores
/// or tracks them, whatever else in the directory is part of a repository: some people commit their rules, for example.
/// And it says nothing if git cannot tell, or if the directory is not in the repository in which pefleet works.
pub fn not_ignored(settings: &Settings, others: &[&Path]) -> Option<Obstacle> {
    // There may be no home yet for the answers.
    let git = settings.git_for_project();
    let git = git.within(settings.git_limit, &temp_dir());
    let repo = Repo {
        git: &git,
        dir: &settings.cwd,
    };
    let home = settings.cwd.join(&settings.home);
    let top = repo.toplevel()?;
    // git does not look behind a link. Before `init`, there may be no such directory.
    let real = home.canonicalize().ok().or_else(|| {
        let above = home.parent()?.canonicalize().ok()?;
        Some(above.join(home.file_name()?))
    })?;
    let inside = real.strip_prefix(&top).ok()?;
    let own = Repo {
        git: &git,
        dir: &real,
    };
    // Of a repository inside of this one, git commits no files.
    if inside.as_os_str().is_empty() || real.is_dir() && own.toplevel().as_ref() != Some(&top) {
        return None;
    }
    let files = ["queue.json", "pefleet.log"].map(|name| real.join(name));
    let others = others
        .iter()
        .filter_map(|path| Some(real.join(path.strip_prefix(&settings.home).ok()?)));
    files.into_iter().chain(others).find(|path| {
        repo.is_ignored(path) == Some(false) && repo.is_tracked(path) == Some(false)
    })?;
    let (file, line) = (top.join(".gitignore"), pattern(inside));
    let file = file.display();
    Some(Obstacle {
        why: format!(
            "git does not ignore {}, so a person or a worker can commit what is in it by accident, such as the queue, notes and logs, and these can contain private things",
            home.display()
        ),
        repair: match repo.is_tracked(&real) {
            // Otherwise git would not show what is new in there.
            Some(true) => format!(
                "add this line to {file}: {line}*\nAfter it, add a line for each file or directory in there that you commit, such as: !{line}rules/"
            ),
            _ => format!("add this line to {file}: {line}"),
        },
    })
}

/// The line for `.gitignore` that means this directory. With a slash at its beginning, it means no other one of the
/// same name.
fn pattern(dir: &Path) -> String {
    if dir == Path::new(STATE) {
        return format!("{STATE}/");
    }
    let mut pattern = String::from("/");
    for c in dir.to_string_lossy().chars() {
        if "*?[\\".contains(c) {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern + "/"
}

/// The name that the shell has for a directory, if the person is in it. git knows only the one without links.
fn name(here: &Path, dir: &Path) -> PathBuf {
    let mut above = here.ancestors();
    above.find(|name| is_same(name, dir)).unwrap_or(dir).into()
}

/// What a path stands for at each step from the top of the working tree down to its end, without following a link
/// there. `None` if it does not lead into the working tree. What does not exist is `None` too.
type Way = Vec<Option<(u64, u64)>>;

fn way(top: &Path, path: &Path) -> Option<Way> {
    let steps: Vec<&Path> = path.ancestors().collect();
    let first = steps.iter().position(|dir| is_same(dir, top))?;
    Some(
        steps[..=first]
            .iter()
            .rev()
            .map(|dir| itself(dir))
            .collect(),
    )
}

/// The first file that is at the end of the way or below, or that is itself a step of it, as a link or a submodule
/// is. With it comes the part of its path that is on the way, if that goes to the end. Names are not compared, because the file system can take two different ones for the same: `.Pefleet` and
/// `.pefleet`, and on macOS many others that git tells apart.
fn first_on<'a>(
    way: &Way,
    top: &Path,
    files: &'a [PathBuf],
) -> Option<(&'a PathBuf, Option<PathBuf>)> {
    let mut before = None;
    files.iter().find_map(|file| {
        let names: Vec<_> = file.components().take(way.len() - 1).collect();
        let depth = names.len();
        let start: PathBuf = names.into_iter().collect();
        // Files are sorted, so those of one directory come one after the other.
        if before.as_ref() == Some(&start) {
            return None;
        }
        let there = itself(&top.join(&start));
        before = Some(start.clone());
        let whole = depth > 0 && depth == way.len() - 1;
        (there.is_some() && there == way[depth]).then(|| (file, whole.then_some(start)))
    })
}

/// What has this name. For a link, that is the link.
fn itself(path: &Path) -> Option<(u64, u64)> {
    let about = fs::symlink_metadata(path).ok()?;
    Some((about.dev(), about.ino()))
}

/// The directory that a home belongs to, going by its path: that above `.pefleet`, above another hidden directory, or
/// above one with a `pefleet` in it, such as `.local/pefleet`. Any other home has a name of its own.
fn above_state(home: &Path) -> &Path {
    let is_hidden = |dir: &Path| {
        let name = dir.file_name().unwrap_or_default();
        name.to_string_lossy().starts_with('.')
    };
    let outer = home.parent().filter(|_| home.ends_with("pefleet"));
    let state = outer.filter(|outer| is_hidden(outer)).unwrap_or(home);
    let above = state.parent().filter(|_| is_hidden(state));
    above.unwrap_or(home)
}

/// The name of a directory, whichever links lead there
pub fn project_in(dir: &Path) -> String {
    let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.into());
    let name = real.file_name().unwrap_or(real.as_os_str());
    name.to_string_lossy().into_owned()
}

/// Are these the same directory?
pub fn is_same(one: &Path, other: &Path) -> bool {
    let place = |path: &Path| fs::metadata(path).ok().map(|m| (m.dev(), m.ino()));
    place(one).is_some() && place(one) == place(other)
}

/// The path as a shell sees it after `cd`: links stay, and `..` goes back along the path.
pub fn logical(path: &Path) -> PathBuf {
    let mut logical = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                logical.pop();
            }
            part => logical.push(part),
        }
    }
    logical
}

//! What a release consists of: the archives and packages that the workflow builds, the formula that takes the
//! archives, and the files that may not change after it.

use crate::common;

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The targets in the matrix of `release.yml`
fn targets() -> Vec<String> {
    let workflow = repository().join(".github/workflows/release.yml");
    let workflow = std::fs::read_to_string(workflow).unwrap();
    let after = workflow
        .lines()
        .filter_map(|line| line.trim().strip_prefix("- { target: "));
    after
        .map(|rest| rest.split(',').next().unwrap().to_owned())
        .collect()
}

/// What `packaging/formula.sh` makes of the checksums of these archives, with those of the packages after them
fn formula(targets: &[String]) -> Output {
    let mut command = Command::new(repository().join("packaging/formula.sh"));
    let pipes = command.arg("1.2.3").stdin(Stdio::piped());
    let mut child = pipes
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let sum = "a".repeat(64);
    let line = |target: &String| format!("{sum}  pefleet-1.2.3-{target}.tar.gz\n");
    let mut sums: String = targets.iter().map(line).collect();
    for arch in ["amd64", "arm64"] {
        sums += &format!("{}  pefleet_1.2.3_{arch}.deb\n", "b".repeat(64));
    }
    child
        .stdin
        .take()
        .unwrap()
        .write_all(sums.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn the_formula_needs_exactly_the_archives_of_a_release() {
    let targets = targets();
    assert!(!targets.is_empty(), "no targets found in release.yml");
    let output = formula(&targets);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        !text.contains(&"0".repeat(64)),
        "a checksum was not filled in: {text}"
    );
    assert!(
        !text.contains(&"b".repeat(64)),
        "the checksum of a package: {text}"
    );
    // No shipped extension needs it, and people who need it for their own install it themselves.
    assert!(!text.contains("\"jq\""), "{text}");
    for missing in &targets {
        let others: Vec<_> = targets
            .iter()
            .filter(|target| *target != missing)
            .cloned()
            .collect();
        let output = formula(&others);
        assert!(!output.status.success(), "accepted without {missing}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let why = String::from_utf8_lossy(&output.stderr);
        assert!(
            why.contains(&format!("pefleet-1.2.3-{missing}.tar.gz")),
            "{why}"
        );
    }
}

/// Homebrew needs a url for Intel Macs too, and it is that of the archive for Apple silicon. Only these two lines
/// keep it from being installed there.
#[test]
fn the_formula_refuses_intel_macs_and_nothing_else() {
    let text = String::from_utf8(formula(&targets()).stdout).unwrap();
    let (_, systems) = text.split_once("  on_macos do\n").unwrap();
    let (macos, linux) = systems.split_once("  on_linux do\n").unwrap();
    let (apple_silicon, intel) = macos.split_once("    on_intel do\n").unwrap();
    assert!(
        apple_silicon.contains("\n    depends_on arch: :arm64\n"),
        "{macos}"
    );
    assert!(intel.contains("\n      disable! date:"), "{macos}");
    assert!(!apple_silicon.contains("\n      disable! "), "{macos}");
    assert!(
        !linux.contains("depends_on arch:") && !linux.contains("disable! "),
        "{linux}"
    );
}

/// The script of a step in `packaging/tap-update.yml`
fn step(name: &str) -> String {
    let workflow = common::read(&repository().join("packaging/tap-update.yml"));
    let start = format!("      - name: {name}\n");
    let (_, step) = workflow.split_once(&start).unwrap();
    let (step, _) = step.split_once("\n      - ").unwrap_or((step, ""));
    let (_, script) = step.split_once("        run: |\n").unwrap();
    let lines = script.lines();
    let lines = lines.map_while(|line| line.strip_prefix("          "));
    lines.map(|line| format!("{line}\n")).collect()
}

/// The machine on which the tap looks for a new version: `tap`, whose `origin` is beside it, `pefleet`, and a `gh` that
/// answers with the text in `latest` and the checksums in `sums`
struct Tap {
    dir: common::Temp,
}

impl Tap {
    fn new(version: &str) -> Self {
        let dir = common::Temp::new();
        let clone = dir.join("tap");
        common::repository(&clone);
        common::run_git(&dir, &["init", "-q", "--bare", "-b", "main", "origin"]);
        let formula = format!("class Pefleet < Formula\n  version \"{version}\"\nend\n");
        common::commit_text(&clone, "Formula/pefleet.rb", &formula);
        common::run_git(&clone, &["remote", "add", "origin", "../origin"]);
        common::run_git(&clone, &["push", "-q", "origin", "main"]);
        std::os::unix::fs::symlink(repository(), dir.join("pefleet")).unwrap();
        let gh = r#"#!/bin/bash
cd "$(dirname "$0")/.." || exit
case "$*" in
  "release view --repo github.com/kadoppe/pefleet --json tagName --jq .tagName") cat latest ;;
  "release download v1.2.3 --repo github.com/kadoppe/pefleet --pattern SHA256SUMS --output -") cat sums ;;
  "auth setup-git") ;;
  *) echo "not expected: $*" >&2; exit 1 ;;
esac"#;
        std::fs::create_dir(dir.join("bin")).unwrap();
        common::script(&dir.join("bin/gh"), gh);
        Tap { dir }
    }

    /// Run a step as GitHub does. Whether it succeeds, and what it says
    fn run(&self, name: &str, tag: &str) -> (bool, String) {
        let script = self.dir.join("step.sh");
        common::write(&script, &step(name));
        let path = common::path();
        let path = path.to_str().unwrap();
        let mut command = Command::new("bash");
        let words = ["--noprofile", "--norc", "-eo", "pipefail"];
        command.args(words).arg(script).current_dir(&*self.dir);
        for (name, value) in common::git_env() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command
            .env("PATH", format!("{}/bin:{path}", self.dir.display()))
            .env("GITHUB_OUTPUT", self.dir.join("output"))
            .env("GITHUB_REF", "refs/heads/main")
            .env("TAG", tag);
        let output = command.output().unwrap();
        let said = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(said).unwrap())
    }

    /// What the first step makes of this answer about the latest release: whether it succeeds, and what it hands on
    fn look(&self, latest: &str) -> (bool, String) {
        common::write(&self.dir.join("latest"), latest);
        common::write(&self.dir.join("output"), "");
        let (fine, _) = self.run("Look for another version", "");
        (fine, common::read(&self.dir.join("output")))
    }
}

#[test]
fn the_tap_follows_the_latest_release_in_both_directions() {
    let tap = Tap::new("0.11.0");
    assert_eq!(tap.look("v0.11.0\n"), (true, String::new()));
    assert_eq!(tap.look("v0.12.0\n"), (true, "tag=v0.12.0\n".into()));
    // Somebody has taken 0.11.0 back.
    assert_eq!(tap.look("v0.10.0\n"), (true, "tag=v0.10.0\n".into()));
}

/// A run that does nothing is green, and nobody hears of it.
#[test]
fn without_an_answer_the_tap_does_not_say_that_nothing_is_new() {
    let tap = Tap::new("0.10.0");
    for strange in ["", "nightly\n", "v0.11.0-rc.1\n"] {
        assert_eq!(tap.look(strange), (false, String::new()), "{strange}");
    }
    // GitHub does not answer, or the formula cannot be read.
    common::script(&tap.dir.join("bin/gh"), "#!/bin/bash\nexit 1");
    assert_eq!(tap.look("v0.10.0\n"), (false, String::new()));
    assert_eq!(Tap::new("").look("v0.10.0\n"), (false, String::new()));
}

#[test]
fn the_tap_makes_the_formula_and_pushes_it() {
    let tap = Tap::new("0.10.0");
    // Without the checksums, it gets no further.
    let (fine, said) = tap.run("Make the formula", "v1.2.3");
    assert!(!fine, "{said}");

    let sum = "a".repeat(64);
    let line = |target: &String| format!("{sum}  pefleet-1.2.3-{target}.tar.gz\n");
    let sums: String = targets().iter().map(line).collect();
    common::write(&tap.dir.join("sums"), &sums);
    for name in ["Make the formula", "Commit and push it"] {
        let (fine, said) = tap.run(name, "v1.2.3");
        assert!(fine, "{said}");
    }
    let origin = tap.dir.join("origin");
    let pushed = common::run_git(&origin, &["show", "main:Formula/pefleet.rb"]);
    let expected = String::from_utf8(formula(&targets()).stdout).unwrap();
    assert_eq!(pushed.trim_end(), expected.trim_end());
    let words = ["log", "-1", "--format=%s", "--name-only", "main"];
    let last = common::run_git(&origin, &words);
    assert_eq!(last.trim_end(), "pefleet 1.2.3\n\nFormula/pefleet.rb");
    // The next run can read what this one has made.
    assert_eq!(tap.look("v1.2.3\n"), (true, String::new()));
}

/// Is `dpkg-deb` here? Most systems have none. The CI for Linux does, so there its absence is a failure further on.
fn can_pack() -> bool {
    let found = Command::new("dpkg-deb").arg("--version").output().is_ok();
    let needed = cfg!(target_os = "linux") && std::env::var_os("CI").is_some();
    if !found && !needed {
        eprintln!("not tested, because there is no dpkg-deb");
    }
    found || needed
}

fn output(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// The package of this version, made from something that stands for the executables
fn package(version: &str, target: &str, dir: &Path) -> PathBuf {
    packed("deb.sh", version, target, dir)
}

/// What a script in `packaging/` makes of them
fn packed(script: &str, version: &str, target: &str, dir: &Path) -> PathBuf {
    let (program, extensions) = (dir.join("program"), dir.join("extensions"));
    std::fs::write(&program, "the program").unwrap();
    std::fs::write(&extensions, "the extensions").unwrap();
    let mut command = Command::new(repository().join("packaging").join(script));
    let words = command.args([version, target]);
    let words = words.arg(&program).arg(&extensions).arg(dir);
    output(words).trim_end().into()
}

#[test]
fn the_mise_example_downloads_the_archives_of_a_release() {
    let guide = common::read(&repository().join("docs/INSTALL.md"));
    let (_, example) = guide
        .split_once("[tools.\"http:pefleet\".platforms]")
        .unwrap();
    let (example, _) = example.split_once("```").unwrap();
    let targets = targets();
    for (platform, target) in [
        ("macos-arm64", "aarch64-apple-darwin"),
        ("linux-arm64", "aarch64-unknown-linux-musl"),
        ("linux-x64", "x86_64-unknown-linux-musl"),
    ] {
        assert!(targets.iter().any(|t| t == target), "{target}");
        let url = format!(
            "https://github.com/kadoppe/pefleet/releases/download/v1.2.3/pefleet-1.2.3-{target}.tar.gz"
        );
        let line = example
            .lines()
            .find(|line| line.starts_with(platform))
            .unwrap();
        assert!(
            line.replace("{{ version }}", "1.2.3").contains(&url),
            "{line}"
        );
    }
}

/// `extensions/start` finds the program behind the extensions only there, and a daemon keeps only these directories.
#[test]
fn an_archive_has_both_executables_in_their_places() {
    let dir = common::Temp::new();
    let target = "aarch64-apple-darwin";
    let archive = packed("pack.sh", "1.2.3", target, &dir);
    let name = format!("pefleet-1.2.3-{target}");
    assert_eq!(archive, dir.join(format!("{name}.tar.gz")));
    let mut tar = Command::new("tar");
    output(tar.arg("-xzf").arg(&archive).arg("-C").arg(&*dir));
    for (file, text) in [
        ("pefleet", "the program"),
        ("extensions/pefleet-extensions", "the extensions"),
    ] {
        let file = dir.join(&name).join(file);
        assert_eq!(common::read(&file), text);
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755, "{}", file.display());
    }
    for file in ["extensions/start", "extensions/github/conflicts"] {
        let file = dir.join(&name).join(file);
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert!(mode & 0o111 != 0, "{}", file.display());
    }
}

fn field(package: &Path, name: &str) -> String {
    let mut command = Command::new("dpkg-deb");
    let words = command.arg("--field").arg(package).arg(name);
    output(words).trim_end().into()
}

#[test]
fn every_archive_for_linux_has_a_package_beside_it() {
    if !can_pack() {
        return;
    }
    let dir = common::Temp::new();
    let targets = targets();
    let linux = targets.iter().filter(|target| target.contains("linux"));
    let packages: Vec<_> = linux.map(|target| package("1.2.3", target, &dir)).collect();
    for (package, arch) in packages.iter().zip(["arm64", "amd64"]) {
        let name = format!("pefleet_1.2.3_{arch}.deb");
        assert_eq!(package.file_name().unwrap(), name.as_str());
        assert_eq!(field(package, "Architecture"), arch);
    }
    assert_eq!(packages.len(), 2);
}

#[test]
fn a_package_belongs_to_root_and_has_the_files_next_to_the_executable() {
    if !can_pack() {
        return;
    }
    let dir = common::Temp::new();
    let package = package("1.2.3", "x86_64-unknown-linux-musl", &dir);
    let list = output(Command::new("dpkg-deb").arg("--contents").arg(&package));
    // The mode, the owner and the path, with what a link leads to
    let entries: Vec<(&str, &str, String)> = list
        .lines()
        .map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            (words[0], words[1], words[5..].join(" "))
        })
        .collect();
    for (mode, owner, path) in &entries {
        assert_eq!(*owner, "root/root", "{path}");
        // That of a link depends on the system, and means nothing.
        let modes = ["drwxr-xr-x", "-rwxr-xr-x", "-rw-r--r--"];
        assert!(
            mode.starts_with('l') || modes.contains(mode),
            "{mode} {path}"
        );
    }
    let has = |mode: &str, path: &str| {
        let found = entries
            .iter()
            .any(|(its, _, name)| *its == mode && name == path);
        assert!(found, "no {mode} {path}: {list}");
    };
    has("-rwxr-xr-x", "./usr/lib/pefleet/pefleet");
    has("-rw-r--r--", "./usr/lib/pefleet/pipelines/quick-pr.json");
    has("-rwxr-xr-x", "./usr/lib/pefleet/extensions/github/pr");
    let extensions = "./usr/lib/pefleet/extensions/pefleet-extensions";
    has("-rwxr-xr-x", extensions);
    has("-rw-r--r--", "./usr/share/doc/pefleet/copyright");

    let link = "./usr/bin/pefleet -> ../lib/pefleet/pefleet";
    assert!(entries.iter().any(|(_, _, name)| name == link), "{list}");

    // ps is not on every system, but pefleet calls it.
    assert_eq!(field(&package, "Depends"), "git, procps");
    // No shipped extension needs jq.
    assert_eq!(field(&package, "Recommends"), "");

    // A script of the package could stop a daemon or leave something behind.
    let control = dir.join("control");
    let mut command = Command::new("dpkg-deb");
    output(command.arg("--control").arg(&package).arg(&control));
    let files = std::fs::read_dir(control).unwrap();
    let files: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
    assert_eq!(files, ["control"]);
}

#[test]
fn a_version_before_a_release_is_older_for_the_package_too() {
    if !can_pack() {
        return;
    }
    let dir = common::Temp::new();
    let package = package("1.2.3-rc.1", "x86_64-unknown-linux-musl", &dir);
    assert_eq!(field(&package, "Version"), "1.2.3~rc.1");
}

const PROMISED: &str = "crates/pefleet/tests/promised";

/// A repository with `packaging/promised.sh`, and another one as its `origin`
struct Promised {
    dir: common::Temp,
}

impl Promised {
    fn new() -> Self {
        let dir = common::Temp::new();
        common::repository(&dir.join("origin"));
        let new = Promised { dir };
        new.git("origin", &["checkout", "-q", "-b", "work"]);
        new.version("0.1.0");
        let script = common::read(&repository().join("packaging/promised.sh"));
        std::fs::create_dir(new.dir.join("mine/packaging")).unwrap();
        common::script(&new.dir.join("mine/packaging/promised.sh"), &script);
        new.git("mine", &["init", "-q"]);
        let origin = new.dir.join("origin");
        let words = ["remote", "add", "origin", origin.to_str().unwrap()];
        new.git("mine", &words);
        new
    }

    fn git(&self, repository: &str, words: &[&str]) {
        common::run_git(&self.dir.join(repository), words);
    }

    fn version(&self, version: &str) {
        let text = format!("[workspace.package]\nversion = \"{version}\"\n");
        common::write(&self.dir.join("mine/Cargo.toml"), &text);
    }

    /// A release that has these files in the directory, with their names as their texts
    fn release(&self, tag: &str, files: &[&str]) {
        let origin = self.dir.join("origin");
        for file in files {
            common::commit(&origin, &format!("{PROMISED}/{file}"));
        }
        self.git("origin", &["tag", "-a", "-m", tag, tag]);
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join("mine").join(PROMISED).join(name)
    }

    fn write(&self, name: &str, text: &str) {
        common::write(&self.file(name), text);
    }

    /// Whether the script is content, and what it says
    fn ask(&self) -> (bool, String) {
        let output = self.command().output().unwrap();
        let said = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(said).unwrap())
    }

    fn command(&self) -> Command {
        let mut command = Command::new(self.dir.join("mine/packaging/promised.sh"));
        for (name, value) in common::git_env() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command.current_dir(&*self.dir);
        command
    }

    #[track_caller]
    fn passes(&self, why: &str) {
        let (fine, said) = self.ask();
        assert!(fine && said.contains(why), "{said}");
    }

    #[track_caller]
    fn fails(&self, why: &str) {
        let (fine, said) = self.ask();
        assert!(!fine && said.contains(why), "{said}");
    }
}

#[test]
fn what_was_promised_in_a_release_does_not_change() {
    let here = Promised::new();
    here.passes("There is no release yet");
    here.release("v0.9.0", &[]);
    here.passes("Nothing that was promised in v0.9.0 has changed");

    // A version before a release promises nothing.
    here.release("v0.10.0-rc.1", &["old.sh"]);
    here.passes("Nothing that was promised in v0.9.0 has changed");
    // 0.10.0 is newer than 0.9.0.
    here.release("v0.10.0", &["a.sh", "b.sh"]);
    let path = |name: &str| format!("{PROMISED}/{name}");
    for name in ["old.sh", "a.sh", "b.sh"] {
        here.write(name, &path(name));
    }
    here.write("new.sh", "something new");
    here.passes("Nothing that was promised in v0.10.0 has changed");

    here.write("a.sh", "another text");
    here.fails(&format!("{} has changed", path("a.sh")));
    here.write("a.sh", &path("a.sh"));
    std::fs::rename(here.file("b.sh"), here.file("c.sh")).unwrap();
    here.fails(&format!("{} is gone", path("b.sh")));

    // 1.0 removes nothing.
    here.version("1.0.0");
    here.fails("b.sh is gone");
    here.release("v1.4.0", &[]);
    here.fails("b.sh is gone");
    here.version("2.0.0");
    here.passes("The promise of v1.4.0 ends with 2.0.0");
}

#[test]
fn the_comparison_changes_nothing_in_the_repository() {
    let here = Promised::new();
    here.release("v0.9.0", &["a.sh"]);
    // The history of somebody who has the release too must not be cut off there.
    here.git("mine", &["fetch", "-q", "origin"]);
    here.write("a.sh", &format!("{PROMISED}/a.sh"));
    here.passes("Nothing that was promised in v0.9.0");
    assert!(!here.dir.join("mine/.git/shallow").exists());

    // A hook gets the index of the commit, and the script must not write to it.
    let index = here.dir.join("mine/.git/index");
    here.git("mine", &["add", "Cargo.toml"]);
    let before = std::fs::read(&index).unwrap();
    let mut command = here.command();
    command.env("GIT_INDEX_FILE", &index);
    assert!(command.output().unwrap().status.success());
    assert_eq!(std::fs::read(&index).unwrap(), before);
}

#[test]
fn without_an_answer_about_the_newest_release_nothing_is_fine() {
    let here = Promised::new();
    here.git(
        "mine",
        &["remote", "set-url", "origin", "/no/such/repository"],
    );
    assert!(!here.ask().0);
}

//! What a release consists of: the archives and packages that the workflow builds, and the formula that takes the
//! archives.

use crate::common;

use std::io::Write;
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

/// The package of this version, made from something that stands for the executable
fn package(version: &str, target: &str, dir: &Path) -> PathBuf {
    let program = dir.join("program");
    std::fs::write(&program, "the program").unwrap();
    let mut command = Command::new(repository().join("packaging/deb.sh"));
    let words = command.args([version, target]).arg(&program).arg(dir);
    output(words).trim_end().into()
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
    has("-rw-r--r--", "./usr/share/doc/pefleet/copyright");

    let link = "./usr/bin/pefleet -> ../lib/pefleet/pefleet";
    assert!(entries.iter().any(|(_, _, name)| name == link), "{list}");

    // Not jq: only some checks need it. And ps is not on every system, but pefleet calls it.
    assert_eq!(field(&package, "Depends"), "git, procps");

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

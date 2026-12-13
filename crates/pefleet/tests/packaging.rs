//! What a release consists of: the archives that the workflow builds, and the formula that takes them.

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

/// What `packaging/formula.sh` makes of the checksums of these archives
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
    let sums: String = targets.iter().map(line).collect();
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

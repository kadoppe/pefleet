//! The files a rehearsal and a publication must both receive from Release.
use crate::common::{Temp, path, root, write};
use std::fs;
use std::process::Command;

#[test]
fn the_files_must_all_be_from_the_checked_candidate() {
    let temp = Temp::new();
    let commit = "a".repeat(40);
    let checks = temp.join(format!("artifacts/{commit}-checksums"));
    let mut sums = String::new();
    let mut archive = temp.join("unused");
    for (target, arch) in [
        ("aarch64-apple-darwin", ""),
        ("aarch64-unknown-linux-musl", "arm64"),
        ("x86_64-unknown-linux-musl", "amd64"),
    ] {
        let dir = temp.join(format!("artifacts/{commit}-{target}"));
        let mut names = vec![format!("pefleet-1.2.3-{target}.tar.gz")];
        if !arch.is_empty() {
            names.push(format!("pefleet_1.2.3_{arch}.deb"));
        }
        for name in names {
            archive = dir.join(&name);
            write(&archive, "abc");
            sums.push_str(&format!(
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  {name}\n"
            ));
        }
    }
    let mut lines: Vec<_> = sums.lines().collect();
    lines.sort_unstable();
    let sums = lines.join("\n") + "\n";
    let manifest = checks.join("SHA256SUMS");
    write(&manifest, &sums);
    write(&checks.join("notes.md"), "Release");
    let verify = |sha: &str| {
        let out = Command::new(root().join("packaging/verify-release.sh"))
            .current_dir(&*temp)
            .env_clear()
            .env("PATH", path())
            .args(["1.2.3", sha])
            .output()
            .unwrap();
        if temp.join("dist").exists() {
            fs::remove_dir_all(temp.join("dist")).unwrap();
        }
        out.status.success()
    };
    assert!(verify(&commit));
    assert!(!verify(&"b".repeat(40)));
    write(&manifest, sums.lines().next().unwrap());
    assert!(!verify(&commit));
    write(&manifest, &sums);
    write(&archive, "different");
    assert!(!verify(&commit));
    fs::remove_file(archive).unwrap();
    assert!(!verify(&commit));
}

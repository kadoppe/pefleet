//! Both integration suites can run without tests/cargo.sh.

use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

pub fn check_tmpdir(root: &Path) {
    static CHECK: OnceLock<Result<(), String>> = OnceLock::new();
    let result = CHECK.get_or_init(|| {
        let output = Command::new("bash")
            .arg(root.join("tests/check-tmpdir.sh"))
            .arg(std::env::temp_dir())
            .output()
            .map_err(|error| format!("cannot check TMPDIR: {error}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    });
    if let Err(message) = result {
        panic!("{message}");
    }
}

/// As in tests/cargo.sh, bypass the macOS git launcher for the many calls in a
/// fixture. Keep earlier PATH entries (including stand-ins and Bash 3.2) first.
pub fn path(inherited: impl FnOnce() -> std::ffi::OsString) -> &'static std::ffi::OsStr {
    static PATH: OnceLock<std::ffi::OsString> = OnceLock::new();
    PATH.get_or_init(|| {
        let original = inherited();
        if cfg!(target_os = "macos") {
            let mut dirs: Vec<_> = std::env::split_paths(&original).collect();
            if let Some(i) = dirs.iter().position(|dir| dir.join("git").is_file())
                && dirs[i] == Path::new("/usr/bin")
                && let Ok(found) = Command::new("/usr/bin/xcrun").args(["-f", "git"]).output()
                && found.status.success()
                && let Ok(file) = std::str::from_utf8(&found.stdout)
                && let git = Path::new(file.trim())
                && git.is_absolute()
                && git.is_file()
                && let Some(dir) = git.parent()
            {
                dirs.insert(i, dir.to_owned());
                return std::env::join_paths(dirs).unwrap_or(original);
            }
        }
        original
    })
}

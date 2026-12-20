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

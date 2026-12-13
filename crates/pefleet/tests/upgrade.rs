//! What an installed pefleet has to do: say its version, and go on when an upgrade removes its files.

mod common;

use common::{Stage, Version, write};

#[test]
fn the_version_does_not_need_the_settings() {
    let stage = Stage::new();
    write(&stage.home().join("pefleet.conf"), "exit 3");
    let mut command = stage.command(Version::Rust.path(), "herdr");
    let output = command.arg("--version").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let expected = format!("pefleet {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

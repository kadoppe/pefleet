//! Select both views before any queue's configuration can influence the choice.
use std::ffi::OsStr;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::{fs::PermissionsExt, net::UnixStream, process::CommandExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::{place, settings::Given};

/// Returns only for a different command or a failure to launch the view.
pub fn dashboard(given: &Given) -> Result<(), String> {
    let (view, options) = match given.arguments.as_slice() {
        [word, rest @ ..] if word == "top" => ("top", rest),
        [word, flag] if word == "state" && flag == "--html" => ("html", &[][..]),
        _ => return Ok(()),
    };
    let launch = || -> io::Result<()> {
        let core = given.executable.canonicalize()?;
        let path = match given.environment.get(OsStr::new("PEFLEET_DASHBOARD")) {
            Some(value) => Path::new(value).to_owned(),
            None => core.with_file_name("pefleet-dashboard"),
        };
        if !path.is_absolute() {
            return Err(io::Error::other(
                "PEFLEET_DASHBOARD must be an absolute path",
            ));
        }
        let path = path.canonicalize()?;
        let file = path.metadata()?;
        if !file.is_file() || file.permissions().mode() & 0o111 == 0 || place::is_same(&core, &path)
        {
            return Err(io::Error::other("invalid dashboard executable"));
        }
        let command = || {
            let mut cmd = Command::new(&path);
            cmd.env("PEFLEET_PROGRAM", &core);
            cmd
        };
        probe(command())?;
        Err(command().arg(view).args(options).exec())
    };
    launch().map_err(|why| format!(
        "cannot start pefleet-dashboard: {why}. Install or upgrade pefleet-dashboard (protocol 1) next to the resolved pefleet executable, or set PEFLEET_DASHBOARD to its trusted absolute path"
    ))
}

/// A probe has no user input. Bound both the wait and the bytes read, even
/// if a broken probe leaves a child holding its output open.
fn probe(mut command: Command) -> io::Result<()> {
    let (reader, writer) = UnixStream::pair()?;
    reader.set_nonblocking(true)?;
    let mut child = command
        .arg("--protocol-version")
        .stdin(Stdio::null())
        .stdout(OwnedFd::from(writer))
        .stderr(Stdio::null())
        .spawn()?;
    drop(command);
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut bytes = Vec::new();
                if status.success()
                    && reader.take(3).read_to_end(&mut bytes).is_ok()
                    && bytes == b"1\n"
                {
                    return Ok(());
                }
                return Err(io::Error::other("incompatible dashboard protocol"));
            }
            Ok(None) if start.elapsed() < Duration::from_secs(2) => {
                thread::sleep(Duration::from_millis(10))
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(result
                    .err()
                    .unwrap_or_else(|| io::Error::other("dashboard probe timed out")));
            }
        }
    }
}

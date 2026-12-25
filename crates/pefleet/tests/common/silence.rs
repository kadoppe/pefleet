//! A slow git that can outlive neither its test nor its own deadline.
use super::{Started, Temp, read, script, within, write};
use pefleet::drivers::program::quoted;
use std::env;
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// A test which calls git in process needs a PATH of its own. Run only that
/// test again. The wrapper is present only between new and end.
pub struct Silence {
    git: SlowGit,
    wrapper: PathBuf,
    _dir: Temp,
}

impl Silence {
    pub fn run_elsewhere() -> bool {
        if env::var_os("PEFLEET_TEST_GIT_BIN").is_some() {
            return false;
        }
        let bin = Temp::new();
        let output = bin.join("output");
        let file = File::create(&output).unwrap();
        let mut command = Command::new(env::current_exe().unwrap());
        command
            .arg("--exact")
            .arg(std::thread::current().name().unwrap())
            .env("PEFLEET_TEST_GIT_BIN", &*bin)
            .env(
                "PATH",
                env::join_paths(
                    [bin.to_path_buf()]
                        .into_iter()
                        .chain(env::split_paths(&super::path())),
                )
                .unwrap(),
            )
            .stdout(file.try_clone().unwrap())
            .stderr(file);
        let status = Started(command.spawn().unwrap()).wait().unwrap();
        let said = read(&output);
        assert!(
            status.success() && said.contains("1 passed; 0 failed"),
            "{said}"
        );
        true
    }

    pub fn new(repo: &Path) -> Self {
        let bin = PathBuf::from(env::var_os("PEFLEET_TEST_GIT_BIN").unwrap());
        let wrapper = bin.join("git");
        let real = super::git().find().unwrap();
        let dir = Temp::new();
        let git = SlowGit::new(&dir);
        let text = format!(
            r#"#!/bin/bash
here=$PWD
for ((i=1; i<=$#; i++)); do
    if [[ ${{!i}} == -C ]]; then
        ((i++))
        here=${{!i}}
        break
    fi
done
if [[ "$here" -ef {} ]]; then
    {}
fi
exec {} "$@""#,
            quoted(repo),
            git.action(),
            quoted(&real)
        );
        let stand_in = dir.join("git");
        script(&stand_in, &text);
        std::os::unix::fs::symlink(stand_in, &wrapper).unwrap();
        Self {
            git,
            wrapper,
            _dir: dir,
        }
    }

    pub fn end(mut self) {
        self.git.end();
    }
}

impl Drop for Silence {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.wrapper);
    }
}

fn lock(file: &File, how: i32) -> bool {
    // SAFETY: flock takes an open descriptor and touches no memory of ours.
    if unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) } == 0 {
        return true;
    }
    assert_eq!(io::Error::last_os_error().kind(), io::ErrorKind::WouldBlock);
    false
}

pub struct SlowGit {
    dir: PathBuf,
    owner: Option<File>,
}

impl SlowGit {
    pub fn new(dir: &Path) -> Self {
        fs::create_dir_all(dir).unwrap();
        let owner = File::create(dir.join("owner")).unwrap();
        assert!(lock(&owner, libc::LOCK_EX));
        File::create(dir.join("calls")).unwrap();
        Self {
            dir: dir.into(),
            owner: Some(owner),
        }
    }

    pub fn action(&self) -> String {
        format!(
            "export SLOW_GIT={}\nexec {} --exact common::silence::wait_for_git",
            quoted(&self.dir),
            quoted(&env::current_exe().unwrap())
        )
    }

    pub fn active(&self) -> bool {
        !lock(&File::open(self.dir.join("calls")).unwrap(), libc::LOCK_EX)
    }

    pub fn end(&mut self) {
        let started = self.dir.join("started").exists();
        let leaked = self.active();
        drop(self.owner.take());
        assert!(
            within(Duration::from_secs(2), || !self.active()),
            "git did not end"
        );
        assert!(started, "git never reached the stand-in");
        assert!(!leaked, "git was still running after the command ended");
        assert!(
            !self.dir.join("expired").exists(),
            "git reached its own deadline"
        );
    }
}

/// Invoked by exec in the place of git. The kernel releases both locks on process death.
#[test]
fn wait_for_git() {
    let Some(dir) = env::var_os("SLOW_GIT").map(PathBuf::from) else {
        return;
    };
    let owner = File::open(dir.join("owner")).unwrap();
    let calls = File::open(dir.join("calls")).unwrap();
    assert!(lock(&calls, libc::LOCK_SH));
    write(&dir.join("started"), "yes");
    let begun = Instant::now();
    while !lock(&owner, libc::LOCK_EX) {
        if begun.elapsed() >= Duration::from_secs(20) {
            write(&dir.join("expired"), "yes");
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    std::process::exit(1);
}

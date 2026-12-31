//! Private state outside the project. An absent activation is always off.
use super::*;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::{
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawFd,
};

pub fn check(path: &Path, dir: bool) -> ResultOf<()> {
    let m = fs::symlink_metadata(path).map_err(|_| "missing local file")?;
    private(&m, dir, false)
}

fn private(m: &fs::Metadata, dir: bool, allow_unlinked: bool) -> ResultOf<()> {
    // SAFETY: geteuid has no arguments or preconditions.
    if m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
        || if dir {
            !m.is_dir()
        } else {
            !m.is_file() || (m.nlink() != 1 && !(allow_unlinked && m.nlink() == 0))
        }
    {
        return Err("check owner and private file modes");
    }
    Ok(())
}
pub fn read(path: &Path) -> ResultOf<Vec<u8>> {
    read_with(path, false, || {})
}

/// Status and drafts can race the listener's rename of state.json.
pub fn snapshot(path: &Path) -> ResultOf<State> {
    serde_json::from_slice(&read_with(path, true, || {})?).map_err(|_| "invalid local data")
}

// None means the name changed. Never consume bytes from the discarded descriptor.
fn open_checked(path: &Path, opened_hook: impl FnOnce()) -> ResultOf<Option<File>> {
    check(path, false)?;
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "local read")?;
    opened_hook();
    let opened = f.metadata().map_err(|_| "local read")?;
    let named = fs::symlink_metadata(path).map_err(|_| "local read")?;
    private(&named, false, false)?;
    let replaced = opened.ino() != named.ino() || opened.dev() != named.dev();
    // Only the discarded descriptor may have lost its last link.
    private(&opened, false, replaced)?;
    if replaced {
        return Ok(None);
    }
    let current = fs::symlink_metadata(path).map_err(|_| "missing local file")?;
    private(&current, false, false)?;
    Ok((opened.ino() == current.ino() && opened.dev() == current.dev()).then_some(f))
}

fn read_with(path: &Path, snapshot: bool, mut opened_hook: impl FnMut()) -> ResultOf<Vec<u8>> {
    let f = match open_checked(path, &mut opened_hook)? {
        Some(f) => f,
        None if snapshot => open_checked(path, opened_hook)?.ok_or("local file changed")?,
        None => return Err("local file changed"),
    };
    let mut data = vec![];
    f.take(8_388_609)
        .read_to_end(&mut data)
        .map_err(|_| "local read")?;
    if data.len() > 8_388_608 {
        return Err("local size limit");
    }
    Ok(data)
}
pub fn load<T: serde::de::DeserializeOwned>(path: &Path) -> ResultOf<T> {
    serde_json::from_slice(&read(path)?).map_err(|_| "invalid local data")
}
pub fn save(path: &Path, value: &impl Serialize) -> ResultOf<()> {
    let tmp = path.with_extension(format!("{}.new", secret()?));
    let data = serde_json::to_vec(value).map_err(|_| "invalid state")?;
    if data.len() > 8_388_608 {
        return Err("local size limit");
    }
    let write = || -> std::io::Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&data)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        File::open(path.parent().expect("private directory"))?.sync_all()
    };
    write().map_err(|_| "local write")
}
pub fn lock(path: &Path) -> ResultOf<File> {
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "lock unavailable")?;
    check(path, false)?;
    // SAFETY: f remains open for the lifetime of this lock.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("busy");
    }
    Ok(f)
}
pub fn secret() -> ResultOf<String> {
    let mut key = [0; 32];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut key))
        .map_err(|_| "local entropy unavailable")?;
    Ok(format!("{:x}", Sha256::digest(key)))
}
pub fn identity(path: &Path) -> ResultOf<Value> {
    let m = fs::metadata(path).map_err(|_| "missing queue")?;
    if !path.is_absolute() || !m.is_dir() || path.canonicalize().ok().as_deref() != Some(path) {
        return Err("need canonical absolute directory");
    }
    Ok(json!([m.dev(), m.ino()]))
}

pub fn mapping(c: &Config, sandbox: Option<&Path>, program: &Path) -> ResultOf<String> {
    if !rules::id(&c.team, "T")
        || c.version != 2
        || !rules::id(&c.user, "UW")
        || c.channels.is_empty()
        || !c.host.strip_suffix(".slack.com").is_some_and(|h| {
            !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || !program.is_absolute()
        || !program.is_file()
    {
        return Err("check workspace and program");
    }
    let mut homes = vec![];
    for (channel, q) in &c.channels {
        if !rules::id(channel, "C")
            || !rules::safe(&q.queue)
            || !q.home.join("queue.json").is_file()
            || q.repository.as_ref().is_some_and(|r| {
                let valid = |s: &str| {
                    !s.is_empty()
                        && s != "."
                        && s != ".."
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
                };
                !r.split_once('/')
                    .is_some_and(|(owner, repo)| valid(owner) && valid(repo))
            })
            || sandbox.is_some_and(|d| !q.home.starts_with(d) || !q.cwd.starts_with(d))
        {
            return Err("check channel and queue");
        }
        homes.push((identity(&q.home)?, identity(&q.cwd)?));
    }
    Ok(hash(&json!([c, homes, program])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};

    fn with_state(test: impl FnOnce(&Path)) {
        struct Directory(PathBuf);
        impl Drop for Directory {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(secret().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let dir = Directory(dir);
        let path = dir.0.join("state.json");
        save(&path, &1).unwrap();
        test(&path);
    }

    #[test]
    fn snapshot_reopens_only_once_after_replacement() {
        with_state(|path| {
            let mut opens = 0;
            let data = read_with(path, true, || {
                opens += 1;
                if opens == 1 {
                    save(path, &2).unwrap();
                }
            });
            assert_eq!(data.unwrap(), b"2");
            assert_eq!(opens, 2);
            for snapshot in [false, true] {
                opens = 0;
                let result = read_with(path, snapshot, || {
                    opens += 1;
                    save(path, &3).unwrap();
                });
                assert_eq!(result.unwrap_err(), "local file changed");
                assert_eq!(opens, if snapshot { 2 } else { 1 });
            }
        });
    }

    #[test]
    fn an_unsafe_replacement_stops_the_snapshot() {
        with_state(|path| {
            let target = path.with_extension("other");
            save(&target, &2).unwrap();
            for kind in ["symlink", "hardlink", "public"] {
                let mut opens = 0;
                let result = read_with(path, true, || {
                    opens += 1;
                    fs::remove_file(path).unwrap();
                    match kind {
                        "symlink" => symlink(&target, path).unwrap(),
                        "hardlink" => fs::hard_link(&target, path).unwrap(),
                        _ => {
                            save(path, &3).unwrap();
                            fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
                        }
                    }
                });
                assert_eq!(result.unwrap_err(), "check owner and private file modes");
                assert_eq!(opens, 1);
                save(path, &1).unwrap();
            }
            fs::write(path, b"{").unwrap();
            assert_eq!(snapshot(path).err(), Some("invalid local data"));
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_len(8_388_609)
                .unwrap();
            assert_eq!(snapshot(path).err(), Some("local size limit"));
        });
    }
}

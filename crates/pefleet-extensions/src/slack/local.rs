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
    // SAFETY: geteuid has no arguments or preconditions.
    if m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
        || if dir {
            !m.is_dir()
        } else {
            !m.is_file() || m.nlink() != 1
        }
    {
        return Err("check owner and private file modes");
    }
    Ok(())
}
pub fn read(path: &Path) -> ResultOf<Vec<u8>> {
    check(path, false)?;
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "local read")?;
    let opened = f.metadata().map_err(|_| "local read")?;
    let named = fs::symlink_metadata(path).map_err(|_| "local read")?;
    if opened.ino() != named.ino() || opened.dev() != named.dev() {
        return Err("local file changed");
    }
    check(path, false)?;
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
        || !rules::id(&c.app, "A")
        || !rules::id(&c.user, "UW")
        || !rules::id(&c.bot, "UW")
        || c.bot == c.user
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

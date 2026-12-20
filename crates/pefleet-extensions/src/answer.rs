//! How an extension ends. The exit codes are those of `docs/EXTENSIONS.md`.

/// It has looked, and knows the answer.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// 0, and there is nothing to say
    Fine,
    /// 0, and this is what it has found out. Names of files can be in it, and those are bytes and not always a text.
    Says(Vec<u8>),
    /// 10: the worker has something to fix, and this is the request
    Fix(String),
    /// 10 with a path that need not be UTF-8
    FixBytes(Vec<u8>),
    /// 30 with a path that need not be UTF-8
    LaterBytes(Vec<u8>),
    /// 0, and this is what it has found out about a part of what it was asked. The text says why the rest is left out, for
    /// the standard error. A follower answers so.
    Partly(Vec<u8>, String),
}

/// It ends before it knows. With `?`, this goes from wherever it happens up to `main.rs`.
#[derive(Debug, PartialEq)]
pub enum End {
    /// 20: a person has to decide. Here too, names of files can be in the reason.
    Person(Vec<u8>),
    /// 30: ask again later
    Later(String),
    /// 30 too, with nothing on the standard output, and the reason on the standard error. A follower ends so.
    Unanswered(String),
    /// 1 too, with nothing said: a helper such as `github/covers` says no so.
    No,
    /// 1: the extension cannot work, and this is for whoever repairs it. It is never a yes.
    Broken(String),
}

/// Say this on the standard error at once: something that went wrong, while the extension goes on. If nobody hears it,
/// the answer stays the same.
pub fn tell(why: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{why}");
}

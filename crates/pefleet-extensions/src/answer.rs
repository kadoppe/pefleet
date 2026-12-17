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
}

/// It ends before it knows. With `?`, this goes from wherever it happens up to `main.rs`.
#[derive(Debug, PartialEq)]
pub enum End {
    /// 20: a person has to decide. Here too, names of files can be in the reason.
    Person(Vec<u8>),
    /// 30: ask again later
    Later(String),
    /// 30, with the reason on the standard error. A tracker says it there, because its standard output is the answer.
    LaterAside(String),
    /// 1: the extension cannot work, and this is for whoever repairs it. It is never a yes.
    Broken(String),
}

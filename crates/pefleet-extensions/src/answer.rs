//! How an extension ends. The exit codes are those of `docs/EXTENSIONS.md`.

/// It has looked, and knows the answer.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// 0, and there is nothing to say
    Fine,
    /// 10: the worker has something to fix, and this is the request
    Fix(String),
}

/// It ends before it knows. With `?`, this goes from wherever it happens up to `main.rs`.
#[derive(Debug, PartialEq)]
pub enum End {
    /// 20: a person has to decide
    Person(String),
    /// 30: ask again later
    Later(String),
    /// 1: the extension cannot work, and this is for whoever repairs it. It is never a yes.
    Broken(String),
}

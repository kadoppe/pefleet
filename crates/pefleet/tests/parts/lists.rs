//! Lists that grow with features. This reads the source and runs nothing.
//!
//! An array names its length in its type, such as `[&str; 41]`. Two branches that each add one entry then change the
//! same number: the second to land conflicts on that line, or it merges cleanly and does not compile. A slice, such as
//! `&[&str]`, names no length, so that line stays the same. Two branches that add an entry in the same place, such as
//! both at the end, still conflict there, so put a new entry next to the one it is closest to.

use std::fs;
use std::path::Path;

/// The lists that get an entry with a new setting, key of a step, command, option, kind of event or terminal: the
/// file, from the top of the repository, and the name of the constant. Add a list here when you make one of that kind.
const GROWING: &[(&str, &str)] = &[
    ("crates/pefleet/src/settings.rs", "DEFAULTS"),
    ("crates/pefleet/src/commands.rs", "ALONE"),
    ("crates/pefleet/src/options.rs", "REPEATABLE"),
    ("crates/pefleet/src/allow.rs", "GROUPS"),
    ("crates/pefleet/src/drivers/orca.rs", "NOT_FOR_WORKERS"),
    ("crates/pefleet-kernel/src/problems.rs", "KNOWN_KEYS"),
    ("crates/pefleet-kernel/tests/spec.rs", "STATES"),
    ("crates/pefleet-kernel/tests/spec.rs", "EVENTS"),
    ("crates/pefleet-kernel/tests/spec.rs", "COMMANDS"),
    ("crates/pefleet-kernel/tests/invariants.rs", "SHUT"),
];

#[test]
fn a_list_that_grows_names_no_length_in_its_type() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut problems = Vec::new();
    for (file, name) in GROWING {
        let text = fs::read_to_string(root.join(file)).unwrap();
        match type_of(&text, name) {
            None => problems.push(format!("{file} has no constant {name}. Change the list in this file.")),
            Some(kind) if names_length(kind) => problems.push(format!(
                "{file}: {name} is `{kind}`, which names its length. Make it a slice, such as `&[...]`."
            )),
            Some(_) => {}
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn an_array_names_its_length_and_a_slice_does_not() {
    let text = "/// x\nconst A: [(&str, &str); 41] = [\nconst B: &[&str] = &[\npub(crate) const C: [&str; 3] = [\n";
    assert_eq!(type_of(text, "A"), Some("[(&str, &str); 41]"));
    assert!(names_length(type_of(text, "A").unwrap()));
    assert!(!names_length(type_of(text, "B").unwrap()));
    assert!(names_length(type_of(text, "C").unwrap()));
    assert_eq!(type_of(text, "D"), None);
}

/// The type of a constant, between its name and the `=`
fn type_of<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let start = format!("const {name}:");
    text.lines().find_map(|line| {
        let line = line.trim_start();
        let line = line
            .strip_prefix("pub ")
            .or_else(|| line.strip_prefix("pub(crate) "))
            .unwrap_or(line);
        let rest = line.strip_prefix(&start)?;
        Some(rest.split_once(" =")?.0.trim())
    })
}

/// Whether a type ends in `; N]`, so that it says how many there are
fn names_length(kind: &str) -> bool {
    let Some((_, end)) = kind.rsplit_once(';') else {
        return false;
    };
    let digits = end.trim().trim_end_matches(']');
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

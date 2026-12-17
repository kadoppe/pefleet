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
    ("crates/pefleet/src/drivers/orca.rs", "NOT_FOR_ORCA"),
    ("crates/pefleet/src/drivers/reports.rs", "HOOKS"),
    ("crates/pefleet/src/project.rs", "NAMES"),
    ("crates/pefleet-extensions/src/main.rs", "EXTENSIONS"),
    ("crates/pefleet-kernel/src/problems.rs", "KNOWN_KEYS"),
    ("crates/pefleet-kernel/tests/spec.rs", "STATES"),
    ("crates/pefleet-kernel/tests/spec.rs", "EVENTS"),
    ("crates/pefleet-kernel/tests/spec.rs", "COMMANDS"),
    ("crates/pefleet-kernel/tests/invariants.rs", "SHUT"),
    ("crates/pefleet/tests/outside/scene.rs", "TERMINALS"),
    ("crates/pefleet/tests/parts/skills.rs", "OMITTED"),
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
    let text = "/// x\nconst A: [(&str, &str); 41] = [\nconst B: &[&str] = &[\npub(crate) const C: [&str; 3] = [\npub(super) static D: [u8; N] = [\nconst E: &[[u8; 4]] = &[\n";
    assert_eq!(type_of(text, "A"), Some("[(&str, &str); 41]"));
    assert!(names_length(type_of(text, "A").unwrap()));
    assert!(!names_length(type_of(text, "B").unwrap()));
    assert!(names_length(type_of(text, "C").unwrap()));
    assert!(names_length(type_of(text, "D").unwrap()));
    assert!(!names_length(type_of(text, "E").unwrap()));
    assert_eq!(type_of(text, "F"), None);
}

/// The type of a constant or static, between its name and the `=`, whatever its visibility
fn type_of<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let mut words = line.trim_start();
        if words.starts_with("pub") {
            words = words.split_once(' ')?.1;
        }
        let rest = ["const ", "static "]
            .iter()
            .find_map(|kind| words.strip_prefix(kind))?
            .strip_prefix(name)?
            .strip_prefix(':')?;
        Some(rest.split_once(" =")?.0.trim())
    })
}

/// Whether a type ends in `; N]`, so that it says how many there are. `N` may be a number or the name of a constant.
fn names_length(kind: &str) -> bool {
    let Some((_, end)) = kind.rsplit_once(';') else {
        return false;
    };
    let length = end.trim().strip_suffix(']').unwrap_or_default();
    !length.is_empty()
        && length
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

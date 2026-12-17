//! What the errands of several watchers say in the same way

/// The beginning of the ID of a commit, as it is in the key of an errand
pub fn short(oid: &str) -> String {
    oid.chars().take(12).collect()
}

/// The steps, with a number before each
pub fn numbered(steps: &[String]) -> String {
    let steps = (1..).zip(steps).map(|(n, step)| format!("{n}. {step}"));
    steps.collect::<Vec<_>>().join("\n")
}

/// What to leave alone, and what to do about a branch that is gone if the work was split. `segments` is the file that says so.
pub fn leave_alone(segments: Option<&str>) -> String {
    let segments = segments.map(|file| format!(
        " If a pull request was merged into a branch below it, its branch is no longer part of the stack: take its segment out of {file}, and base what was built on it, there and on GitHub, on the branch it was merged into."
    ));
    let segments = segments.unwrap_or_default();
    format!(
        "Leave merged branches alone. Do not reopen a closed pull request, and do not open another one for it.{segments}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_id_is_counted_in_characters() {
        assert_eq!(short("0123456789abcdef"), "0123456789ab");
        assert_eq!(short("ä"), "ä");
    }
}

//! `suite/ran`

use std::fs;

use crate::scene::Goal;

const RAN: &str = "suite/ran";

#[test]
fn suite_ran_compares_the_files() {
    let goal = Goal::new();
    let tested = goal.state("tested");
    let record = |text: &str| fs::write(&tested, text).unwrap();
    let no_record = || {
        let said = goal.run(RAN).answers(10, "");
        let expected = format!(
            "There is no record that all tests passed on your last commit. Clear the old record and capture the clean branch tip before running all required checks. Respect retry limits and ask if blocked. Only after all pass, verify HEAD and the clean branch still match that commit, update the suite report and write the captured ID alone to \"{}\"\n",
            tested.display()
        );
        assert_eq!(said.out, expected);
    };
    no_record();
    let tip = goal.tip("pefleet/a");
    record(&format!("{tip}\n"));
    assert_eq!(goal.run(RAN).answers(0, "").out, "");
    goal.git_in("a", &["commit", "-q", "--allow-empty", "-m", "empty"]);
    goal.run(RAN).answers(0, "");
    goal.commit("a", "x.txt");
    no_record();

    // Only the whole ID of a commit is a record, and nothing that also leads to it.
    record(&goal.tip("pefleet/a"));
    goal.run(RAN).answers(0, "");
    let tip = goal.tip("pefleet/a");
    for other in [
        "nonsense",
        "",
        "HEAD",
        "pefleet/a",
        &goal.tip("pefleet/a^{tree}"),
        &tip[..39],
        &format!(" {tip}"),
        &format!("{tip} "),
        &format!("{tip}\r\n"),
        &format!("{tip}\n{tip}\n"),
        &"1".repeat(40),
    ] {
        record(other);
        no_record();
    }
}

#[test]
fn suite_ran_looks_at_the_branch_and_not_at_the_worktree() {
    let mut goal = Goal::new();
    fs::write(goal.state("tested"), goal.tip("main")).unwrap();
    goal.git_in("a", &["checkout", "-q", "--detach", "main"]);
    goal.run(RAN).answers(10, "no record");
    // Without a branch of its own, the goal is wherever the worktree is.
    goal.set = vec![("PEFLEET_GOAL_BRANCH", "".into())];
    goal.run(RAN).answers(0, "");
    goal.set = vec![("PEFLEET_GOAL_BRANCH", "none".into())];
    goal.run(RAN).answers(1, "cannot read refs/heads/none");
}

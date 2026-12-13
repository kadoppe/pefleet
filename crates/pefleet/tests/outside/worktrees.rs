//! Goals with a worktree of their own

use crate::scene::play;

#[test]
fn clean_removes_the_worktree_of_a_done_goal_and_keeps_its_branch() {
    play(|s| {
        s.repository();
        s.run("add a A");
        s.run("add b B");
        s.behave("a", "commit:from-a.txt");
        s.behave("b", "working");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        let work = s.tip("pefleet/a");

        s.run("clean");
        assert!(!s.worktree("a").exists());
        assert_eq!(s.tip("pefleet/a"), work);
        assert!(s.goal("a")["worktree"].is_null());
        assert_eq!(s.goal("a")["branch"], "pefleet/a");
        assert!(s.worktree("b").exists());
        assert_eq!(s.closed(), 1, "only the place of a is closed");

        s.refused("clean b");
        assert!(s.worktree("b").exists());
    });
}

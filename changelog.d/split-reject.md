### Fixed

- A goal whose work was split goes on if you send it back to `impl` or another step that works on the branch of the goal, also if its worker is gone. Before, it was parked with "the existing worktree is on another branch", because the worktree was still on the branch of a segment. Now pefleet [switches it back](https://github.com/kadoppe/pefleet/blob/main/docs/WORKTREES.md#a-goal-that-goes-back) if nothing is uncommitted there, and tells the worker about the other branches. Otherwise the reason says what you have to do. If a goal of `full-pr` is parked like this now, use `pefleet continue`.
- After such a rejection, the request for `impl` tells the worker to bring over fixes that only the segments have, and to leave the segments themselves to the step `split`.

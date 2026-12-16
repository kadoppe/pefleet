### What you have to do

- Only if a goal was split into several branches before 0.13.0, and you send it back to `impl` or another step that works on the branch of the goal: if it is parked because "No step of the goal is known to have ended there", switch its worktree to the branch of the goal and use `pefleet continue`. See [A goal that goes back](https://github.com/kadoppe/pefleet/blob/main/docs/WORKTREES.md#a-goal-that-goes-back).

### Changed

- pefleet no longer reads `segments.json` to find the branches of a goal that was split. It goes by `other_branches` in `queue.json` alone, the branches on which a step or an errand has ended. So if the worker has stopped on a segment on which none has, and you send the goal back, the goal is parked and you switch the worktree yourself. The request names only the branches in `other_branches`. The checks and watchers that come with pefleet read `segments.json` as before.

### Changed

- For work that was taken over with `adopt`, `pefleet list` and `pefleet clean` say when that was and with which agent. `clean` and `rm` also say how to end that agent if nobody needs it, because pefleet never does that itself.

### Fixed

- `pefleet clean` no longer removes the worktree of work that was taken over without its agent while a worker still runs there whose place pefleet does not know. It keeps the worktree and says so, as for any other goal.
- If an agent that was taken over has ended and pefleet has started a new worker, the goal no longer counts as one with that agent.

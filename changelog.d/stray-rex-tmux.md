### Fixed

- In Rex and tmux, a goal that gets the ID of a removed one no longer starts a second agent in the same worktree while the old agent is still there. The goal is parked, and the reason names the old agent and where it is. Without worktrees, this also holds for an agent of another queue that has the same ID and works in the same repository.
- With `exit-empty off` in the file of `PEFLEET_TMUX_CONF`, pefleet notices that a worker is gone also if it was the last one on the server. Before, its goal could not go on, because tmux seemed to give no answer.

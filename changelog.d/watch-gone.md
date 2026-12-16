### Fixed

- If the worktree of a done goal is gone, its watchers do not run any more. Before, they ended with "it is broken", and `pefleet inbox` showed the goal as one that needs you until you removed it. Such notes from before are not shown any more either.
- If the worktree of a goal at a gate is gone, you are notified once, with the command that puts it back. Before, each watcher said that it was broken.
- `pefleet inbox` no longer says "a watcher has found something" if the watcher is broken or could not run. In `pefleet state`, `needs_person` has the new key `broken` for that.

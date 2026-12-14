### Added

- `check` and `doctor` name a line in `pefleet.conf` that runs a command instead of setting a value, such as `PEFLEET_WORKTREE_SETUP=npm ci` without quotes, and show the line to write instead. Commands that look as if they were meant are left alone, so it does not find every such line.
- `init` and `doctor` say if git does not ignore the queue and the logs, with the line for `.gitignore`. If you commit other files of that directory on purpose, they say nothing about those.

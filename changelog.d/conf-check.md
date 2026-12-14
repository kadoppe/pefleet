### Added

- `check` and `doctor` name a line in `pefleet.conf` that runs a command instead of setting a value, such as `PEFLEET_WORKTREE_SETUP=npm ci` without quotes, and show the line to write instead. A file that really is a script is fine as before.
- `init` and `doctor` say if git does not ignore the queue and the logs, with the line for `.gitignore`. If you commit other files of that directory on purpose, they say nothing about those.

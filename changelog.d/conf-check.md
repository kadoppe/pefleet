### Added

- `check` and `doctor` give a hint if a simple line in `pefleet.conf` lacks quotes, such as `PEFLEET_WORKTREE_SETUP=npm ci`. bash then runs `ci`, and the setting has no effect. They do not find every such line, and `check` still ends with 0.
- `init` and `doctor` say if git does not ignore the queue and the logs, with the line for `.gitignore`. If you commit other files of that directory on purpose, they say nothing about those.

### Added

- pefleet reads `.worktreeinclude`, as Claude Code and other tools do: a file at the top of the repository that names ignored files, such as `.env.local`, for each new worktree. It has the syntax of `.gitignore`. Nothing is copied because of it until you have allowed it with `pefleet allow`, and no work stops until then. `PEFLEET_WORKTREE_COPY` and `--copy` add to it. See "Copying untracked files" in the documentation.

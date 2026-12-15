### Fixed

- New files that your setup command has left in a worktree, and that git does not ignore, no longer keep the worktree of a finished goal. `pefleet clean` and the cleaning up in the rounds remove it if nobody has changed these files, and if there is nothing else that is not committed. A file that the worker has changed or added still keeps it. This holds for setups that run from now on. See [Running a setup command](https://github.com/kadoppe/pefleet/blob/main/docs/WORKTREES.md#running-a-setup-command).

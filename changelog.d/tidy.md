### What you have to do

- **pefleet now cleans up after finished goals by itself, also after those that are done already.** When a goal is done and its commits are in the branch they were meant for, the next round deletes its worktree **with the files that git ignores, such as build output or a local `.env`**, closes the worker's place with everything that is open in it, deletes its branch and removes it from the queue. A goal that you have cleaned with `clean` leaves the queue too. Its notes in `goals/<id>/` stay, with its entry in `goal.json`. Never deleted: a branch that is not merged, a worktree with uncommitted or untracked files, work that you took over with `adopt`, and anything on a remote. As long as the terminal does not answer, everything stays. **To turn it off, put `PEFLEET_TIDY=0` into `pefleet.conf` before you start the daemon with the new version.**
- **`run` goes on until local work is merged.** Before, it ended when all goals were done. If a script waits for its end, set `PEFLEET_WAIT_HUMAN=0`. Work that was squashed or rebased is not recognised: `pefleet clean ID` ends it. Worktrees with initialised submodules cannot be removed by git, so for those only `pefleet rm ID` does, as for goals whose repository is gone. Goals with a step that pushes do not keep it running.
- **A finished goal disappears from `queue.json`, `list` and `times`.** Programs that wait for the status `done` there should use `pefleet wait` or look for `goals/<id>/goal.json`. `--after` cannot name such a goal any more, and its ID can be used again only after `pefleet rm ID`, which deletes its notes.

### Added

- `pefleet tidy` cleans up once, by hand, and says for each finished goal that stays why it does. `list` says it too.
- `pefleet wait` reports the event `kept`: a goal whose work is merged cannot be cleaned up, for example because of an untracked file.

### Changed

- `clean` takes a goal out of the queue with the next round, unless `PEFLEET_TIDY=0` is set. Its branch stays if it is not merged.
- `clean` closes the place of the worker before it removes the worktree. If the terminal does not answer or does not close the place, or if another agent is in that place in Herdr, it fails and the worktree stays. Workers that were taken over keep running as before, so it does not ask the terminal about them.
- `rm` also deletes the notes of a goal that has left the queue.

### Fixed

- `clean` no longer deletes untracked files if `status.showUntrackedFiles` is `no`, nor changes in files that are marked `skip-worktree` or `assume-unchanged`, nor another worktree inside an ignored directory. It keeps such a worktree and says why.
- `reset` while a worktree is being removed no longer makes the goal forget the worktree that it gets after that.


### Added

- `pefleet start` runs the daemon in the background, so it no longer needs a window. It goes on when you close the terminal. `run` still runs it in the foreground.
- `list` says on the standard error if no daemon runs although there is something to do. The table stays the same.
- The log says where pefleet crashed, and when the daemon was stopped. Before, the place of a crash was only on the screen, and the end nowhere.

### Changed

- You can close the Herdr pane in which you started the daemon with `pefleet start`. It should also work to start it outside of Herdr, but that has never been tried. If you use a named session of Herdr, set `HERDR_SESSION` there.
- `stop` waits until the daemon has ended, for up to 10 seconds. You can use `start` right after it.
- The daemon ends before its next round if `.pefleet` has been removed, moved or replaced. Before, it went on where nobody could find it, next to a new one.
- `wait` names `pefleet start` when no daemon runs.

### Fixed

- A daemon that was killed no longer counts as running when another program has got its process number. `stop` would have ended that program. This does not hold yet for a daemon of 0.6.0 or older. If `start` says that such a daemon runs and it does not, remove the file that it names.

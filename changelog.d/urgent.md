### Added

- `pefleet urgent ID` puts a goal first. It comes before all others in line, and one such goal at a time also starts although `PEFLEET_MAX_PARALLEL` goals run already. The command says what the goal still waits for. `--off` takes the mark back, and it ends when the goal is done. Restart the daemon after the update, because an older one ignores the mark.

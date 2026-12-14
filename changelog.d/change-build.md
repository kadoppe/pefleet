### Added

- `pefleet change ID` changes a goal that is in the queue, without stopping the daemon: what it waits for (`--after`, `--not-after`), its prompt until it has started (`--prompt`), and its place (`--first`, `--ahead-of ID`). With `--pipeline NAME`, it gets the steps that it has not begun from a pipeline, for example after you have removed a step from that. The answer says whom it has passed, what it waits for now and what its branch will start from.
- `pefleet add` has `--first` and `--ahead-of ID` too.
- pefleet counts how often you have put other goals ahead of one that has not started. `pefleet list` shows it from the second time on, and `pefleet state` has it in `passed`.

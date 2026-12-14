### Changed

- `pefleet rm` refuses a goal that others name in `after`, and says how to change them first. Before, the others waited for ever, a running daemon could end with "nothing left to do", and rounds and `add` refused the queue.

### Fixed

- If pefleet is killed while it applies a verdict from another tool, the next round takes the file up again. Before, it stayed in `verdicts/` under a hidden name, and the gate stayed shut. Files that an earlier version has left there are taken up too. Those that were applied already or are for an earlier stop go to `verdicts/ignored/`.
- A git that hangs, for example because a disk does not answer, no longer holds up all goals at the questions that a round asks about a goal. Each has a limit of 60 seconds now. Then the round goes on, and asks again in the next one. Creating and removing a worktree still has no limit.

### Changed

- `pefleet rm` refuses a goal that others name in `after`, and says how to change them first. Before, the others waited for ever, a running daemon could end with "nothing left to do", and rounds and `add` refused the queue.

### Fixed

- If pefleet is killed while it applies a verdict from another tool, the next round takes the file up again. Before, it stayed in `verdicts/` under a hidden name, and the gate stayed shut. If another program has the number of the old process by now, the file waits until that program ends. Files that an earlier version has left there are taken up too. Those that were applied already or are for an earlier stop go to `verdicts/ignored/`.
- A git that hangs no longer holds up a round for ever at the questions that pefleet asks it. Each has a limit of 60 seconds now. Then the round goes on with the other goals, and the goal stays as it is until its timeout. Creating and removing a worktree still has no limit. If git hangs in the repository of the queue itself, the daemon stops and says so, as it does if git cannot tell whether the repository tracks the queue.
- If `git status` fails in a worktree, the work no longer counts as finished. Before, that looked like a worktree without changes.

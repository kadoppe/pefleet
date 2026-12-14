### Changed

- `tick`, `run`, `start` and `tidy` refuse a queue with a value of the wrong type, such as `"timeout_min": "1h"`, as they refuse other problems of the queue. Before, they began, and no goal went on.
- `queue.problem` in `pefleet state` also says if a value in the queue is wrong or two goals have the same ID. The goals are there all the same then, and the exit code is 0. If the queue cannot be read at all, everything is as before.

### Fixed

- If somebody edits `queue.json` while the daemon runs, and leaves a value of the wrong type or two goals with the same ID, you are notified once, with the goal and the key that are wrong, and the log has one entry. Before, all goals stood still, the daemon wrote some lines in every round, and nobody was told. `list`, `state` and `top` say it too, and still show the goals.
- The daemon goes on by itself after the repair, also with a goal that was being launched at that moment. Before, this goal stayed in `launching` until the next start of the daemon. The answer of a check or a watcher is no longer lost either.

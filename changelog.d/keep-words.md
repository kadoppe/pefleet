### What you have to do

- If a script of yours names several goals in one `approve`, `accept`, `done`, `reset` or `rm`, give each goal a command of its own. Only the first one counted before, and now the command fails.

### Changed

- `approve`, `accept`, `done`, `reset` and `rm` refuse more words than one ID, change nothing then, and say what to use instead. `pefleet approve ID but rename it first` used to approve and to ignore the rest.

### Fixed

- The text of `pefleet continue ID TEXT` is no longer lost if the worker is gone or the request does not arrive. pefleet keeps it in the queue, as `instructions`, until a worker has it: a new worker gets it with its request, and otherwise the next `continue` sends it again. If you give another text then, the worker gets both.

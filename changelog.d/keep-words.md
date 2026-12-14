### Changed

- `approve`, `accept`, `done`, `reset` and `rm` refuse more words than one ID, change nothing then, and say what to use instead. `pefleet approve ID but rename it first` used to approve and to ignore the rest. A script that names several goals in one of these commands has reached only the first one, and fails now.

### Fixed

- The text of `pefleet continue ID TEXT` is no longer lost if the worker is gone or the request does not arrive. pefleet keeps it in the queue, as `instructions`, until a worker has it: a new worker gets it with its request, and otherwise the next `continue` sends it again. If you give another text then, the worker gets both.

### Added

- `pefleet approve ID --tell "rename it first"` opens a gate and tells the worker something for its next step. The text can also come from a file with `--prompt-file`. It is kept until a worker has it, and if no step with a worker follows, nothing is approved. [Approving and rejecting](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#approving-and-rejecting) says more.

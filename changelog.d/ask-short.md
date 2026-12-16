### Changed

- The worker that gets a question from `pefleet ask` or `?` in `inbox` is told to answer first in one to three sentences with the reason, and to add more only if the answer would be wrong or misleading without it. See [Asking the worker something](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#asking-the-worker-something).

### Fixed

- `pefleet ask ID`, which only shows the answer, no longer says that nobody waits for news of the queue.

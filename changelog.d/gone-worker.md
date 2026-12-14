### Added

- With `PEFLEET_ERRAND_NEW_WORKER=1`, a goal that waits at a gate is watched also if its worker is gone. If a watcher finds something to fix, such as a merge conflict or a failed CI, a new worker starts for the errand, and you are notified. This is off by default, because such a worker may push. "If the worker is gone" in `docs/EXTENSIONS.md` says when none starts.

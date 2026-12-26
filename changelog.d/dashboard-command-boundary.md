### What you have to do

- Install `pefleet-dashboard` with protocol 1 beside the resolved `pefleet` executable or set `PEFLEET_DASHBOARD` to its trusted absolute path before upgrading if you use `pefleet top` or `pefleet state --html`. Both built-in views are gone. Inbox and workers need no dashboard.

### Added

- `pefleet state --all --stream` prints each queue's JSON as it becomes available, so one slow queue does not delay updates from the rest.

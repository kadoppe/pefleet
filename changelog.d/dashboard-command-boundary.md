### What you have to do

- Replace calls to `pefleet top` and `pefleet state --html` before upgrading. Both commands are gone. Install and call a separate viewer directly, or read JSON with `pefleet state`. Inbox and workers need no viewer.

### Added

- `pefleet state --stream` prints live JSON updates. Add `--all` for an initial queue list, independent updates and notices when queues become idle.

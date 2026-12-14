### What you have to do

- If you always have less than 5 GB of free disk space and do not mind, set `PEFLEET_MIN_FREE_GB=0` in `pefleet.conf`, or a lower limit. Otherwise no new goal starts any more.

### Added

- With less than 5 GB free on the disk of the queue or of the worktrees, no new goal starts, and you are notified once. Goals under way go on, and new ones start again by themselves when there is room. `list`, `top`, `doctor` and `wait` say why no goal starts. [Running a queue](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#when-little-disk-space-is-left) has the details.
- `pefleet state` has the key `disk`, and `disk` as another `kind` in `waits_for`.

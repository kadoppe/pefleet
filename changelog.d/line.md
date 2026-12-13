### What you have to do

- **Goals start in another order,** also with your own pipelines. No goal takes a resource any more that a goal ahead of it needs, see "Who goes first" in the README. A goal under way can therefore become `waiting` between two steps to let another one pass.
- **Scripts that read `pefleet next` or `(ready)` in `pefleet list`** get fewer goals. `next` leaves out goals that have to let another one pass. `(ready)` now means that the next round starts the goal. Where only a slot is missing, `list` shows `slot`, and where a goal ahead needs the resource, `turn:ID`.
- **To let approved goals land without waiting for a slot,** restart the daemon. Goals that are in the queue already have a copy of their steps: stop the daemon, add `"past_limit": true` to their step `land` in `queue.json`, run `pefleet check`, and start it again. Copies of the shipped pipelines and pipelines of your own need the key too. Without it, they go on working as before, apart from the order.

### Added

- The last step of a pipeline can have `past_limit`. It then begins although `PEFLEET_MAX_PARALLEL` goals run already, and before other goals. `land` in `full-trunk` and `quick-trunk` has it, so an approved goal lands as soon as `suite` and `land` are free.

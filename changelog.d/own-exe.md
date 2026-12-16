### What you have to do

- Only if you update while workers run, and the `PATH` has another pefleet than the one that you use, or none: these workers do not have the permission for the path of pefleet yet. Answer their dialog once when they write the card for a gate, and use `pefleet continue` if the goal is parked. The same goes for workers that you have taken over with `adopt`, and for another agent than Claude Code.

### Fixed

- A worker now reaches the pefleet that has sent it the request. If the `PATH` has another one, or none, the request names the path. Until now, a worker could call an older one that did not understand the card, and the gate had none. Workers get [the permission](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#writing-a-card) for it from pefleet.

### Added

- `pefleet doctor` says if the `PATH` has another pefleet, with its version, or none.

### What you have to do

- Only if the `PATH` of pefleet has another pefleet than the one that you use, or none: requests now call pefleet by its path. Workers that run during the update lack the permission for that. Answer their dialog when they write a card, and use `pefleet continue` if the goal is parked.
- In the same case, if you use another agent than Claude Code, or take workers over with `adopt`: allow them `card` with the path too. `pefleet doctor` prints the path.

### Fixed

- A worker now reaches the pefleet that has sent it the request. If the `PATH` has another one, or none, the request names the path. Until now, a worker could call an older one that did not understand the card, and the gate had none. Workers get [the permission](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#writing-a-card) for it from pefleet.

### Added

- `pefleet doctor` says if the `PATH` has another pefleet, with its version, or none.

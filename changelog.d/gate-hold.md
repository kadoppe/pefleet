### Added

- `pefleet pause ID` lets a goal rest at its gate, for example while its reviewer is away: no watcher runs for it, no errand is sent, and its follower is not asked, until `pefleet pause ID --off`. Approving, rejecting and removing it work as before. At a gate with `hold`, the pause gives up the resources of the goal for other goals. `list`, `inbox`, `state`, `gates` and `wait` say that it is paused, and `card --ask --all` leaves it out. A daemon that was started before the update does not know pauses: stop it and start it again before you use one.
- `p` in `inbox` pauses the chosen gate, or ends its pause. Paused gates are counted in the top line and shown with `h`.

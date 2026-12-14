### Added

- `pefleet insights` names the three places where a goal waited for a person longest, at a gate or parked, with the time and whether it is still there. `--json` has all of them in `person.waits`.
- `pefleet insights` has a line `READY` about goals that have not started although nothing that they come `after` is left: how many there are, and how long such goals waited while all slots were taken. `--json` has this in `not_started`. The numbers "in line" never counted these goals, and now say "under way in line".

### Changed

- `pefleet insights` shows what it measured also if too few goals moved to say what to change. With so few, causes of waiting that are too small for a line otherwise have one too. Before, it only said that it cannot tell.

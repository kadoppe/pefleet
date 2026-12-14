### Added

- `pefleet add ID PROMPT --from URL` says which issue a goal is about. pefleet notes that the issue is taken, and refuses a second goal from it unless you add `--again`, also after `rm`, `clean` and cleaning up. It also refuses an issue whose text comes from somebody who is not in `PEFLEET_TRACKER_PEOPLE`, unless somebody who is has accepted it. The worker, `list`, `gates` and `state` get the address. See "Goals from issues" in the documentation.
- `pefleet issues` shows the open issues that are accepted, and those that goals were made from.
- Both need a tracker, a new kind of extension. `tracker/github` comes with pefleet and only reads. Without `PEFLEET_TRACKER`, nothing changes, except that the objects of `gates` and `state` have a new key `from`, which is `null` then.

### Added

- Ask the add-goals skill what remains on a taken Planned issue and select one distinct outcome. Preview it with `pefleet issues --planned --next URL --json`. An explicit `add --planned-next` can start that work once.

### Changed

- A manual `add --again` refuses if another goal took the same issue while it was being checked. Inspect the new goal before deciding what remains.

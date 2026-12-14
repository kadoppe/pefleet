### Changed

- pefleet starts fewer git processes. A round in which nothing happens, with goals that wait for their merge, starts less than half as many as before.

### Fixed

- A goal no longer counts as being on another branch when it is done, only because a tag has the same name as its branch.

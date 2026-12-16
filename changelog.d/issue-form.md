### Added

- `pefleet add --from` says what an issue lacks that a worker needs to know: the problem, when it is done, what is out of scope, and what is already decided. The goal is added all the same. A project can replace the check `issue/form` with one of its own, which can also refuse an issue. `PEFLEET_ISSUE_CHECK=0` switches it off. Without a tracker, nothing changes.
- The skill `add-goals` knows which part of an issue belongs where in the text of a goal. It can also file an issue in this form, after a yes to the exact text.

### Changed

- The forms for issues of pefleet also ask when the work is done, what is out of scope and what is already decided. These fields are optional.

### Changed

- The follower `follow/github` is a program in Rust now and no longer a bash script. Its name, input, output and exit codes stay the same, and it needs no jq any more.
- If GitHub describes one pull request in a form that `follow/github` does not expect, only the goals of that pull request are left out. Until now, the follower could fail as a whole, or drop the other pull requests that it had asked about together with that one.

### Fixed

- `follow/github` leaves a goal out if a field is missing in the answer of GitHub about one of its pull requests. Until now, it could take a missing field for one without a value, for example checks for none.

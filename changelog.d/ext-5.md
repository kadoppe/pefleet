### Changed

- The follower `follow/github` is a program in Rust now and no longer a bash script. Its name, input, output and exit codes are the same, and it needs no jq any more.

### Fixed

- `follow/github` leaves a goal out if a field is missing in the answer of GitHub about one of its pull requests. Until now, it could take a missing field for one without a value, for example checks for none.

### Changed

- `github/mergeable` and `github/merge` are programs in Rust now and no longer bash scripts. Their names, settings, output and exit codes stay the same, and they need no jq any more. `github/mergeable` asks the follower as a part of itself, and no longer starts `follow/github`.

### Fixed

- `github/mergeable` says no, or asks again later, if a field is missing in the answer of GitHub, or does not have the form that GitHub promises. Until now, a missing state of the checks could count as no checks, and with `PEFLEET_GITHUB_MERGE_UNCHECKED=1` such a pull request could be merged. A missing review decision could count as no review being required.

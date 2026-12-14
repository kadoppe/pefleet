### Fixed

- `github/pr` never takes the pull request of somebody else for that of the goal. This could happen if `segments.json` was blank or named no branch, and during an errand the check could even pass that way. Such a file is now something for the worker to fix.
- `github/pr` and `github/screenshots` ask again later if the GitHub CLI succeeds but prints nothing. Until now, they told the worker that there was no pull request or no screenshot.
- With `PEFLEET_GITHUB_CLOSE_STALE=1`, an old draft no longer stays open for good if GitHub gives no answer about it once.
- `github/pr` no longer replaces its list of pull requests with an empty one if jq is killed, and `github/screenshots` says so if that list is blank. `github/ci` no longer sends an errand about an ignored check if jq is killed.

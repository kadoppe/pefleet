### Fixed

- `github/pr` no longer asks GitHub about a branch without a name, for which GitHub answers with the pull requests of everybody. This could happen if `segments.json` was blank or named no branch, and during an errand the check could even pass that way. Such a file is now something for the worker to fix.
- `github/pr` and `github/screenshots` ask again later if the GitHub CLI succeeds but prints nothing. Until now, they told the worker that there was no pull request or no screenshot.
- With `PEFLEET_GITHUB_CLOSE_STALE=1`, an old draft no longer stays open for good if GitHub gives no answer about it once, or if the GitHub CLI prints a hint beside the answer, as it does when a coding agent calls it. If `prs.json` in the state directory of the goal cannot be read, the check now says so instead of forgetting the drafts in it.
- `github/pr` no longer replaces its list of pull requests with an empty one if jq is killed, and `github/screenshots` says so if that list is blank. If jq is killed, the checks and watchers for GitHub now say that they are broken, instead of finding a fault that is not there or missing one.

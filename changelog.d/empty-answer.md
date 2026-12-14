### Fixed

- With jq 1.6, as in Ubuntu 22.04, checks and watchers no longer take an empty file or answer for a good one. `github/pr` could pass although a pull request was merged without the latest commits, and with `PEFLEET_GITHUB_CLOSE_STALE=1` it could close a pull request about which GitHub had said nothing. `github/ci` and `github/conflicts` stayed silent about a blank `prs.json`, and `split/check` gave a confusing reason for a blank `segments.json`.

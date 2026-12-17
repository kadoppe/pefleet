### Changed

- The watcher `github/ci` and the checks `github/pr` and `github/screenshots` are programs in Rust now and no longer bash scripts. Names, settings, output and exit codes are the same, and they need no jq any more. A goal that is under way goes on with its `prs.json`, and a copy of an old script in your `extensions/` goes on working.
- The script of `github/screenshots` is an [example](https://github.com/kadoppe/pefleet/blob/main/docs/EXTENSIONS.md#examples-to-read) now, for people who write extensions of their own.

### Fixed

- `github/ci`, `github/pr` and `github/screenshots` ask again later if a field is missing in an answer of GitHub. Until now, `github/ci` could take that for a commit without checks.
- `github/pr` no longer tells the worker that a merge lacks commits if git failed to compare them. It ends as broken then.

### Changed

- The tracker `tracker/github` and the check `issue/form` are programs in Rust now and no longer bash scripts. Names, settings, output and exit codes are the same, and issues on GitHub need no jq any more. A copy of an old script in your `extensions/` goes on working.
- The script of `issue/form` is an [example](https://github.com/kadoppe/pefleet/blob/main/examples/extensions/issue/form) now. For other headings, copy it from there and change the list at its top, as before.

### Fixed

- `tracker/github` asks again later if an answer of GitHub lacks a field or makes no sense. Until then, it could take a missing time of the last edit for none, or stop at a broken page of accepted issues and leave out the rest.

### Changed

- The checks `suite/ran` and `trunk/merged`, the conditions `gate/docs` and `gate/small`, and their helpers `changes/list` and `changes/protected` are programs in Rust now and no longer bash scripts. Names, settings, output and exit codes are the same. A copy of an old script in your `extensions/` goes on working.
- The scripts of `suite/ran`, `trunk/merged` and `gate/docs` are [examples](https://github.com/kadoppe/pefleet/blob/main/docs/EXTENSIONS.md#examples-to-read) now, for people who write extensions of their own.

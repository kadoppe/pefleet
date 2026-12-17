### Changed

- The checks `split/check` and `review/ran`, and `split/parts`, which a review asks for the parts of a goal, are programs in Rust now and no longer bash scripts. Names, settings, output and exit codes are the same, and they need no jq any more. A copy of an old script in your `extensions/` goes on working.

### Fixed

- `split/check` no longer sends the worker back if git itself has failed. It ends as broken then.
- `review/ran` no longer overlooks a review, or that one has failed, if the text beside it in the transcript was cut in the middle of an emoji.

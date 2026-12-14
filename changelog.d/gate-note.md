### Changed

- The `note` of a gate can contain the placeholders of the prompt files, so `"note": "read {{state}}/design.md"` says where the file is. `list`, `gates`, `state`, `top` and notifications show the note with the values, and `queue.json` keeps it as you wrote it. A placeholder without a value, and braces that name none, are shown as they are.
- The gates of the shipped pipelines say where the design is (`full-pr` and `full-trunk`), and on which branch an approval puts the work (`full-trunk` and `quick-trunk`). Goals that are in the queue already keep their old notes.

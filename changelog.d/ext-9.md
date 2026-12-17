### Changed

- The watcher `github/comments`, the check `github/answers` and the helper `github/proposal` are programs in Rust now and no longer bash scripts. Names, settings, output, exit codes, the keys of errands and the files in `proposals/` stay the same, so a card that waits in `pefleet inbox` and an errand that a worker has goes on after the update, and nothing is posted twice on GitHub. They need no jq any more.

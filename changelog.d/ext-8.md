### Changed

- The watcher `github/ask-again` and the helpers `github/open-comments` and `github/covers` are programs in Rust now and no longer bash scripts. Names, settings, output, exit codes and the file `ask-again.json` stay the same, so a question that waits in `pefleet inbox` goes on after the update, and nobody who was asked is asked again. They need no jq any more.

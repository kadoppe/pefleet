### Changed

- The watcher `github/conflicts` is a program in Rust now and no longer a bash script. Its name, settings, requests and exit codes are the same, and it needs no jq any more. The other extensions that come with pefleet follow, one after the other. If you want one to do something else, write [one of your own that calls it](https://github.com/kadoppe/pefleet/blob/main/docs/EXTENSIONS.md#shipped-extensions-in-rust). A copy of the old script in your `extensions/` goes on working.
- pefleet has a second program for this, `extensions/pefleet-extensions`. Homebrew, the package, the archives and `cargo build --release` bring it. Only if you put an installation together by hand, you have to copy it too.

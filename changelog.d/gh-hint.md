### Fixed

- If GitHub refuses something, the checks and watchers in `github/`, `github/merge` and `follow/github` give the error as the reason again. `gh` 2.107 prints a hint after some errors, and they took the last line of that instead.

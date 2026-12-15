### Fixed

- If GitHub refuses something, the checks and watchers in `github/` and the follower `follow/github` give the error as the reason. `gh` 2.107 can print a hint after an error, and they took the last line of that instead.

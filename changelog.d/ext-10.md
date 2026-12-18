### What you have to do

- The package for Debian and Ubuntu and the formula for Homebrew no longer bring jq, because no extension that comes with pefleet needs it any more. If you have jq only because pefleet brought it, `sudo apt autoremove` or `brew autoremove` can remove it. If extensions of your own use jq, install it yourself: `sudo apt install jq` or `brew install jq`. `pefleet doctor` says if an extension needs it and it is missing.

### Changed

- The review tool `review/crit` is a program in Rust now and no longer a bash script. Its name, input, output and exit codes stay the same, and it needs no jq any more.

### Fixed

- `review/crit` ends the server that crit has started for a review whichever way the review ends: also when crit is killed or cannot list the comments, when crit itself does not end after it is told to, and when the server does not end after it is told to. Before, a server could stay behind, and the next review could find its port taken. A server that ran before the review is still left alone.

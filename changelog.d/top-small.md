### Added

- `pefleet top` also works in small terminals, from 40 columns and 8 lines on. Below 110 x 38, it shows words instead of curves.
- In `pefleet top`, select a goal with the arrow keys and press enter to see why it needs you, how long each step took, what to type to let it go on, and how to see its worker and its changes. `?` shows all keys.
- `pefleet top` respects `NO_COLOR`. It uses plain characters with `--ascii`, and by itself if the terminal cannot show the others in one column.
- `pefleet state` says for each goal what you can type to let it go on (`commands`), the command that shows its worker (`look` in `worker`), and the one that shows its changes (`diff`).

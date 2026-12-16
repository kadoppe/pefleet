### Added

- An extension can ask you something in `pefleet inbox` and act on your answer itself: `pefleet card NAME --to PROGRAM` asks, `pefleet card --state NAME` says whether there is an answer, and `pefleet card --take NAME --to PROGRAM` reads it. `pefleet wait` says nothing about such an answer, and no agent uses it up. With `--with ID`, the question ends when that goal is done. See [Asking a person](https://github.com/kadoppe/pefleet/blob/main/docs/EXTENSIONS.md#asking-a-person).
- A card with `options` can name the one that the key `y` stands for, such as `"yes": 1`.
- Extensions get `PEFLEET_PROGRAM`, the path of the pefleet that runs them.

### Added

- You can answer in `pefleet inbox`: `y` and `n` for a yes or no, a number for one of the options, and `a` for a text. The text is typed at the bottom of the screen, also with an input method such as that for Japanese, and enter sends it. Ctrl-G opens your editor for a long one. `u` takes an answer back until somebody has read it. At a gate, you can send a text, and still say yes or no in the chat or with `approve` and `reject`. See [Answering](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#answering), also for what an answer proves and what not.
- `pefleet card --take` gives an agent the answer, once. `pefleet card --close NAME --say TEXT` tells the person in `inbox` what came of it. `pefleet wait` ends with the new event `answer`, and `pefleet wait --card NAME` waits for single cards, also without a queue. See [Reading an answer](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#reading-an-answer).
- A card can have `options`, two to six answers to choose from. It says so if the worker of a goal has written it.
- You get a notification when an agent writes a card with a new question that is about no goal.

### Changed

- `pefleet inbox` has the keys of vim: `j`, `k`, `g`, `G`, Ctrl-D and Ctrl-U. The arrows still work.
- What you paste into `pefleet top` or `pefleet inbox` no longer presses keys there, if the terminal marks what is pasted, as most do.
- `pefleet card` does not replace or close a card with an answer that nobody has read.

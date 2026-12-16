### Added

- You can open the work of a goal in your review tool from `pefleet inbox`. Set `PEFLEET_REVIEW_TOOL=review/crit` for [crit](https://crit.md), and press `r` at a gate. The address is then at the top of the entry. If you finish with comments, the goal goes back to its worker with them. If you finish without any, `inbox` asks whether you want to approve. Each part of a split goal can be opened by itself. The command `pefleet review ID` does the same without `inbox`. [Reviewing in a tool of your own](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#reviewing-in-a-tool-of-your-own) says more, also how to connect another tool.

### Changed

- The example script for crit, `examples/crit-adapter.sh`, is gone, because `review/crit` now comes with pefleet. A copy that you have made goes on working. What was `--base REF` there is now an option of `pefleet review`. There is nothing in place of `--approve`: an approval in a review tool opens no gate, and `inbox` asks you instead.

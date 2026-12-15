### Added

- With `PEFLEET_CARD_CHECK` in `pefleet.conf`, a program of yours looks at the text of each card before it is stored, for example for long sentences. If it finds something, `pefleet card` refuses the card with the findings, and the agent has to write it better, or uses `--as-is` if a finding is wrong. If the program fails, the card is stored with a warning. pefleet comes with no such program. See [A checker for the text of cards](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#a-checker-for-the-text-of-cards).

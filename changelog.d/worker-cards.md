### What you have to do

- If Claude Code asks you before a worker runs a command, allow `pefleet card`, for example with `Bash(pefleet card:*)`, and writing to `.pefleet/goals`. Otherwise goals with the shipped requests stop at a dialog before their gates. See [Writing a card](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#writing-a-card).
- If you have requests of your own, also copies of the shipped ones, add [a sentence](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#a-card-for-the-gate) to get cards from their workers.

### Added

- The worker of the step before a gate writes the card for it, so `pefleet inbox` has the text as soon as the goal is at the gate. The card says that the worker wrote it. The agent that looks after your queue can replace it, and a goal without a card goes on as before.
- `pefleet card --goal` also takes a card while the worker is at the step before a gate.

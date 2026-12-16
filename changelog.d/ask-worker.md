### Added

- `pefleet ask ID "..."`, or `?` in `pefleet inbox`, asks the worker of a goal at a gate something. It answers with its reasons and changes nothing, and the goal stays at its gate. `pefleet ask ID` and `inbox` show the answer, and `pefleet wait` has the new event `reply`. Until now, a question could only go through `reject`, and workers took it for an order. See [Asking the worker something](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#asking-the-worker-something).
- The documentation and the skill `operate` say how to [have something small changed](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#having-something-small-changed): `reject` without `--to` goes back only to the last work step before the gate.

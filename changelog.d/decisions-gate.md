### What you have to do

- If you have a copy of `full-pr` or `full-trunk` in `.pefleet/pipelines/` and want its goals to stop for questions about the design, add the gate `decisions` from the shipped pipeline to it, and `done_when` in the step `design`.
- If you shut workers in, the goals of `full-pr` and `full-trunk` are parked after their design, unless the workers can run `pefleet card` and write into `~/.local/state/pefleet`. Allow that, or use a copy of the pipeline without the gate `decisions`.

### Added

- A gate with `"only_if_asked": true` stops a goal only if its worker asks you something. The worker writes a card with its questions, or says with `pefleet card --goal ID --nothing-open` that there are none. If it does neither, the goal does not go on. In `pefleet inbox`, `y` takes all recommendations, and `a` sends your answers to the worker. See [Gates for questions](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#gates-for-questions).

### Changed

- `full-pr` and `full-trunk` have such a gate, `decisions`, between `design` and `impl`. So a goal that ran through until its review can now stop before the code is written, if its design leaves something open that only you can decide. `pefleet list` counts one step more. Goals that are in the queue already keep their steps.
- The step `pr` of the shipped pipelines opens no pull request while a decision about the work itself is open. The worker asks you instead.

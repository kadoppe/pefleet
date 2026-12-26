### Changed

- The shipped implementation request leaves the full run to a later shipped suite when there is one. Landing asks for a fresh run if the merged files changed or the evidence is incomplete.
- When two goals change the same rule, the landing request asks the worker to check relevant local notes in the same queue and ask you if the intent remains unclear.

### Fixed

- `suite/ran` and `trunk/land` reject a Git tree ID in place of the tested commit.

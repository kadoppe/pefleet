### What you have to do

- Checks of different goals can now run at the same time. Give a check that must not run beside another one, such as a test suite that uses a fixed port, an exclusive name: `{ "run": "tests", "exclusive": "suite" }`. An older pefleet warns about the key and ignores it.

### Added

- The key `exclusive` of a check in `checks` and `watch_checks`. Of the checks with the same exclusive name, only one runs at a time, whichever goal it belongs to.

### Changed

- A check runs beside the rounds of the daemon: while it runs, the daemon goes on with the other goals, so a slow check, such as a test suite, no longer holds up their gates, launches and errands. `pefleet tick` and `accept` still wait for the checks that they run.
- A worker that asks for a human decision while its check runs has its goal parked at once, and no longer after the check.

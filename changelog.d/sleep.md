### Fixed

- The time that the machine was asleep no longer counts as silence of a worker, and neither for the timeout of a goal, the wait at a dialog, or the time limit of a check. After a laptop had slept, pefleet nudged workers with which nothing was wrong, and parked their goals the second time. The daemon notices the sleep and says in the log how long it was. One that was started after the sleep cannot know of it.

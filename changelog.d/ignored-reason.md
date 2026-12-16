### Fixed

- A verdict that did not count no longer gets into `verdicts/ignored/` before its `.reason` file. For a moment, or if pefleet was killed just then, the reason was missing.

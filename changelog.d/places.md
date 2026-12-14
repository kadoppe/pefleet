### Added

- Several goals can hold the same resource at a time: `PEFLEET_PLACES="suite=2"` lets two goals run all tests at the same moment. Use it for what your machine can bear, not for things that exist once, such as a port or a database. Without the setting, nothing changes. An older daemon ignores it, so restart yours.

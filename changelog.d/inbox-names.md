### Changed

- The sections of `pefleet inbox` say what is in them: NEEDS YOU FIRST, NEEDS YOU, YOU HAVE ANSWERED and CLOSED WITH A REPORT.
- A queue in a hidden directory that `PEFLEET_HOME` names, such as `.local/pefleet`, has the name of its project in `inbox`, `top`, `state` and on cards, and no longer that of the directory. The session that `pefleet orchestrate` starts is called as before.

### Fixed

- `pefleet inbox` no longer cuts the name of a queue in the middle, and it tells two queues of one project apart with a short name.

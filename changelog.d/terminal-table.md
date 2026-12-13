### Changed

- A goal whose `backend` names a terminal that does not exist no longer stops `run`, `start` and `tick` for the whole queue. It is parked when its turn comes, and the others go on. `add`, `adopt` and `check` refuse such a name as before, with another message: `there is no terminal called ...`.

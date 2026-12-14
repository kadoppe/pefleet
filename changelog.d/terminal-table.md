### Changed

- A goal whose `backend` names a terminal that does not exist no longer stops `run`, `start` and `tick` for the whole queue. It is parked when its turn comes, and the others go on. If it is running already, it stays as it is until you repair the name or it times out, and `continue` refuses meanwhile, so that no second agent starts beside its worker. `add`, `adopt` and `check` refuse such a name as before, with another message: `there is no terminal called ...`.

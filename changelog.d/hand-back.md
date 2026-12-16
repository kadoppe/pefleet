### Changed

- The skill `operate` says that the agent that looks after your queue does not repair the work of a goal itself. It proposes to send the goal back with `reject --to`, also if the worker is gone: to `pr` if only a pull request needs a repair, such as a conflict or a failed check, and to `impl` if the work itself is wrong. If no goal fits, it proposes a new one.

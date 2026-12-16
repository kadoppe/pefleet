### Added

- `add`, `approve`, `reject`, `continue` and `accept` tell an agent in one line if goals are not done and nobody runs `pefleet wait`. After its context was compacted, an agent could forget to call it again, and parked goals went unnoticed. A person who types these commands in a terminal does not get the line. The skill `operate` says it too.

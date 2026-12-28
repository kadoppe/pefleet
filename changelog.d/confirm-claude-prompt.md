### Fixed

- In Herdr and Rex, pefleet also checks the Claude Code transcript for the current
  request, including `pefleet tell`. A match during verification avoids a false
  warning that would wake `pefleet wait`.

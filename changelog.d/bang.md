### Fixed

- A prompt of a goal or a text for `continue` that begins with `!` or `/` reaches the worker as text. Claude Code ran a request with `!` as a shell command, with the rules of pefleet in it, and the goal was parked. Every request now begins with the line `This is a request from pefleet.`

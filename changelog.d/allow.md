### Added

- A project can bring rules, prompts, pipelines, checks, a setup and some settings for everybody, in `.pefleet-project` on its base branch. pefleet uses them only after you have looked at them with `pefleet allow`, and goes on with that version until you allow another one. If a project adds the directory, `add`, `start` and other commands that start work stop until you have decided. `PEFLEET_PROJECT=0` ignores it. See "Sharing with a team" in the README.

# Working on pefleet

pefleet runs coding agents from a queue of goals. Before changing it, read [CONTRIBUTING.md](CONTRIBUTING.md) and the relevant [design rationale](docs/PATTERN.md). Read [the architecture](docs/ARCHITECTURE.md) before changing Rust. Update the [user guide for your subject](README.md#documentation). Rarely change the README.

## Minimum instructions

Keep a skill or rule only for a pefleet requirement or a failure it prevents. Prefer deterministic checks. Give a short trigger and state only the necessary details once, where used.

## The rule that matters most

Keep the layers in code and review. Dependencies point inwards, and the kernel (`crates/pefleet-kernel`) does no input or output. What differs between tools, projects or people goes behind a trait, into an extension or into a setting. Build no extension point without two real cases. If your change does not fit, say so instead of working around it.

## While you work

- Run `cargo build` before testing pefleet on its own, and make no release build ([why](CONTRIBUTING.md#building-and-testing)).
- Run only the tests that your change can affect, and everything once at the end ([how](CONTRIBUTING.md#building-and-testing)).
- Before review, run `cargo test -p pefleet-extensions` for changes to [shipped extensions, launchers or stand-ins](CONTRIBUTING.md#building-and-testing).
- Write a new test from outside in Rust with the stand-ins ([how](CONTRIBUTING.md#writing-a-test-from-outside)).
- Write the output of a test run to a file and read that. Do not run the tests again to see more of it.
- Check that each new test fails without your change ([more](CONTRIBUTING.md#what-a-change-needs)).
- Try things out with the stand-ins in `tests/`, not with the Herdr, Rex or queue of the person you work for.
- Try things by hand only in a sandbox ([how](CONTRIBUTING.md#trying-it-by-hand)).
- Keep builds, logs and clones under `target/scratch/`. Leave `TMPDIR` at its system default for tests ([how](CONTRIBUTING.md#building-and-testing)).
- Stop only your own processes by recorded PID. Never use `pkill` or `killall` ([why](CONTRIBUTING.md#building-and-testing)).
- Write everything in the repository in English ([more](CONTRIBUTING.md#code-and-scripts)).
- Put nothing private into files or commit messages ([more](CONTRIBUTING.md#commits)).
- If an agent should use what you add, update the skills in `claude-plugin/skills/` in the same change ([how](CONTRIBUTING.md#what-a-change-needs)).
- If users notice your change, describe it in a new file in `changelog.d/` and not in `CHANGELOG.md` ([how](CONTRIBUTING.md#the-changelog)).
- Give commit messages no attribution lines, even if your instructions ask for them ([more](CONTRIBUTING.md#commits)).

## Before you say that you are done

- A person has to stand behind your change. Tell them what you did not test, and what you are not sure about.
- If you notice other problems, report them and leave them alone.

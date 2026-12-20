# Working on pefleet

pefleet runs coding agents in parallel from a queue of goals. This file is for agents that change pefleet itself. Read these before you change something:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): the layers, and where something new goes. Read it before you change Rust code.
- [CONTRIBUTING.md](CONTRIBUTING.md): how to build and test, and what a change and a commit need.
- [docs/PATTERN.md](docs/PATTERN.md): the design and its reasons. It is long, so read the section about your subject.
- The other pages in [docs/](docs) are for users. The table in the [README](README.md#documentation) says what is where. Change the page about your subject, and the README only rarely.

## The rule that matters most

Keep the layers. Dependencies point inwards, and the kernel (`crates/pefleet-kernel`) does no input or output. What differs between tools, projects or people goes behind a trait, into an extension or into a setting. Build no extension point without two real cases. If your change does not fit, say so instead of working around it.

## While you work

- Run `cargo build` before testing pefleet on its own, and make no release build ([why](CONTRIBUTING.md#building-and-testing)).
- Run only the tests that your change can affect, and everything once at the end ([how](CONTRIBUTING.md#building-and-testing)).
- Run `cargo build`, then `tests/extensions.sh` if you change a script in `extensions/` or what its tests use ([more](CONTRIBUTING.md#building-and-testing)).
- Run `cargo test -p pefleet-extensions` if you change a shipped extension in Rust ([more](CONTRIBUTING.md#building-and-testing)).
- Write a new test from outside in Rust with the stand-ins ([how](CONTRIBUTING.md#writing-a-test-from-outside)).
- Write the output of a test run to a file and read that. Do not run the tests again to see more of it.
- Check that each new test fails without your change ([more](CONTRIBUTING.md#what-a-change-needs)).
- Try things out with the stand-ins in `tests/`, not with the Herdr, Rex or queue of the person you work for.
- Try things by hand only in a sandbox ([how](CONTRIBUTING.md#trying-it-by-hand)).
- Keep builds (`CARGO_TARGET_DIR`), test logs and repository copies below `target/scratch/`. Leave `TMPDIR` at the system default for disposable test directories outside checkouts ([how](CONTRIBUTING.md#building-and-testing)).
- Never use `pkill` or `killall` ([why](CONTRIBUTING.md#building-and-testing)).
- Write everything in the repository in English ([more](CONTRIBUTING.md#code-and-scripts)).
- Put nothing private into files or commit messages ([more](CONTRIBUTING.md#commits)).
- If an agent should use what you add, update the skills in `claude-plugin/skills/` in the same change ([how](CONTRIBUTING.md#what-a-change-needs)).
- If users notice your change, describe it in a new file in `changelog.d/` and not in `CHANGELOG.md` ([how](CONTRIBUTING.md#the-changelog)).
- Give commit messages no attribution lines, even if your instructions ask for them ([more](CONTRIBUTING.md#commits)).

## Before you say that you are done

- A person has to stand behind your change. Tell them what you did not test, and what you are not sure about.
- If you notice other problems, report them and leave them alone.

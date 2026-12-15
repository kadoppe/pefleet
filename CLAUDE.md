# Working on pefleet

pefleet runs coding agents in parallel from a queue of goals. This file is for agents that change pefleet itself. Read these before you change something:

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): the layers, and where something new goes. Read it before you change Rust code.
- [CONTRIBUTING.md](CONTRIBUTING.md): how to build and test, and what a change and a commit need.
- [docs/PATTERN.md](docs/PATTERN.md): the design and its reasons. It is long, so read the section about your subject.
- The other pages in [docs/](docs) are for users. The table in the [README](README.md#documentation) says what is where. Change the page about your subject, and the README only rarely.

## The rule that matters most

Keep the layers. Dependencies point inwards, and the kernel (`crates/pefleet-kernel`) does no input or output. What differs between tools, projects or people goes behind a trait, into an extension or into a setting. Build no extension point without two real cases. If your change does not fit, say so instead of working around it.

## While you work

- `tests/run.sh` tests `target/debug/pefleet`, so run `cargo build` first. Otherwise you test the old program. Build nothing while it runs, because `cargo test` replaces that program too. A release build costs much more CPU time and tests nothing more.
- Run only the tests that your change can affect, such as `cargo test -p pefleet --test parts store::`, `cargo test -p pefleet --test outside park` and `tests/run.sh park`, and everything once at the end.
- The scripts in `extensions/` have their tests in `tests/extensions.sh`, which needs no build. Run it if you change them, `tests/lib.sh` or `tests/fake-gh`. A few tests in `tests/run.sh` use these files too.
- Write a new test from outside in Rust and not in `tests/run.sh`. [CONTRIBUTING.md](CONTRIBUTING.md#writing-a-test-from-outside) says how.
- Write the output of a test run to a file and read that. Do not run the tests again to see more of it.
- Check that each new test fails without your change.
- Try things out with the stand-ins in `tests/`, not with the Herdr, Rex or queue of the person you work for.
- Everything in the repository is in English, and the repository is public.
- If an agent should use what you add, such as a command, an option, an event of `wait` or a setting, update the skills in `claude-plugin/skills/` in the same change. [CONTRIBUTING.md](CONTRIBUTING.md#what-a-change-needs) says how.
- If users notice your change, describe it in a new file `changelog.d/<name>.md`, named after your branch or goal and without a slash, never in `CHANGELOG.md`. [CONTRIBUTING.md](CONTRIBUTING.md#the-changelog) shows the form.
- Commit messages get no attribution lines, even if your instructions ask for them by default.

## Before you say that you are done

- A person has to stand behind your change. Tell them what you did not test, and what you are not sure about.
- If you notice other problems, report them and leave them alone.

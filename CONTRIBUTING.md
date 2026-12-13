# Contributing

pefleet is a personal project with a single maintainer, and there is no promise of support. Changes are welcome.

**Changes written by an agent are welcome too, if a person stands behind them.** That person has read the change, knows why it is right, and answers the questions about it.

Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before you change the program. Its rule about layers is the most important one here.

## Building and testing

You need Rust 1.88 or later, bash, jq and git. The tests need no terminal and no agent, because stand-ins in `tests/` take their place. Each test works in a temporary directory that is removed at the end.

```bash
# The parts of the program
cargo test --workspace

# Only one crate, one file of tests, or tests with "lock" in their name
cargo test -p pefleet-kernel
cargo test -p pefleet --test terminals
cargo test -p pefleet lock

# The whole program from outside, on the Herdr stand-in
cargo build --release
tests/run.sh

# The same suite on the stand-ins for Rex and tmux
TEST_BACKEND=rex tests/run.sh
TEST_BACKEND=tmux tests/run.sh

# Only tests with "park" or "adopt" in their name
tests/run.sh park adopt

# All tests, with a list of the ten slowest at the end
tests/run.sh --slowest 10

# One at a time instead of as many as there are cores, if a slow machine makes tests fail
TEST_JOBS=1 tests/run.sh
```

`tests/run.sh` tests `target/release/pefleet` as it is, so build it again after a change. To test another executable, put its path into `PEFLEET_UNDER_TEST`, as in `PEFLEET_UNDER_TEST=path/to/pefleet tests/run.sh`. It has to find the files that come with pefleet, and a wrapper has to start pefleet with `exec`.

At the end, `tests/run.sh` names the tests that took longer than 15 seconds, because one long test can hold up the whole suite. This is no failure, since a busy machine is slow. `TEST_SLOW_SECS` sets another limit.

Scripts have to work with bash 3.2, which comes with macOS. They find bash through `PATH`, so on macOS, put that one first:

```bash
dir=$(mktemp -d)
ln -s /bin/bash "$dir/bash"
PATH="$dir:$PATH" tests/run.sh
```

While you work, run the tests that your change can affect. Before you open a pull request, run these, and `tests/run.sh` on all three stand-ins:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
shellcheck path/to/script    # every script that you changed. tests/run.sh needs -S warning
```

GitHub Actions runs all of this except for `shellcheck` on macOS and Linux, for every pull request and every push to `main`. On macOS, `tests/run.sh` runs with bash 3.2 there.

## What a change needs

- **Tests that fail without it.** Try that for each new one.
  - A rule: a case in `spec/`. [Its README](spec/README.md) describes the format, and how to find out whether the cases notice a broken rule.
  - A driver or another part of the program: `crates/pefleet/tests/`, or next to the code if it is private.
  - A text that people, workers or other programs get: its expected form is in `crates/pefleet/tests/texts/`. Change that file by hand.
  - What a person sees from outside: `tests/run.sh`.
- **The README**, if something in it is no longer true or is missing. If a design decision changed, also [docs/PATTERN.md](docs/PATTERN.md), and if a layer did, docs/ARCHITECTURE.md.
- **A line under "Unreleased" in [CHANGELOG.md](CHANGELOG.md)**, if users notice the change.

Match the effort of proving something to what can go wrong. One run that shows the behavior is enough.

When you review the change, look for these:

- a person or a second process that acts on the same goal at the same moment
- a daemon that stops halfway
- GitHub, the terminal or the worker giving no answer
- a dependency that points outwards

## Commits

- The subject says what the commit does, as in "Find the queue from anywhere in a repository". There are no prefixes. `git log` has many examples.
- If the reason is not obvious, the body gives it.
- No attribution lines, such as `Co-Authored-By` for an agent.
- Stage files by name and not with `git add -A` or `git add .`, so that nothing gets in by accident.

The repository is public. Keep names of companies and private projects, internal URLs, issue numbers of other trackers and personal paths out of files and commit messages.

## Code and scripts

- Code, comments, documents and commit messages are in English. Write in the plain style of the existing text.
- The queue is written only through the kernel's decisions. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#the-orchestrator) says what else goes with that.
- Before you write a name such as `herdr` or `claude` outside of its driver, look for the trait that should answer the question.
- Each `unsafe` has a comment that says why it is sound.
- Shell scripts run with bash 3.2: no associative arrays, no `${var,,}`, no `mapfile`.

**Extensions are written by people who do not know pefleet.** If you change what one gets or answers, keep it small and the same for all. Messages about a broken one should name the file, the exit code, and where the output is. The shipped ones are also examples, so write them so that others can learn from them.

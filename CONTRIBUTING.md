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
- **A file in `changelog.d/`**, if users notice the change. See [The changelog](#the-changelog).

Match the effort of proving something to what can go wrong. One run that shows the behavior is enough.

When you review the change, look for these:

- a person or a second process that acts on the same goal at the same moment
- a daemon that stops halfway
- GitHub, the terminal or the worker giving no answer
- a dependency that points outwards

## The changelog

Each change that users notice brings a file of its own, `changelog.d/<name>.md`, so that two branches never touch the same lines. Leave [CHANGELOG.md](CHANGELOG.md) alone. Any name will do that no other branch takes, such as that of your branch without slashes. Create the directory if it is missing. The file looks like this:

```markdown
### Added

- `pefleet list` shows how old a goal is.

### Fixed

- `pefleet clean` no longer stops at a goal without a branch.
```

The headings are "What you have to do", "Added", "Changed" and "Fixed". Use those that you need. Under "What you have to do" belongs what a person has to change or look at after the update. Each point begins with `- `, and lines that go on with it are indented. `packaging/collect.sh --check` says whether the form is right, and `cargo test` runs it too, so CI notices a mistake.

If your branch still has lines under "Unreleased" in `CHANGELOG.md`, move them into such a file when you merge `main`. Look where the merge has put them, because after a release they can end up in the section of that version.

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

## Making a release

This is for the maintainer. **A version is one commit.** That commit is pushed and tagged, not "the newest `main`", so other work can go on landing. What lands later belongs to the next version.

1. Be on `main`, up to date with GitHub, and see that CI has passed there. Do steps 2 to 4 while nothing else is landing: that work would have to merge and test again.
2. Set the version in `Cargo.toml` (`[workspace.package]`) and run `cargo update --workspace`, which brings it into `Cargo.lock`.
3. Run `packaging/collect.sh 1.2.3`. It makes the section of the version out of the files in `changelog.d/` and removes them. Read the section, and edit it if it needs that. `packaging/changelog.sh 1.2.3` prints it as it will be in the release.
4. Commit `Cargo.toml`, `Cargo.lock`, `CHANGELOG.md` and the removed files as `Release 1.2.3`.
5. Push this commit and tag it. The commit is named each time, so what lands on your `main` in the meantime stays out:

   ```bash
   commit=$(git rev-parse HEAD)    # or the hash of the release commit, if something has landed on top
   git push origin "$commit:main"
   git tag v1.2.3 "$commit"
   git push origin v1.2.3
   ```

   If GitHub refuses the first push, its `main` has moved on. Do not tag. Take the release commit back, pull, and begin again.

6. The tag starts the workflow "Release". It refuses a tag that does not fit the version, or a version without a section in the changelog. Otherwise it builds and tests, and creates a draft. Read the draft when the run is green.
7. Publish the draft. Before that, nobody can download the archives without an account.
8. Update the formula in the tap, the repository `homebrew-tap` of the same owner. From the top of this repository, with the path of your clone of the tap:

   ```bash
   gh release download v1.2.3 --pattern SHA256SUMS --output - |
     packaging/formula.sh 1.2.3 > path/to/homebrew-tap/Formula/pefleet.rb
   ```

   Commit and push it there, and try `brew update && brew upgrade pefleet`.

**If something is wrong before step 7,** delete the draft and the tag, here and on GitHub. Repair it in a commit on top of the release commit, and tag that one. If `main` has moved on, do this on a branch that starts at the release commit, and merge it into `main` afterwards. **After step 7,** only a new version can repair it, because people have the checksums.

To try the workflow without a release, start it by hand on GitHub. It then builds and tests, and makes no draft.

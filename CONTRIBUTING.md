# Contributing

pefleet is a personal project with a single maintainer, and there is no promise of support. Changes are welcome.

**Changes written by an agent are welcome too, if a person stands behind them.** That person has read the change, knows why it is right, and answers the questions about it.

Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before you change the program. Its rule about layers is the most important one here.

## Reporting a problem or an idea

[Open an issue](https://github.com/kadoppe/pefleet/issues/new/choose). There is a form for each of the two, and most of its fields are optional. Those at the end help whoever does the work: when it is done, what is out of scope, and what is already decided. Logs and queues can contain private things, so read what you paste. For a vulnerability, follow [SECURITY.md](SECURITY.md) instead.

**The label `accepted`** means that the maintainer has read the issue, and that agents may work on it. The maintainer's agents work only on issues that the maintainer has opened or that have this label, because anybody can open an issue, and its text becomes an instruction to an agent. Only the maintainer gives the label. It stands for the text that the maintainer has read, and not for later edits or what others write below it. An issue without it has not been turned down, and the label does not say when something happens. This is how the maintainer works. pefleet can [check it](docs/ISSUES.md#whose-text-counts) for goals that are added with `--from`, if it is set up for that.

## Building and testing

You need Rust 1.88 or later, a C compiler as `cc`, bash, jq and git. The tests need no terminal and no agent, because stand-ins in `tests/` take their place. Each test works in a temporary directory that is removed at the end.

```bash
# The parts of the program
cargo test --workspace

# The same, but eight test programs side by side, which takes much less time
tests/cargo.sh

# Only one crate, the tests in one file of tests/parts, or those of the parts with "lock" in their name
cargo test -p pefleet-kernel
cargo test -p pefleet --test parts terminals::
cargo test -p pefleet --test parts lock

# The whole program from outside, as far as these tests are in Rust, or only those with "park" in their name
cargo test -p pefleet --test outside
cargo test -p pefleet --test outside park

# The scripts in extensions/, which need no pefleet
tests/extensions.sh

# The others: those about a terminal on each stand-in, and the general ones once
cargo build
tests/run.sh

# Only one of the groups: general, herdr, rex, tmux or orca
tests/run.sh --group tmux

# Every test on one terminal
tests/run.sh --all-on tmux

# Only tests with "park" or "adopt" in their name
tests/run.sh park adopt

# All tests, with a list of the ten slowest at the end
tests/run.sh --slowest 10

# One at a time instead of as many as there are cores, if a slow machine makes tests fail
TEST_JOBS=1 tests/run.sh
```

`tests/run.sh` tests `target/debug/pefleet` as it is, so build it again after a change. `cargo test -p pefleet` builds it too, so do not call it while `tests/run.sh` runs, which fails then. The tests take as long with a release build, and that one costs far more time to make, so only CI and the release test it. To test another executable, put its path into `PEFLEET_UNDER_TEST`, as in `PEFLEET_UNDER_TEST=path/to/pefleet tests/run.sh`. It has to find the files that come with pefleet, and a wrapper has to start pefleet with `exec`. The tests in `crates/pefleet/tests/outside/` read this variable too, but want an absolute path. Without it, they use what `cargo test` has just built.

`crates/pefleet/tests/outside/update.rs` is about updates: an older pefleet begins with a queue, and yours goes on with it. `PEFLEET_BEFORE` is the absolute path of the older one, in its unpacked archive, because it needs the files beside it. Without the variable, these tests pass without testing anything, and only `--nocapture` shows that. CI runs them on Linux with the newest release, and with 0.10.0 for people who skip versions. If you change what is in the queue, or what passes between the daemon, its workers and the commands, run them yourself:

```bash
PEFLEET_BEFORE=/path/to/pefleet-0.10.0-aarch64-apple-darwin/pefleet \
  cargo test -p pefleet --test outside update:: -- --nocapture
```

The older program meets the stand-ins of today, and until `s.update()` a test can use only what 0.10.0 has. If it fails because a stand-in no longer answers one of its questions, let the stand-in answer it again, as the real terminal does. If the real one does not either, the older program is broken there anyway, and the tests have to leave out that terminal, but only for that older release. If 0.10.0 cannot work with the stand-ins at all any more, put the oldest release that can into the job `update` in `ci.yml`, and say why there.

`tests/extensions.sh` also takes parts of names, `--slowest` and `TEST_JOBS`. Run it if you change a script in `extensions/`, `tests/fake-gh`, `tests/lib.sh` or the file itself. No other change can make it fail. A few tests in `tests/run.sh` use these files too, so it does not replace them.

`tests/cargo.sh` prints how each program went, then everything that they said, and at the end which have failed. It takes options of cargo such as `--locked` and `-p`, but to choose single tests, call `cargo test`. On macOS, it and `tests/run.sh` also call the real git instead of `/usr/bin/git`, which only looks that one up. If a busy machine makes tests fail, `cargo test` is the calmer way.

At the end, `tests/run.sh` and `tests/extensions.sh` name the tests that took longer than 15 seconds, because one long test can hold up the whole suite. This is no failure, since a busy machine is slow. `TEST_SLOW_SECS` sets another limit.

Scripts have to work with bash 3.2, which comes with macOS. They find bash through `PATH`, so on macOS, put that one first:

```bash
dir=$(mktemp -d)
ln -s /bin/bash "$dir/bash"
PATH="$dir:$PATH" tests/run.sh
```

While you work, run the tests that your change can affect. Before you open a pull request, run these, and `tests/extensions.sh` and `tests/run.sh` without any arguments:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
tests/cargo.sh --locked        # or cargo test --workspace --locked
shellcheck path/to/script    # every script that you changed. tests/run.sh and tests/extensions.sh need -x -S warning
```

The tests of the package for Ubuntu and Debian need `dpkg-deb`. Where it is missing, as on most Macs, they pass without testing anything, and only `--nocapture` shows that. CI has it on Linux. `packaging/try-deb.sh` installs and removes a package in a container, as the release workflow does. Its first lines say how to start it.

The tests in which the machine sleeps give pefleet another clock with a library, `tests/fake-clock.c`. A static pefleet, like the one for Linux in a release, cannot load it. These tests then pass without testing anything, and only `--nocapture` shows that. CI tests a pefleet that is not static, and sets `FAKE_CLOCK=required`, so that they would fail there instead. On Linux, they need `readelf` from the binutils to tell the two apart.

All of this uses stand-ins, so it says nothing about a new version of a terminal or of Claude Code. `tests/real-run.sh tmux`, or with `herdr`, `rex` or `orca`, lets the real agent do a tiny goal with two steps and a gate in the real terminal, and ends with yes or no, or says why there is no answer. The agent calls the pefleet that is tested, also if another one is installed, and it is a no if it has not written the card for the gate. It has a directory and a queue of its own, takes about a minute and should cost a few cents. If the server of Rex does not run, it starts for the run, and brings your old sessions back. The first time, it says what you have to do before, such as trusting its directory. If it says yes, it prints a row for the table in [docs/TERMINALS.md](docs/TERMINALS.md#what-has-been-tested). Put that in place of the row of the same terminal, so that the table keeps one row for each. For Herdr, start it in one of its panes. No CI runs it, but the Mac of the maintainer can do it [at night](#real-runs-at-night).

GitHub Actions runs all of this except for `shellcheck`, with plain `cargo test`, on macOS and Linux, for every pull request and every push to `main`. On macOS, the tests run with bash 3.2 there. `tests/extensions.sh` also runs on Ubuntu 22.04, with jq 1.6. Only the release workflow runs every test of `tests/run.sh` on each terminal in its list.

**To try something out in a copy of the repository,** make the copy below `target/scratch/` with `git clone`, and build there too. It has only what you have committed. git ignores that directory, and it goes away with the worktree. Do not use `cp`: the copy of a worktree has no repository of its own, so git in it would work on yours.

**Never use `pkill` or `killall`,** and end only processes that you started, by their PID. macOS takes options after the pattern as more patterns, and one such call ended programs all over a machine.

### Trying it by hand

Do that in a [sandbox](docs/REFERENCE.md#trying-things-in-a-sandbox), so that neither your queues nor your `inbox` notice it. Take a new directory for each try, and call the program that you have built by its full path, because an older one ignores the variable:

```bash
pefleet=$PWD/target/debug/pefleet
mkdir -p target/scratch/try1 && cd target/scratch/try1
export PEFLEET_SANDBOX=$PWD
"$pefleet" init && "$pefleet" inbox
```

A sandbox does not replace the terminal. To start workers, name a stand-in from `tests/` in `PEFLEET_BACKEND` and the setting for its program, such as `PEFLEET_HERDR`. The tests run in sandboxes too. Those about what is outside of one use `Stage::outside()`, with a state directory of their own.

## What a change needs

- **Tests that fail without it.** Try that for each new one.
  - A rule: a case in `spec/`. [Its README](spec/README.md) describes the format, and how to find out whether the cases notice a broken rule.
  - A driver or another part of the program: `crates/pefleet/tests/parts/`, or next to the code if it is private. A new file there needs a `mod` in `main.rs`. Each file directly in `crates/pefleet/tests/` is a program of its own, and all of pefleet is linked into it again after every change. So only a test that needs a process for itself belongs there.
  - A driver or a stand-in for a terminal: also run `tests/run.sh --all-on` with the name of that terminal, before the review. Without the option, the general tests run only on the stand-in for Herdr.
  - A text that people, workers or other programs get: its expected form is in `crates/pefleet/tests/texts/`. Change that file by hand.
  - A script in `extensions/`: `tests/extensions.sh`. What pefleet does with its answer is not tested there.
  - What pefleet does with a goal from round to round, if neither the terminal nor what a command prints is the subject: `crates/pefleet/tests/parts/stories.rs`. It looks like a test from outside and costs a quarter of the CPU time, because nothing starts pefleet or a stand-in for a terminal. Its top says what does not work there.
  - What a person sees from outside: `crates/pefleet/tests/outside/`, see [below](#writing-a-test-from-outside). `tests/run.sh` has the older ones.
- **The documentation**, if something in it is no longer true or is missing. Each subject has one page in `docs/`, and the table in the [README](README.md#documentation) says which. Commands, options, settings and keys of `queue.json` are in [docs/REFERENCE.md](docs/REFERENCE.md), and a new one also needs a word on the page about its subject. Change the README only if the installation, the quick start or what pefleet is in a sentence has changed, or for a new page. Do not rename a heading without need, because links and the skills use it. If a design decision changed, also [docs/PATTERN.md](docs/PATTERN.md), and if a layer did, docs/ARCHITECTURE.md.
- **Nothing that breaks what people use in scripts.** [docs/STABILITY.md](docs/STABILITY.md) says what may not change. The files in `crates/pefleet/tests/promised/` stand for these people: **one that was in a release is never edited.** A version before a release, such as `1.2.3-rc.1`, does not count. Something new that is promised gets a new one, whose name begins like that of another file of its kind, such as `check-` or `names-`. `cargo test` tries all of them, and `packaging/promised.sh` compares them with the newest release. CI runs both.
- **The skills** in `claude-plugin/skills/`, in the same change, if an agent should use what is new, such as a command, an option, an event of `wait` or a setting. What no skill names is not used. Say when to use it, as [Changing the skills](claude-plugin/README.md#changing-the-skills) describes. If agents need not know it, put it into the list in `crates/pefleet/tests/parts/skills.rs`, with the reason. `cargo test` finds what is in neither. Look at the skills too if you change a command or a key. They use some that are not promised: `list`, `next`, `issues`, `allow`, `times`, `insights --json`, `base_commit`, `feedback` and the text of a goal in `queue.json`, the IDs in `history.jsonl`, and the words at the beginning of a line of the log. `give-feedback` reads the sessions of Claude Code with a script of its own, so a change of their format concerns that too.
- **A file in `changelog.d/`**, if users notice the change. See [The changelog](#the-changelog).

Match the effort of proving something to what can go wrong. One run that shows the behavior is enough.

When you review the change, look for these:

- a person or a second process that acts on the same goal at the same moment
- a daemon that stops halfway
- GitHub, the terminal or the worker giving no answer
- a dependency that points outwards
- a key, an exit code or a setting that keeps its name and means something else. Not every test notices that

## The changelog

Each change that users notice brings a file of its own, `changelog.d/<name>.md`, so that two branches never touch the same lines. Leave [CHANGELOG.md](CHANGELOG.md) alone. Any name will do that no other branch takes, such as that of your branch without slashes. Create the directory if it is missing. The file looks like this:

```markdown
### Added

- `pefleet list` shows how old a goal is.

### Fixed

- `pefleet clean` no longer stops at a goal without a branch.
```

The headings are "What you have to do", "Added", "Changed" and "Fixed". Use those that you need. Under "What you have to do" belongs what a person has to change or look at after the update. Each point begins with `- `, and lines that go on with it are indented. `packaging/collect.sh --check` says whether the form is right, and `cargo test` runs it too, so CI notices a mistake.

If your branch still has lines under "Unreleased" in `CHANGELOG.md`, move them into such a file when you merge `main`. Take only the lines of your own branch, since the others have their files already. If `main` has changed a line that is in your file now, change it there. Also look at `git diff main -- CHANGELOG.md` after the merge: it has to be empty. Git can put your lines into the section of a version that is out, without a conflict.

## Writing a test from outside

Test at the cheapest place that can notice the fault. A rule needs no process, most parts can be tested alone, and what happens to a goal from round to round can be a story in `parts/stories.rs`. A test from outside is for what only the whole program shows: what commands print, the daemon, several processes, git and extensions together. It looks like this:

```rust
#[test]
fn a_goal_is_done_once_it_is_declared_and_its_file_is_there() {
    play(|s| {
        s.run("add a A --artifact out/result.txt");
        s.behave("a", "make:out/result.txt");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}
```

`s` is a queue of its own in a temporary directory, with stand-ins for the terminal and the workers. `crates/pefleet/tests/outside/scene.rs` has everything that it can do, and `tests/fake-herdr` what a worker can do. Put the test into the file about its subject. If a helper is missing, add it when the first test needs it.

**On every terminal, or on one?** `play` runs the test on every terminal. That is right if the test is about one of these:

- what pefleet asks of the terminal: starting an agent, sending it a text, opening, naming or closing its place
- what the terminal answers: the state of the agent, what is on its screen, which processes run
- what happens if one of these fails or gets no answer

If the terminal is only there so that the goal gets on, use `play_on_one_terminal`. That is so for most tests about the order of goals, gates, checks, watchers, git, files, extensions, and what commands print. Looking at the request that a worker got does not make a test one about the terminal. If in doubt, use `play`.

Some things to know:

- `run` fails the test if the command fails, and `refused` if pefleet does not refuse it.
- Keep what `daemon` returns in a variable. The daemon ends when that goes away.
- Wait for another process with `wait_until`, and not for a fixed time.
- Write a program that the test needs with `extension`, or with `script` from `common`. On Linux, one that is still open for writing cannot be started.

**In `tests/run.sh`, the name says the same:**

| The name begins with | The test runs |
|---|---|
| `terminal_test_` | on every terminal, like `play` |
| `test_` | once, like `play_on_one_terminal`. This group is called "general". It runs on the stand-in for Herdr, but nothing in it is a test of Herdr |
| `herdr_test_`, `rex_test_`, `tmux_test_`, `orca_test_` | only on this terminal, because only that one can do it or the test needs it |

If a general test is added, removed or renamed, the script runs nothing until `GENERAL_TESTS` is changed too, and says to what. Before you do that, ask yourself whether the new test is about the terminal.

**Moving a test from `tests/run.sh`:** do it when you have to change that test anyway. Delete the old one in the same commit, after you have seen the new one fail without the behavior. If a test of a part notices the same fault, only delete the old one. If it was a general one, `GENERAL_TESTS` changes too.

## The dependencies

[cargo-deny](https://github.com/EmbarkStudios/cargo-deny) checks the packages in `Cargo.lock`: their licences, known advisories, where they come from, and whether one is there in two versions. [`deny.toml`](deny.toml) has the rules. The workflow "Dependencies" runs it once a week, and when `Cargo.lock` or the check itself changes. It is not a part of CI, so that a new advisory does not make an unrelated change fail. Run it yourself if you add or update a dependency:

```bash
cargo install --locked cargo-deny   # once
cargo deny --all-features --locked check
```

It needs a newer Rust than pefleet. If yours is too old, take an executable from [its releases](https://github.com/EmbarkStudios/cargo-deny/releases) and not the older version that cargo suggests: `deny.toml` needs 0.22.1 or later.

**If it reports an advisory,** read it, and find out whether pefleet uses the part that it is about. `cargo tree -i <package>` shows what brings the package in.

1. If there is a version without the fault, update to it with `cargo update -p <package>`, in a change of its own. If that does not reach it, the requirement in `Cargo.toml` has to change, or the package that brings it in. If people who use pefleet are affected, the change also needs a file in `changelog.d/`.
2. If there is none and pefleet is affected, avoid the part or replace the dependency. Until that is done, treat it as a vulnerability of pefleet: do not describe in public how to use it, and follow [SECURITY.md](SECURITY.md).
3. If there is none and pefleet is not affected, add the advisory to `ignore` in `deny.toml`, with the reason and a date on which it is reported again.

**If it reports a licence,** do not just add that to the list. pefleet is under the MIT licence and is handed out as an executable with these packages in it, so the maintainer has to decide whether the licence allows that.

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
- A path for `rm` that begins with a variable is written `"${VAR:?}"/...`, so that an empty variable cannot remove the wrong directory.

**Extensions are written by people who do not know pefleet.** If you change what one gets or answers, keep it small and the same for all. Messages about a broken one should name the file, the exit code, and where the output is. The shipped ones are also examples, so write them so that others can learn from them.

## Making a release

This is for the maintainer. **A version is one commit.** That commit is pushed and tagged, not "the newest `main`", so other work can go on landing. What lands later belongs to the next version.

1. Be on `main`, up to date with GitHub, and see that CI has passed there. Let nothing land during steps 2 to 4, for example by stopping the daemon of pefleet. Otherwise its code gets into this version and its file in `changelog.d/` does not, or it has to merge and test again.
2. Find the number and prepare the version:

   ```bash
   packaging/next-version.sh         # prints the next version, for example 1.2.3
   packaging/next-version.sh --why   # prints what people have to do after the update, or nothing
   packaging/prepare.sh 1.2.3
   ```

   The headings in `changelog.d/` decide [which number goes up](docs/STABILITY.md#which-number-goes-up). Only you can decide on a new first number: give it to `prepare.sh` yourself. `prepare.sh` sets the version in `Cargo.toml` (`[workspace.package]`) and `Cargo.lock`, and makes the section of the version out of the files in `changelog.d/`, which it removes. It commits nothing. If it fails, it puts all of this back. If it was killed, do that yourself with `git restore Cargo.toml Cargo.lock CHANGELOG.md changelog.d docs/TERMINALS.md`. As a second argument, it takes a file with rows for the table in `docs/TERMINALS.md`, from [real runs](#real-runs-at-night) of the commit that becomes the version. They still have the number from before, and it puts the new one there. A row in another form is left out, and it says so.
3. Read the section, and edit it if it needs that. `packaging/changelog.sh 1.2.3` prints it as it will be in the release. With the number of the last version, `git diff v1.2.2 -- CHANGELOG.md` must show nothing new in older sections. If it does, a merge has put lines there that belong to this version. Then run `cargo build --release`, and `tests/real-run.sh` once with each terminal that you have. Put the rows that it prints into the table in `docs/TERMINALS.md`. If it says no, find out why before you go on. If that needs a repair, first take back the version with the same `git restore`, then commit the repair, and begin again with step 1.
4. Commit `Cargo.toml`, `Cargo.lock`, `CHANGELOG.md`, `docs/TERMINALS.md` and the removed files as `Release 1.2.3`. From here on, other work can land again.
5. Push this commit and tag it. It is looked up by its subject, so what has landed on top of it stays out:

   ```bash
   commit=$(git log -1 --format=%H --grep='^Release 1.2.3$')
   git push origin "${commit:?there is no such commit}:main" && git tag v1.2.3 "$commit" && git push origin v1.2.3
   ```

   If this fails, see what GitHub has before you go on: `git fetch origin && git merge-base --is-ancestor "$commit" origin/main && echo there`. If it says `there`, only the tag is missing, so go on with `git tag`, or with the last push if the tag exists here. If it does not, and the reason is that `main` has moved on at GitHub, undo the release with `git revert "$commit"`, which also brings the files back. Then pull and begin again.

6. The tag starts the workflow "Release". It refuses a tag that does not fit the version, a version without a section in the changelog, and a commit that still has files in `changelog.d/`. Otherwise it builds and tests, installs the packages for Ubuntu and Debian once, and creates a draft. Read the draft when the run is green.
7. Publish the draft. Before that, nobody can download the archives and packages without an account.
8. The tap, the repository `homebrew-tap` of the same owner, fetches the new version by itself at about 06:23 and 07:23 in Japan. Before it pushes the formula, it installs and tests pefleet with it on Linux. If you do not want to wait, start its workflow by hand:

   ```bash
   gh workflow run update.yml --repo kadoppe/homebrew-tap
   ```

   The workflow follows whatever GitHub calls the latest release, also back to an older one. Its source is `packaging/tap-update.yml` here. If you change that, copy it to `.github/workflows/update.yml` in the tap.

   If it fails and you cannot wait for a repair, make the formula yourself. From the top of this repository, with the path of your clone of the tap:

   ```bash
   gh release download v1.2.3 --pattern SHA256SUMS --output - |
     packaging/formula.sh 1.2.3 > path/to/homebrew-tap/Formula/pefleet.rb
   ```

   Commit and push it there, and try `brew update && brew upgrade pefleet`.

**If something is wrong before step 7,** delete the draft and the tag, here and on GitHub. Repair it in a commit on top of the release commit, and tag that one. If `main` has moved on, do this on a branch that starts at the release commit, and merge it into `main` afterwards. **After step 7,** only a new version can repair it, because people have the checksums.

To try the workflow "Release" without a release, start it by hand on GitHub. It then builds and tests, and makes no draft.

**The workflow "Daily release" does steps 1 to 7 by itself,** for what is on `main` at GitHub. It is new, and only a person starts it. The real runs of step 3 stay with you, and the tap does step 8. It builds and tests the commit of the version on the branch `release/next`, and brings it into `main` only after that. So if something fails before, `main` is as it was, and you begin again. Start it under "Actions" on GitHub, with these choices:

- `rehearse` is on at first: it does everything up to the landing, and publishes nothing. **Switch it off for a release.** Nobody looks at a draft then.
- `read` says that you have read what people have to do after the update. Without it, a version with such a section stops.
- `again` is for a second release on the same day.

The variable `RELEASE_HOLD` stops it, with the reason that you give: `gh variable set RELEASE_HOLD --body "wait for the new driver"`, and later `gh variable delete RELEASE_HOLD`. It is read at the beginning and once more before the landing.

If the run stops, its summary says why. If a build or a test fails, see the log of that job. Change nothing in `.github/workflows/` on GitHub while it runs: the release stops then, because GitHub lets no workflow release a commit whose workflows differ from those in `main`.

If it says that `main` has the version and it is not published, open that run and click on "Re-run failed jobs", and not on "Re-run all jobs". If that does not help, publish the draft yourself. It is complete by then.

Afterwards, run `git pull --no-rebase`, because GitHub has made commits that you do not have.

### Real runs at night

`tests/nightly-real-run.sh` fetches `main` of GitHub into a clone of its own, `~/pefleet-nightly`, builds it there, and calls `tests/real-run.sh` for tmux, or for the terminals that are its arguments. Your checkout, your queue and your daemon are not touched. The answer becomes a status of the commit on GitHub, `real-run/tmux`:

| Answer | Status | What it means for a release |
|---|---|---|
| YES | `success`, with the row for `docs/TERMINALS.md` as its text | The row can go into the table |
| NO, and NO again five minutes later | `failure` | This commit should not be released |
| None, for example because something is missing, GitHub or the build failed, or the Mac slept meanwhile | None | Nothing. The table goes on showing an older version |

A NO can also come from the trial itself, for example if the agent typed something that opened a dialog or did not write its card for the gate, if Claude Code has reached a limit of your plan, or if its service is down. The second try helps only if that is over soon. Otherwise, start the script again later: the newest status counts. A terminal with a YES for the same commit, the same version of the terminal and the same one of Claude Code is left out.

Only tmux has been made for this so far. Run the other terminals by hand before you push a change to their drivers.

**To start it at 01:30 every night,** first run `tests/nightly-real-run.sh` once by hand, so that you see what is missing. It needs what `tests/real-run.sh tmux` needs, and `gh`, logged in to an account that can write to the repository. Then fill in the template for launchd, from the top of your checkout and from a shell in which `cargo`, `tmux`, `claude`, `gh` and `jq` work, because their `PATH` gets into it:

```bash
sed -e "s|@REPOSITORY@|$PWD|" -e "s|@PATH@|$PATH|" -e "s|@HOME@|$HOME|" packaging/nightly-real-run.plist \
  > "$HOME/Library/LaunchAgents/pefleet.nightly-real-run.plist"
launchctl bootstrap "gui/$(id -u)" "$HOME/Library/LaunchAgents/pefleet.nightly-real-run.plist"
launchctl kickstart "gui/$(id -u)/pefleet.nightly-real-run"    # once now, to see whether it works from there
```

What it says is in `~/Library/Logs/pefleet-nightly.log`. Look there if the rows in the table get old, because no answer is silent: for example, if the Mac lost power during a run or the script was killed, a lock or a damaged clone can stop all later runs. When no run is going on, remove `~/pefleet-nightly`, which is made again, and `~/pefleet-real-run/lock`. `launchctl bootout "gui/$(id -u)/pefleet.nightly-real-run"` ends all of this, and the file has to go too.

## Files

```text
crates/pefleet-kernel/       the rules: what happens to a queue of goals
crates/pefleet/              the program around them. Its tests/parts/ has tests for the parts, with layers.rs,
                             which says which module may use which, and tests/outside/ those for the whole program.
                             tests/promised/ has what people use it with, and no file there changes after a release
clippy.toml                  what only the engine may call. The kernel has one of its own, which replaces this one
spec/                        the rules as data, for any implementation
extensions/                  checks, watchers and conditions for gates that come with pefleet
pipelines/, prompts/         pipelines and their requests
claude-plugin/               the skills for Claude Code. One of them has scripts, with their tests in tests/parts/feedback.rs
.claude-plugin/              makes this repository a place to install them from
docs/PATTERN.md              the design and its reasons
docs/STABILITY.md            what people can rely on until 2.0
docs/ARCHITECTURE.md         the layers of the program, and where something new goes
docs/                        the other pages are for users. The table in README.md says what is where
CONTRIBUTING.md              how to report a problem, how to build and test, and what a change needs
SECURITY.md                  how to report a vulnerability, and what counts as one
CLAUDE.md                    what an agent has to know before it changes pefleet. AGENTS.md is a link to it
CHANGELOG.md                 what is new in each version
changelog.d/                 what is new since the last one, one file per change
examples/queue.sample.json   a sample queue for a made-up project
examples/verdict-adapter.sh  a sample adapter for a made-up review tool
examples/crit-adapter.sh     one for a real tool, crit, that a person starts for one goal
examples/crit-story.md       a rule that lets the worker write a story for crit, which that adapter shows
examples/review-pr/          the files for reviewing a pull request of somebody else, as docs/EXAMPLES.md describes it
deny.toml                    what cargo-deny accepts of the dependencies
packaging/                   what a release needs, with the Homebrew formula and the package for Ubuntu and Debian.
                             tap-update.yml is the workflow with which the tap fetches a new version.
                             promised.sh compares crates/pefleet/tests/promised/ with the newest one
tests/cargo.sh               runs the tests in Rust, several programs side by side
tests/run.sh                 more tests for the whole program, in bash
tests/real-run.sh            one tiny goal with the real terminal and agent, for a maintainer. Only this and the next have no stand-ins
tests/nightly-real-run.sh    the same for what is on GitHub, which hears the answer. packaging/ has a template to start it at night
tests/extensions.sh          tests for the scripts in extensions/, without pefleet
tests/lib.sh                 what these two share
tests/fake-herdr             stand-in for the herdr CLI and the agent
tests/fake-rex               stand-in for the rex CLI
tests/fake-tmux              stand-in for tmux
tests/fake-orca              stand-in for the orca CLI and the shells in its terminals
tests/fake-claude            stand-in for Claude Code, as a person starts it and as pefleet asks it about workers in tmux and Orca
tests/fake-gh                stand-in for the GitHub CLI
tests/fake-crit              stand-in for crit, the review tool of examples/crit-adapter.sh
tests/fake-ps                stand-in for ps
tests/fake-clock.c           the clocks of a machine that has slept, as a library that a test puts before that of the system
tests/fake-stty              stand-in for stty
tests/fake-on-stage          starts one of these for a test that cannot tell it where its state is
tests/fake-notify            stand-in for the notification program
```

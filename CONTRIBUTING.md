# Contributing

pefleet is a personal project with a single maintainer, and there is no promise of support. Changes are welcome.

**Changes written by an agent are welcome too, if a person stands behind them.** That person has read the change, knows why it is right, and answers the questions about it.

Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before you change the program. Its rule about layers is the most important one here.

Please follow the [code of conduct](CODE_OF_CONDUCT.md). It also says how to report abuse.

## Finding a first issue

Look for [open issues labeled `good first issue`](https://github.com/kadoppe/pefleet/issues?q=is%3Aissue%20is%3Aopen%20label%3A%22good%20first%20issue%22). Before adding the label, the maintainer checks that the task is small and has either steps to reproduce the problem or a way to check the result. The label gives agents no permission to work on the issue.

If the list is empty, a correction to a page you found hard to follow is welcome too. Say where you got stuck and what would have helped.

## Reporting a problem or an idea

[Open an issue](https://github.com/kadoppe/pefleet/issues/new/choose). There is a form for each of the two, and most of its fields are optional. Those at the end help whoever does the work: when it is done, what is out of scope, and what is already decided. Logs and queues can contain private things, so read what you paste. For a vulnerability, follow [SECURITY.md](SECURITY.md) instead.

**The label `accepted`** means that the maintainer has read the issue, and that agents may work on it. The maintainer's agents work only on issues that the maintainer has opened or that have this label, because anybody can open an issue, and its text becomes an instruction to an agent. Only the maintainer gives the label. It stands for the text that the maintainer has read, and not for later edits or what others write below it. An issue without it has not been turned down, and the label does not say when something happens. This is how the maintainer works. pefleet can [check it](docs/ISSUES.md#whose-text-counts) for goals that are added with `--from`, if it is set up for that.

**When to expect a reply.** The maintainer reads issues and reviews pull requests as time allows. There is no guarantee of a reply or a review, or of how long either will take. If a change would take a lot of work, ask about the approach in an issue and wait for feedback before starting.

## Watching a first quick start

Ask someone new to pefleet if you may listen and take an anonymous note as they try it. Read [Before you run it](README.md#before-you-run-it) together. Use only the throwaway repository in the [quick start](README.md#quick-start). Keep screens private, pause for sign-in or permission prompts and stop if anything looks unsafe.

1. Ask, “Can you get the demo greeting committed and tell me how you know it worked?” Let them follow the README and say what they expect next. Wait before offering hints. At the first hesitation, ask what they expected and what happened. [If the quick start stops](docs/INSTALL.md#if-the-quick-start-stops) may help them continue.
2. Count it as a success if, before merging, they can tell you that `pefleet list` shows `hello` as `done` and that `git show pefleet/hello` shows a greeting in `hello.txt`.
3. Note only the outcome (unaided, helped or stopped), first obstacle, repair and how to check it. Leave out personal details, paths and raw output. Never record the session. A made-up example follows.

   > Finished with help | First obstacle: expected the greeting in the original directory, found no file | Repair: explain where to look before merging | Retry: can the next person find it unaided?

If nothing got in the way, write “none” for the obstacle. Otherwise, fix it and try the same task again with the next person.

## Building and testing

You need Rust 1.88 or later, a C compiler as `cc`, bash, jq and git. The landing experiment's outside tests also use Python 3.9 or later. The tests need no terminal and no agent, because stand-ins in `tests/` take their place. Each test works in a temporary directory that is removed at the end.

Leave `TMPDIR` at its system default for these directories, or choose a short path outside checkouts. A test can find a parent repository or pick up its shipped files. Even a symlink into a checkout has this problem. If the tests warn about `TMPDIR`, unset it for the run or choose another directory. Long paths can also push text off a simulated screen.

For a git that does not answer, see [the stand-in](crates/pefleet/tests/common/silence.rs). It has a deadline of its own and ends if the test dies. Check that the call has ended before releasing it. Never make git read a named pipe in its configuration. Removing the directory cannot wake a reader that is already waiting.

Keep builds, logs and repository copies under `target/scratch/`. To put Cargo output there, set `export CARGO_TARGET_DIR="$PWD/target/scratch/build"` at the repository root. The scripts and examples below still look in `target/debug`. In a fresh checkout with no `target/debug`, link it to the build with `ln -s scratch/build/debug target/debug` after building.

```bash
# The parts of the program
cargo test --workspace

# The same, but eight test programs side by side, which takes much less time
tests/cargo.sh

# Build both programs before testing pefleet alone or running the scripts below
cargo build

# Only one crate, the tests in one file of tests/parts, or those of the parts with "lock" in their name
cargo test -p pefleet-kernel
cargo test -p pefleet --test parts terminals::
cargo test -p pefleet --test parts lock

# The whole program from outside, or only those with "park" in their name
cargo test -p pefleet --test outside
cargo test -p pefleet --test outside park

# The extensions that are written in Rust
cargo test -p pefleet-extensions
```

The outside tests start the executable that Cargo just built. To test another one, set `PEFLEET_UNDER_TEST` to its absolute path. Keep its shipped files beside it. A wrapper has to start pefleet with `exec`. Leave release builds to CI and the release workflow.

**If you maintain a test driver**, run the workspace tests. On older branches that track `tests/run.sh`, also run that script after `cargo build`, with no build running at the same time. Check the tree at the commit under test (for example, `git ls-tree --name-only HEAD -- tests/run.sh`). If the lookup fails or a tracked script is missing or not executable, stop. On newer branches Cargo runs the outside tests on the terminals they need. There is no extra pass per terminal.

**`cargo build` makes two programs.** The second one, `pefleet-extensions`, is behind the shipped extensions that are [written in Rust](docs/ARCHITECTURE.md#the-extensions-in-rust), and some tests of pefleet run these. `cargo test -p pefleet` does not build it, so run `cargo build` before, also after a change in `crates/pefleet-extensions`. Otherwise you test an old one, or a test fails with `pefleet-extensions is missing`. `cargo test --workspace` builds both.

`crates/pefleet/tests/outside/update.rs` is about updates: an older pefleet begins with a queue, and yours goes on with it. `PEFLEET_BEFORE` is the absolute path of the older one, in its unpacked archive, because it needs the files beside it. Without the variable, these tests pass without testing anything, and only `--nocapture` shows that. CI runs them on Linux with the newest release, and with 0.10.0 for people who skip versions. If you change what is in the queue, or what passes between the daemon, its workers and the commands, run them yourself:

```bash
PEFLEET_BEFORE=/path/to/pefleet-0.10.0-aarch64-apple-darwin/pefleet \
  cargo test -p pefleet --test outside update:: -- --nocapture
```

The older program meets the stand-ins of today, and until `s.update()` a test can use only what 0.10.0 has. If it fails because a stand-in no longer answers one of its questions, let the stand-in answer it again, as the real terminal does. If the real one does not either, the older program is broken there anyway, and the tests have to leave out that terminal, but only for that older release. If 0.10.0 cannot work with the stand-ins at all any more, put the oldest release that can into the job `update` in `ci.yml`, and say why there.

Before asking for review, run `cargo test -p pefleet-extensions` after changing a shipped extension, its launcher, `tests/fake-gh` or `tests/fake-cards`. If the heading check fails, describe the kind of extension and what it does on the second line of the file it names (for example, `# Check: the goal adds no TODO.`). Run the check again before review.

`tests/cargo.sh` prints how each program went, then everything that they said, and at the end which have failed. It takes options of cargo such as `--locked` and `-p`, but to choose single tests, call `cargo test`. On macOS, it also calls the real git instead of `/usr/bin/git`, which only looks that one up, and it puts bash 3.2 first in `PATH`, as CI does. In the tests that it runs, git knows no name of a person, as on the Linux machines of CI. If a busy machine makes tests fail, `cargo test` is the calmer way.

**The tests can run in a session of an agent.** The commands that they play get neither `CLAUDE_CODE_SESSION_ID` nor `CODEX_THREAD_ID`, nor the variable of any other agent by which pefleet tells which session ran a command. `Stage::command` removes these by the names that the agents give. A test that wants a session sets one. The sandbox of Codex CLI lets no command run `/bin/ps`, which some tests call on purpose, so these fail there: `an_errand_whose_sender_is_killed_while_it_sends_fails` and `a_review_that_nobody_needs_ends_with_its_tool` in `crates/pefleet/tests/outside`, `the_daemon_is_called_by_the_name_that_was_typed` in `crates/pefleet/tests/parts`, and `a_server_that_is_no_child_is_ended` in `crates/pefleet-extensions`. The sandbox covers everything that `cargo test` starts, so let Codex run that command outside of its sandbox when it asks, or run these tests again by name outside of it, as in `cargo test -p pefleet --test outside an_errand_whose_sender`.

Scripts have to work with bash 3.2, which comes with macOS. They find bash through `PATH`, so on macOS, put that one first. Only `tests/cargo.sh` does that by itself:

```bash
dir=$(mktemp -d)
ln -s /bin/bash "$dir/bash"
PATH="$dir:$PATH" cargo test -p pefleet-extensions
```

While you work, run the tests that your change can affect. Before you open a pull request, run these:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
tests/cargo.sh --locked        # or cargo test --workspace --locked
mise exec --locked shellcheck -- shellcheck path/to/script    # or use the pinned shellcheck directly
```

The tests of the package for Ubuntu and Debian need `dpkg-deb`. Where it is missing, as on most Macs, they pass without testing anything, and only `--nocapture` shows that. CI has it on Linux. `packaging/try-deb.sh` installs and removes a package in a container, as the release workflow does. Its first lines say how to start it.

The tests in which the machine sleeps give pefleet another clock with a library, `tests/fake-clock.c`. A static pefleet, like the one for Linux in a release, cannot load it. These tests then pass without testing anything, and only `--nocapture` shows that. CI tests a pefleet that is not static, and sets `FAKE_CLOCK=required`, so that they would fail there instead. On Linux, they need `readelf` from the binutils to tell the two apart.

All of this uses stand-ins, so it says nothing about a new version of a terminal or of Claude Code. `tests/real-run.sh tmux`, or with `herdr`, `rex` or `orca`, lets the real agent do a tiny goal with two steps and a gate in the real terminal, and ends with yes or no, or says why there is no answer. The name `pefleet` leads the agent to a stand-in for an older one, so it is a no if the request does not lead it to the pefleet that is tested, or if it has not written the card for the gate. It has a directory and a queue of its own, takes about a minute. If the server of Rex does not run, it starts for the run, and brings your old sessions back. The first time, it says what you have to do before, such as trusting its directory. If it says yes, it prints a row for the table in [docs/TERMINALS.md](docs/TERMINALS.md#what-has-been-tested). Put that in place of the row of the same terminal, so that the table keeps one row for each. For Herdr, start it in one of its panes. No CI runs it, but the Mac of the maintainer can do it [at night](#real-runs-at-night).

For timing comparisons, keep the host, toolchain, build cache and thread count the same. Save the output of the timed command once. Compare each test program by crate and target, and the whole command by wall time. Programs run side by side in `tests/cargo.sh`, so adding their durations counts some seconds twice. Both integration suites bypass the macOS git launcher when possible. The stand-ins in the outside tests of `tests/real-run.sh` use a shorter tick and polling interval with the same deadline.

GitHub Actions runs all of this except for `shellcheck`, with plain `cargo test`, on macOS and Linux, for every pull request and every push to `main`. On macOS, the tests run with bash 3.2 there. The tests from outside also run against a release build. The release workflow runs them against each unpacked archive.

**To try something out in a copy of the repository,** make the copy below `target/scratch/` with `git clone`, and build there too. It has only what you have committed. git ignores that directory, and it goes away with the worktree. Do not use `cp`: the copy of a worktree has no repository of its own, so git in it would work on yours.

**Never use `pkill` or `killall`,** and end only processes that you started, by their PID. macOS takes options after the pattern as more patterns, and one such call ended programs all over a machine.

For offline checks of shipped skills, worker requests and inbox cards, see
[Evaluating model workflows](tests/skill-evals/README.md). Model runs are optional.

### Timing a local landing

This experiment is for developing pefleet on a Mac. All normal checks still apply. Try
`cargo test --locked -p pefleet --test outside pilot::` after building. It uses disposable
repositories, a real gate and stand-ins for the worker and the checks.

To time the actual checks without landing, use a clean worktree one commit ahead of local
`main`. Rewrap one plain paragraph at the start of `docs/PATTERN.md`, keeping the words and
spaces between them the same. Run `time python3 tests/landing.py quick`. This checks the
diff, formatting, Clippy, the debug build and the document tests. Keep its output and the
printed log directory. For the comparison, time the ordinary full procedure on the same
commit in a separate idle window with the same cache conditions. Measure the time holding
`land` separately from the wait for it and the wait for the next verified base.

**An opt-in rehearsal.** Use a disposable clone first. This needs a trusted checkout with
`main` checked out, one writer, one outstanding change and a supervised verifier. Nobody
else may switch branches, rewrite history, run a suite or start work outside the guard.
If you cannot ensure this, use the ordinary full procedure. The pilot has no effect on CI
or on the mandatory release checks.

1. Use absolute paths to the reviewed helper and the private programs. In the main checkout,
   run `python3 HELPER verify SUITE` once to establish a full pass. SUITE is the existing
   local `suite.sh DIR` program that writes results and a summary. Keep its output private.
   Use `python3 HELPER guard` before admitting work and as the first part of setup in every
   new worktree. Drain prior work first. Setup does not repeat on an existing worktree.
2. Only with separate permission to defer the suite for new trial goals, use private steps
   with the existing review and history checks and a personal gate. In the primary checkout
   run `python3 HELPER watch pefleet/ID SUITE PUBLIC` in the foreground. PUBLIC is the
   existing public-history check. Wait for ready with the
   exact proposed commit, then approve that commit with `pefleet approve ID`.
3. The private land step holds `land`, checks `trunk/merged` and the local public-history
   safeguard, then runs a final check marked `# pefleet-changes: advances local main` that
   calls `python3 HELPER land PUBLIC` from the goal worktree.
   Allow enough time for the checks within the extension timeout. Keep the normal steps,
   prompts, `suite/ran` and `trunk/land` intact for strict work. A quick run never earns
   `tested`. On refusal inspect the reason and return to the full procedure before landing.
4. After the fast-forward the verifier runs SUITE on a detached copy of the approved commit.
   Check `python3 HELPER status`. The slot is free but new work waits for a full pass.
   After interruption check Git and any surviving processes, then run `python3 HELPER resume SUITE`
   for pending work. If the watcher stopped before reservation, start it again. At three
   hours the verifier reports a failure. Let any surviving suite finish before retrying.
5. On failure the goal owner inspects the logs and the proposed inverse diff against today's
   main. Repair separately under full review. Nothing reverts automatically. Run
   `python3 HELPER verify SUITE` on the repaired tip. To disable, stop selecting the private
   steps, drain pending work and require a passing guard before retiring the guard and verifier.
   Keep `.git/landing-pilot` and the evidence under `target/scratch/` until then.

### Checking instructions

Run `tests/lint-agent-instructions.sh` from the root after staging. The Linux Rust job and optional hk hook run the same check. Put the exact agnix version in [mise.toml](mise.toml) on PATH from a verified archive for your platform, or use mise as below. The check needs Bash, Git, Perl (30-second timeout per agnix call) and jq. It reads the index in an isolated directory, including both agent rule names, all skill Markdown and their local links. Incomplete discovery, errors and warnings fail. AS-021 estimates tokens. Cut unnecessary rules and examples before considering a split. Check [marketplace layouts](claude-plugin/README.md#changing-the-skills) separately.

The check needs mise on PATH to read the staged version with `mise config get --file`, even when you supply agnix yourself. Use the release in [the shared setup](.github/actions/mise-tool/action.yml). The script refuses a different version of agnix, including one selected by unstaged changes to `mise.toml`.

In a trusted clone with mise, run `mise exec --locked hk github:agent-sh/agnix -- hk check --all` for a one-off check. This can install the two named tools. No separate Pkl installation is needed. The [lockfile](mise.lock) covers Linux x64 and macOS arm64. On other platforms use verified binaries from the releases. These tools are optional for contributors. Running pefleet needs no mise. Rust and the system Bash stay separate, as does actionlint, which has no version specified in the workflows.

To upgrade a tool, edit its exact version in `mise.toml` and run `mise lock --platform linux-x64,macos-arm64` with the mise version in [the shared setup](.github/actions/mise-tool/action.yml). Review the release URLs and SHA-256 checksums against the published archives, especially the Linux x64 GNU archive for agnix. Stage both files and rerun the affected check. CI and Dependencies each install only the tool they use with `--locked`.

To compare linters, give `tests/lint-agent-instructions.sh` one name, several names separated by spaces (such as `agnix skill-validator`), or `all`. With no arguments it runs only required checks. Each selected tool reads its inputs from the same copy of the index, even after another fails. Exit 1 means required findings. Unknown names and incomplete checks return 2. Advisory findings alone return 0.

For [Skill Validator](https://github.com/skillland-io/skill-validator), install the optional [skills profile](mise.skills.toml) once in a trusted clone with the shared mise release. Installation needs network access. The runner works offline and never installs tools.

```bash
mise -E skills install --locked node npm:@skillland/validator
tests/lint-agent-instructions.sh skill-validator
```

The runner checks the installed Node, validator and YAML versions against the staged pins. It expects mise's Aube layout and trusts the installed files between runs. To upgrade, edit `mise.skills.toml`, run `mise -E skills lock --platform linux-x64,macos-arm64 node npm:@skillland/validator` and review and stage the profile, `mise.skills.lock` and generated files under `.mise/locks/mise.skills/` together. Check the Node archive checksums and both npm integrity hashes before installing.

Skill Validator checks the six bundled folders locally and links to its rules. It cannot check CLAUDE.md or AGENTS.md. It counts .jq files without reading them and skips supporting content over 200,000 bytes. Check sibling links with agnix before acting on `broken-links`.

To try another tool, add `name:advisory` to `linters` and a case in `run_linter` calling its function. Pin the tool, state its coverage, use `materialize` for staged inputs in `$tree` and `bounded` for the CLI. Verify completeness before reporting. In the adapter exit 10 for findings, 2 for incomplete checks and 0 for success. Remove the entry, case, function and unused pins to drop it. See the [stand-in test](crates/pefleet/tests/outside/guide.rs).

For optional local [hk](https://hk.jdx.dev/cli/install.html) hooks, check existing hooks and `core.hooksPath` first. Global hk may already run this configuration. Git 2.54+ supports local hk alongside existing hooks. If hook paths conflict on older Git, leave them intact and check manually. Never force replacement.

Run `mise install --locked hk github:agent-sh/agnix` once and put mise shims on PATH in every environment that starts Git, including editors. From the repository root, check `hk --version` and `agnix --version`. The project selects both without global versions. Only if you want local hooks, run:

```bash
mise exec --locked hk -- hk install
git hook run pre-commit
```

The hook does no installation, fixing, staging or stashing. To remove local hk hooks run `mise exec --locked hk -- hk uninstall` in that clone. This affects all local hk hooks there. Leave shared installations to their owner.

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

For [instruction changes](CLAUDE.md#minimum-instructions), compare what an ordinary task and each affected action require reading, including fetched text. Test the failure path. Run the [instruction check](#checking-instructions).

- **Tests that fail without it.** Try that for each new one.
  - A rule: a case in `spec/`. [Its README](spec/README.md) describes the format, and how to find out whether the cases notice a broken rule.
  - A driver or another part of the program: `crates/pefleet/tests/parts/`, or next to the code if it is private. A new file there needs a `mod` in `main.rs`. Each file directly in `crates/pefleet/tests/` is a program of its own, and all of pefleet is linked into it again after every change. So only a test that needs a process for itself belongs there.
  - A driver or a stand-in for a terminal: run `cargo test -p pefleet --test parts terminals::` and `cargo test -p pefleet --test outside` before the review.
  - A text that people, workers or other programs get: its expected form is in `crates/pefleet/tests/texts/`. Change that file by hand.
  - An extension in Rust: `crates/pefleet-extensions/tests/outside/`, which starts the small file as pefleet does, with the same stand-ins. If it has an example in `examples/extensions/`, that one is run too and has to give the same answer. Older tests of `gate/*` are in `crates/pefleet/tests/outside/extensions.rs`. A decision that needs no process is tested next to the code.
  - What pefleet does with a goal from round to round, if neither the terminal nor what a command prints is the subject: `crates/pefleet/tests/parts/stories/`, with a file for each subject. It looks like a test from outside and costs a quarter of the CPU time, because nothing starts pefleet or a stand-in for a terminal. The top of `mod.rs` there says what does not work there.
  - What a person sees from outside: `crates/pefleet/tests/outside/`, see [below](#writing-a-test-from-outside).
- **The documentation**, if something in it is no longer true or is missing. Each subject has one page in `docs/`, and the table in the [README](README.md#documentation) says which. Commands, options, settings and keys of `queue.json` are in [docs/REFERENCE.md](docs/REFERENCE.md), and a new one also needs a word on the page about its subject. Change the README only if the installation, the quick start or what pefleet is in a sentence has changed, or for a new page. Do not rename a heading without need, because links and the skills use it. If a design decision changed, also [docs/PATTERN.md](docs/PATTERN.md), and if a layer did, docs/ARCHITECTURE.md.
- **Nothing that breaks what people use in scripts.** [docs/STABILITY.md](docs/STABILITY.md) says what may not change. The files in `crates/pefleet/tests/promised/` stand for these people: **one that was in a release is never edited.** A version before a release, such as `1.2.3-rc.1`, does not count. Something new that is promised gets a new one, whose name begins like that of another file of its kind, such as `check-` or `names-`. `cargo test` tries all of them, and `packaging/promised.sh` compares them with the newest release. CI runs both.
- **The skills** in `claude-plugin/skills/`, in the same change, if an agent should use what is new, such as a command, an option, an event of `wait` or a setting. What no skill names is not used. Say when to use it, as [Changing the skills](claude-plugin/README.md#changing-the-skills) describes. If agents need not know it, put it into the list in `crates/pefleet/tests/parts/skills.rs`, with the reason. `cargo test` finds what is in neither. Look at the skills too if you change a command or a key. They use some that are not promised: `list`, `next`, `issues`, `allow`, `times`, `insights --json`, `base_commit`, `feedback` and the text of a goal in `queue.json`, the IDs in `history.jsonl`, and the words at the beginning of a line of the log. `give-feedback` reads the sessions of Claude Code with a script of its own, so a change of their format concerns that too.
- **A file in `changelog.d/`**, if users notice the change. See [The changelog](#the-changelog).

Match the effort of proving something to what can go wrong. One run that shows the behavior is enough.

### What the user can observe

Start with the person, action and expected result in the intended environment. Agree on what would disprove it, including a later failure if continued operation matters. At review and after landing, report what changed where, what local tests, stand-ins and CI exercised, and what someone observed on the target. Give the revision, time or relevant window and a safe reference. Preserve failed and pending checks with a next step, owner and blocker in the goal notes. Approval cannot supply an observation.

For #212 and #251 the original idle conversation had to collect events from its own queue without a person returning. Use these examples to review the evidence.

- **No host check.** The stand-in passed. Real delivery is pending. A listener was present, but the scheduled check could not reach the queue. The operator needs access to the original host to check the next eligible delivery.
- **Readiness lost.** One genuine receipt proved one delivery. The next reservation for a stale event had no matching receipt. Continued delivery is pending. The operator should return to the original conversation and reconcile outstanding work before relying on another wake.
- **Positive check.** In a simulation, arm once. Observe the original idle conversation fetch the complete event on the intended host and queue. Match the batch to its receipt. Check a second distinct event across another idle boundary after daemon exit, without prompting or rearming. Report only the interval exercised. A real claim also needs the authorized host checks in [the operating guide](docs/OPERATING.md). Receipt alone cannot show reading or action.

Use existing observations first. A different thread, changed binding, timeout or inaccessible state cannot verify delivery. Record a missed required deadline as a failure. Preserve pending events. Respect opt-out. Never acknowledge events as probes or inject input. Get separate consent before any live trial. If the request ends at a local change, inspecting the result at the requested revision can settle it without a live trial.

### Review checklist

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

Test at the cheapest place that can notice the fault. A rule needs no process, most parts can be tested alone, and what happens to a goal from round to round can be a story in `parts/stories/`. A test from outside is for what only the whole program shows: what commands print, the daemon, several processes, git and extensions together. It looks like this:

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
- To give a program another `PATH`, begin with `path()` from `common`, or with `path()` of the stage, and not with the `PATH` of the tests. Those put `tests/not-real` first: under the names of the real terminals and agent, it holds a stand-in that fails, so that a test without the setting of a stand-in cannot reach the real one.
- Write a program that the test needs with `extension`, or with `script` from `common`. On Linux, one that is still open for writing cannot be started.

Use `play_only_on("rex", |s| { ... })` for a test specific to Rex, and likewise for the other terminals.

## The dependencies

[cargo-deny](https://github.com/EmbarkStudios/cargo-deny) checks the packages in `Cargo.lock`: their licences, known advisories, where they come from, and whether one is there in two versions. [`deny.toml`](deny.toml) has the rules. The workflow "Dependencies" runs it once a week, and when `Cargo.lock` or the check itself changes. It is not a part of CI, so that a new advisory does not make an unrelated change fail. Run it yourself if you add or update a dependency:

```bash
mise exec --locked cargo-deny -- cargo deny --all-features --locked check
```

For this check without mise, put the version from `mise.toml` on PATH from [its releases](https://github.com/EmbarkStudios/cargo-deny/releases) and run `cargo deny --all-features --locked check`.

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

**Extensions are written by people who do not know pefleet.** If you change what one gets or answers, keep it small and the same for all. Messages about a broken one should name the file, the exit code, and where the output is. Those in `examples/extensions/` are there to learn from, so keep them short and clear. The shipped ones are [written in Rust](docs/EXTENSIONS.md#shipped-extensions-in-rust).

## Making a release

This is for the maintainer. The workflow "Daily release" on GitHub makes the versions, and there is no other way. It takes what is on `main` at GitHub, gives it a number, and makes the section in `CHANGELOG.md` out of the files in `changelog.d/`. That becomes a commit on the branch `release/next`, which the workflow builds and tests on every platform. As soon as there is a version to make, the workflow prepares it and starts these checks while it waits for CI on the original commit. It may spend runner time on a version that never lands. Start "Daily release" on `main`. A push on its own starts CI. Only if both commits pass does the release commit land on `main`, and the version is published at once. If something fails before that, `main` is as it was.

**So a push to `main` is the permission to release.** Nobody looks at a version between the push and the people who use pefleet. What should wait is not pushed, or you [hold the release](#holding-a-release).

### What happens at night

All times are in Japan. GitHub can start a run late or drop it.

| Time | What |
|---|---|
| 01:30 | Your Mac tries `main` of GitHub with a real terminal, if it is awake and [set up for that](#real-runs-at-night) |
| 02:43 | "Daily release" |
| 05:13 | The same again. It does nothing if the first one has released, and otherwise begins anew |
| 06:23, 07:23 | [The tap](#the-tap) looks for a new version |

The nights begin once the lines with `schedule` in `.github/workflows/daily.yml` are no longer comments. **Commit them yourself,** because GitHub sends the mail about a failed night to whoever last changed them. GitHub can switch them off if nothing happens in the repository for 60 days.

There is no version if nothing is in `changelog.d/`, or if there was one on the same day. The workflow stops, and says why in its summary, in these cases:

- `RELEASE_HOLD` is set.
- People have to do something after the update. Read that section, and [start the workflow by hand](#starting-it-by-hand) with `read`. No night releases it before that.
- The newest [real run](#real-runs-at-night) of this commit said no. It asks only at the beginning, so a no that comes later stops nothing.
- CI is not green. After a confirmed test or build failure, only the failed jobs run again, once per CI run. The summary and the original attempt show the failure. A cancellation or an unclear result stops the release. [Jobs without a machine](#if-github-has-no-machine) do not count as that.
- A release is unfinished.

### What Daily release can take from CI

CI 52976861873 tested `780af76c`. Daily release 52976858389 tested its child `0b196f28` for 0.27.0. The diff moved six fragments into the changelog and changed the workspace version and three local package versions in the lockfile. Even that changes what `pefleet` says to a waiting client, how it detects updates and what `doctor` reports. All four Mac runs of **pefleet** from outside stay. The saving is in the separate **pefleet-extensions** tests.

| Check | Before | With matching evidence |
| --- | --- | --- |
| CI on main | Both Rust jobs, Mac debug outside, Mac inventory, both optimized outside jobs and both Update jobs | Same eight checks |
| Mac workspace on the candidate | All tests on aarch64-apple-darwin | All pefleet, kernel and extension unit tests, plus the seven extension outside tests in `start::` |
| Extension outside tests across both Mac workspaces | 399 twice | 399 on main and seven on the candidate |
| Linux workspace on the candidate | Both aarch64 and x86_64 with musl | Both in full |
| Optimized candidate programs | Build, check both versions, pack, unpack and test on all three targets | Same three checks of the actual archives |
| Distribution | Static linking on Linux, both Debian packages, checksums, formula, notes and draft | All unchanged |

The extension tests use stand-ins for pefleet. Only the `--version` branch in the extension program reads its package version. The test for it is in `start.rs`. The other 392 cases exercise the same source behavior. They cannot vouch for a shipped binary. The optimized CI builds use the checkout. Linux CI also needs a dynamic program for the fake clock, which cannot be loaded into the static musl programs.

The release predicts the whole Git tree from the base, the new version and the date. Even a change to a terminal row or an extra change inside Cargo.lock sends it through full testing. Both jobs check the reviewed source digest in `packaging/mac-inputs.sh`, the Mac image, tools, native and explicit target and locked default features of the test builds. After a change to the audited files, review the extension code, tests, stand-ins, scripts, manifests and profile settings for new inputs, including reads of the version and released files. Only then take the digest from `packaging/mac-inputs.sh audit` at the committed revision and update `reviewed`. Leaving it alone runs all tests.

### How the Mac jobs fit together

Daily release prepares the candidate while CI runs. On main, Rust (macos-latest) runs lint, workspace tests including extension outside, and the `wait::` part of pefleet outside. Mac debug outside takes every other pefleet outside case. Both use the native debug build, Bash 3.2 and the required fake clock. Each compares the names and ignored cases it actually saw with its share of the harness list. Mac inventory on Linux requires the two complete lists to match. When adding a test target, check the ownership list in `packaging/mac-tests.sh` against `cargo test --workspace --locked --no-run`. Keep doctests and compilation of examples. Rebalance by module using timings, including the extra cold build on the second Mac.

On the candidate, Mac core runs the non-outside workspace tests. Test (aarch64-apple-darwin) runs all pefleet outside tests before looking once for evidence. This gives CI time to finish without holding a Mac idle. Only the current successful first attempt on the exact base can supply evidence. An ineligible tree, unfinished run, missing proof or rerun of this outside leg runs extension outside in full. Mac verification requires both candidate jobs. Rehearsal and publication check the receipt again, including the base run, attempt, three Mac check IDs and artifact on a match. Changed evidence then stops the release. After a failed-only rerun, GitHub must still show the successful version step on the original outside job for reuse and both other checks green. Before landing, start Daily release again with `full=true` for fresh tests. After landing follow the interrupted release instructions below.

**Measured on e33dfe49.** CI 53265466605 attempts 1 and 2 spent 47s on Clippy, 121/116s building tests, 1103/1072s on pefleet outside and 395/358s on parts. Both reached the 30-minute limit during extension outside. The 73 wait cases finished over roughly 150s in each log, an estimate of their weight with parallel test threads. Daily release 53265471477 took 32m18s for the full candidate workspace including 223s for extension outside. The optimized main job took 20m05s (121s build, 64s harness build, 1008s tests). The candidate build took 2m20s and the unpacked suite 16m27s including another 65s harness build. The first attempts occupied Macs for 101m33s before retries. No publication time was observed.

**Estimates in seconds.** The replay in `tests/parts/daily.rs` queues base core, debug outside and optimized CI first, then candidate build, outside, core and unpacked tests. It assumes the old base could finish in 1920s without a cap, the observed full candidate and optimized jobs, a 43s candidate start delay, Linux readiness at 990/1020s, all builds required before unpacking, 10s joins and 60s for final checks and publication. Split estimates including builds are 1020/1080s on main and 600/1240s on the candidate with reuse. A miss adds 213s. The retry column repeats only debug outside after 60s and uses full candidate verification.

| Mac slots | Old, full | Split, match | Split, retry |
| --- | ---: | ---: | ---: |
| 1 | 6250 | 6332 | 7635 |
| 2 | 3343 | 3507 | 3975 |
| 8 | 2041 | 1353 | 2415 |
| Occupied Mac seconds | 6190 | 6272 | 7565 |

Extra builds can outweigh the 392 avoided tests. The two short Linux joins also cost runner time. Queue order, image changes and later CI completion can prevent reuse. On the next ordinary CI and rehearsal compare job start and finish times, the Mac summary, retries and runner totals. Check the interval from push through publication separately on the next real release.

### Before and after

To [announce a change on its issue](docs/ISSUES.md#tell-an-issue-what-shipped), annotate its changelog point after landing and before publication. This is optional. The release workflow sends no comments.

- **Before you push,** read the new files in `changelog.d/`, because they are the text of the release. `packaging/next-version.sh` prints the number that comes next, and with `--why`, what people have to do after the update. The headings decide [which number goes up](docs/STABILITY.md#which-number-goes-up), but never the first one: it stays at 0, because pefleet is a beta.
- **If you have changed a driver,** run `cargo build --release` and then `tests/real-run.sh` with that terminal before you push, because at night only tmux is tried. Do not commit the row that it prints: it has the number of the last version. If you want it in the table, run `tests/nightly-real-run.sh` with the terminal after the push, and the release puts it there with the right number.
- **In the morning,** run `git pull --no-rebase` before you push, because GitHub has commits that you do not have. If a file in `changelog.d/` has a conflict, it was released and then edited here: put only what is new into a new file. After the merge, `git diff origin/main -- CHANGELOG.md` has to be empty.
- **To hear of new versions,** watch the releases of the repository on GitHub (*Watch → Custom → Releases*).

### Starting it by hand

Under "Actions" on GitHub, or like this:

```bash
gh workflow run daily.yml -f rehearse=false
```

- `rehearse` is on if you say nothing: the workflow does everything up to the landing, and publishes nothing.
- `full=true` runs the entire Mac workspace even if CI already tested the extension behavior.
- `read=true` says that you have read what people have to do after the update.
- `again=true` is for a second version on the same day.

To try only whether everything builds and passes, also on another branch, start the workflow "Release". It publishes nothing.

### Holding a release

```bash
gh variable set RELEASE_HOLD --body "wait for the new driver"
gh variable delete RELEASE_HOLD
```

The workflow reads it at the beginning and once more before the landing. While it is set, each run that has something to release fails, and its summary has your reason.

### If GitHub has no machine

Sometimes GitHub finds no machine for a job within about 15 minutes, mostly on macOS. The run then counts as failed, although nothing is wrong with the code. The workflow "Missing machines" looks at each run of "Daily release" and of CI on `main` that has failed. If that was the only reason, it waits 10 minutes and runs these jobs again, and does so after each of the first three attempts. It goes on with the same run, so what was built and tested stays as it is. If a daily release has begun anew meanwhile, also as a rehearsal, it leaves the older one alone.

If any job has started and failed, it repeats nothing. Only "Daily release" can request the one retry of failed CI jobs described above. A failed workspace job still runs its entire suite again. A test failure on the release commit itself needs a manual rerun or a new release run.

- **GitHub can still send its mail about the first attempt.** Wait before you act on it. If "Missing machines" fails too, its error says which jobs got no machine in the end. Then click on "Re-run failed jobs" in the run that it names, or wait for the next night.
- **To switch it off,** set the variable `REPEAT_LIMIT` to 0. Another number, up to 99, is that of the attempts after which it tries again. What is waiting already goes on, unless you cancel that run of "Missing machines". With 0, the one retry for confirmed CI failures stays on. Jobs without a machine get no automatic retry.

```bash
gh variable set REPEAT_LIMIT --body 0
gh variable delete REPEAT_LIMIT
```

- **To see what it makes of a run,** which changes nothing: `LOOK=true GITHUB_REPOSITORY=owner/name packaging/repeat.sh <ID>`. The ID is the number in the address of the run. `gh workflow run machines.yml -f run=<ID>` does the same on GitHub, and with `-f look=false`, it does what it would have done by itself.

GitHub does not document how it marks such a job. `packaging/repeat.sh` knows the text that it shows. If that changes, nothing is repeated any more, and the script needs the new one.

The final check looks for all eight CI jobs on the exact base and the same successful run and attempt. Only the steps called "Test the workspace", "Test the workspace core", "Test the outside complement", "Build the release executables", "Test the release build" and "Update from it" qualify for an automatic failure retry. Keep these names in `packaging/repeat.sh` in sync with CI. If you change the CI matrix or its job names, update `packaging/github.sh` and its fixture in `crates/pefleet/tests/parts/daily.rs`. Both a rehearsal and a publication download the artifacts named for the release commit and check all five files against the manifest. A rehearsal removes its temporary branch and stops there. Before landing and before publishing, the workflow checks CI again and compares the target and uploaded asset digests of the draft with the verified files. A missing digest stops publication.

### If it stops

If `main` moved before landing, even a clean merge would bring in an untested combination. Start a new daily run from the new tip. The same applies if another CI run or attempt superseded the one that passed. A failed run may leave `release/next`, which the next preparation resets. If another draft already exists for the same version, check its target and whether it has landed before clearing any abandoned draft. Never discard a draft for a version already on `main`.

The first line of the summary says why. Usually there is nothing to repair but the reason itself, and the next night begins anew. If a build or a test has failed, see the log of that job. Change nothing in `.github/workflows/` on GitHub while it runs: the release stops then, because GitHub lets no workflow release a commit whose workflows differ from those in `main`.

**If `main` has the version and it is not published,** no later night repairs that. Open the run that the summary names and click on "Re-run failed jobs", and not on "Re-run all jobs". If that does not help, check the draft target, tag, files and successful checks first, especially if main has advanced since landing. Only then publish the complete draft yourself: `gh release edit v1.2.3 --draft=false --latest`. If the summary says that the version is published and something is wrong with `main` or the tag, do what it says there.

The workflow pushes to `main` itself. If you protect that branch, allow it to. The commit of the version has no run of CI, because the workflow has tested it.

### The tap

The tap, the repository `homebrew-tap` of the same owner, fetches each new version by itself. Before it pushes the formula, it installs and tests pefleet with it on Linux. If you do not want to wait, start its workflow by hand:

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

### Taking a bad release back

Whoever has the version keeps it until there is a newer one: Homebrew does not go back, and an older pefleet may not read the queue of a newer one. **Never delete a release, and never move its tag.** Instead, with 1.2.3 as the bad version and 1.2.2 as the one before:

1. Stop it from spreading, and let no night release the same fault again:

   ```bash
   gh release edit v1.2.3 --prerelease
   gh release edit v1.2.2 --latest
   gh variable set RELEASE_HOLD --body "1.2.3 is bad"
   ```

   The commands for Linux in `docs/INSTALL.md` take the latest release, so they get the old one again.
2. Start the workflow of [the tap](#the-tap) by hand, so that new installations with Homebrew get the old one too.
3. Repair it or revert it on `main`, with a file in `changelog.d/`, and push. If you revert, keep the files in `crates/pefleet/tests/promised/` that the bad version brought, and what they promise: they are out, and CI fails without them. Then release that:

   ```bash
   gh variable delete RELEASE_HOLD
   gh workflow run daily.yml -f rehearse=false -f again=true
   ```

   If people have to do something after the update, `-f read=true` too. Expect 20 minutes to an hour, and start the workflow of the tap again after it.

### Real runs at night

`tests/nightly-real-run.sh` fetches `main` of GitHub into a clone of its own, `~/pefleet-nightly`, builds it there, and calls `tests/real-run.sh` for tmux, or for the terminals that are its arguments. Your checkout, your queue and your daemon are not touched. The answer becomes a status of the commit on GitHub, `real-run/tmux`:

| Answer | Status | What it means for a release |
|---|---|---|
| YES | `success`, with the row for `docs/TERMINALS.md` as its text | The release puts the row into the table, with its own number |
| NO, and NO again five minutes later | `failure` | No release of this commit begins after that |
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
crates/pefleet-extensions/   the shipped extensions in Rust, as one program that the others do not know
clippy.toml                  what only the engine may call. The kernel has one of its own, which replaces this one
spec/                        the rules as data, for any implementation
extensions/                  checks, watchers and conditions for gates that come with pefleet. Each has a small file
                             that calls extensions/start, which finds their program
pipelines/, prompts/         pipelines and their requests
claude-plugin/               the skills shared by Claude Code and Codex CLI. One of them has scripts, with their tests in tests/parts/feedback.rs
.claude-plugin/              the Claude Code marketplace
.agents/plugins/             the Codex marketplace for the same package
docs/PATTERN.md              the design and its reasons
docs/STABILITY.md            what people can rely on until 2.0
docs/ARCHITECTURE.md         the layers of the program, and where something new goes
docs/                        the other pages are for users. The table in README.md says what is where
CONTRIBUTING.md              how to report a problem, how to build and test, and what a change needs
CODE_OF_CONDUCT.md           how to treat each other and report abuse
SECURITY.md                  how to report a vulnerability, and what counts as one
CLAUDE.md                    what an agent has to know before it changes pefleet. AGENTS.md is a link to it
CHANGELOG.md                 what is new in each version
changelog.d/                 what is new since the last one, one file per change
examples/extensions/         some shipped extensions in shell, for people who write their own. The tests of the shipped ones in
                             Rust run these too, and want the same answers
examples/queue.sample.json   a sample queue for a made-up project
examples/verdict-adapter.sh  a sample adapter for a made-up review tool
examples/crit-story.md       a rule that lets the worker write a story for crit, which extensions/review/crit shows
examples/review-pr/          the files for reviewing a pull request of somebody else, as docs/EXAMPLES.md describes it
deny.toml                    what cargo-deny accepts of the dependencies
packaging/                   the steps of the daily release, the Homebrew formula, and the package for Ubuntu and Debian.
                             tap-update.yml is the workflow with which the tap fetches a new version.
                             promised.sh compares crates/pefleet/tests/promised/ with the newest one
tests/cargo.sh               runs the tests in Rust, several programs side by side
tests/real-run.sh            one tiny goal with the real terminal and agent, for a maintainer. Only this and the next have no stand-ins
tests/nightly-real-run.sh    the same for what is on GitHub, which hears the answer. packaging/ has a template to start it at night
tests/fake-herdr             stand-in for the herdr CLI and the agent
tests/fake-rex               stand-in for the rex CLI
tests/fake-tmux              stand-in for tmux
tests/fake-orca              stand-in for the orca CLI and the shells in its terminals
tests/fake-claude            stand-in for Claude Code, as a person starts it and as pefleet asks it about workers in tmux and Orca
tests/fake-gh                stand-in for the GitHub CLI
tests/fake-cards             stand-in for `pefleet card`, as the shipped extensions call it
tests/fake-crit              stand-in for crit, the review tool of extensions/review/crit
tests/fake-ps                stand-in for ps
tests/fake-clock.c           the clocks of a machine that has slept, as a library that a test puts before that of the system
tests/fake-stty              stand-in for stty
tests/fake-on-stage          starts one of these for a test that cannot tell it where its state is
tests/fake-notify            stand-in for the notification program
tests/not-the-real-one       comes first in the PATH of the tests as herdr, rex, tmux, orca and claude, through the links in
                             tests/not-real, and fails the test that calls it
```

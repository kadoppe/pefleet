# <picture><source media="(prefers-color-scheme: dark)" srcset="docs/logo-dark.svg"><source media="(prefers-color-scheme: light)" srcset="docs/logo.svg"><img src="docs/logo.svg" width="36" height="39" alt="Logo: three lanes side by side whose tops sweep up like flames, the middle one orange"></picture> pefleet

pefleet runs several coding agents in parallel from a queue of goals. You write down the work, and pefleet gives each goal its own git worktree and branch, starts an agent for it in a terminal you can watch, checks the result, and moves on to the next goal.

Use it when you have more work than you want to hand out one prompt at a time, and you want agents to stop and wait for you at the points you choose.

- **Work can build on other work.** A goal can wait for another one, or only until that one reaches a certain step, and start from its branch before you have merged it. Goals that name the same resource do not run at the same time.
- **Agents do not grade themselves.** A goal is done when the agent has declared it, the files you named exist, and everything is committed.
- **You decide where to look.** A goal can have steps, with gates between them where it waits for your approval. If you want, a gate [opens by itself](#gates-that-open-by-themselves) when conditions of your choice are met.
- **Trouble comes to you.** When a goal times out, stalls or needs an answer, pefleet parks it and sends a notification.
- **The control is plain code.** pefleet never calls an LLM itself. Locks, timeouts and completion checks are deterministic.

pefleet itself never pushes or opens pull requests. It moves a branch of yours only if you choose a pipeline that [lands on the trunk](#landing-on-the-trunk), and only after your approval, or that of [conditions that you have put into the pipeline](#gates-that-open-by-themselves). It tells the agents not to push either, except in steps that you mark with `push`.

[docs/PATTERN.md](docs/PATTERN.md) explains the design and the reasons behind it.

> **Status:** a personal project, published as a small reference implementation. There is no promise of support. It depends on details of Herdr, Rex, tmux and Claude Code that can change and break it. See [What has been tested](#what-has-been-tested).

## Before you run it

**Agents run with whatever permissions you configure.** pefleet adds no sandbox. A worktree keeps goals out of each other's files, but it does not restrict what an agent can do on your machine.

**pefleet never answers a permission dialog.** When an agent asks for an approval, a folder trust confirmation or an answer, pefleet parks the goal and leaves the dialog to you. Work that should run unattended has to be allowed in the agent's own settings beforehand.

## Requirements

You need one of these three terminals. The workers run in it.

| Terminal | What must hold |
|---|---|
| [Herdr](https://herdr.dev) (default) | Herdr is running. Start pefleet inside one of its panes. It should also work from any other terminal, but that has never been tried, and [a named session](#the-daemon) has to be set there |
| [Rex](https://www.superlogical.com/rex) | The `rex` CLI works. You can run pefleet from any terminal |
| [tmux](https://github.com/tmux/tmux) | Version 3.2 or later, and Claude Code 2.1.335 or later as the agent. You can run pefleet from any terminal |

You also need:

- [Claude Code](https://claude.com/claude-code). Other agents may work, but none has been tried. See [Terminals and agents](#terminals-and-agents).
- git, and bash 3.2 or later. The bash that comes with macOS is enough. Workers on Herdr also need `ps` and `stty`, which only very small Linux systems lack.
- jq 1.6 or later and the [GitHub CLI](https://cli.github.com/), logged in, for the [pipelines, checks and watchers that come with pefleet](#shipped-pipelines-and-checks). You need neither if you use only your own. The GitHub CLI 2.4 of Ubuntu 22.04 is too old for `github/pr`, which both `-pr` pipelines use, so [install a current one](https://github.com/cli/cli/blob/trunk/docs/install_linux.md) there. The two pipelines that land on the trunk do not use the GitHub CLI.
- git 2.38 or later, if you use these two. Ubuntu 22.04 has 2.34, so install a newer one there if you need them. bash, jq and tmux are new enough there, and all four are in Ubuntu 24.04 and Debian 13.
- macOS. The tests also pass on Linux, but pefleet has not been used there with a real terminal and agent.

Versions tried: herdr 0.9.5, Rex 1.0.1, tmux 3.8a, Claude Code 2.1.346.

[`pefleet doctor`](#check-or-doctor) says whether the terminal, the agent and git are there, and jq and the GitHub CLI if a goal needs them. It prints versions, but compares only that of tmux. Whether your Claude Code is new enough for tmux shows when a goal starts.

## Install

Each release has an archive for Macs with Apple silicon, and for Linux on arm64 and x86_64. 0.6.0 was the last version with one for Intel Macs. On an Intel Mac, you can build pefleet from source as shown below, but nobody tests it there.

With Homebrew, on Apple silicon and Linux. This brings jq if your system has none.

```bash
brew install kadoppe/tap/pefleet
```

On Ubuntu 22.04 and 24.04 and on Debian 13, with the package of a release, for arm64 and amd64. Download `pefleet_<version>_<arch>.deb` from the [releases](https://github.com/kadoppe/pefleet/releases). `dpkg --print-architecture` says which one is yours.

```bash
sudo apt install ./pefleet_<version>_<arch>.deb
```

This brings git, and jq too unless you have switched off recommended packages. tmux and the GitHub CLI are only suggested, so install them yourself if you use them. There is no apt repository, so **this package does not update itself**, and `apt upgrade` never finds a new version. `sudo apt remove pefleet` removes everything but your queues. Run `pefleet stop` for each queue first, because a daemon that runs goes on without it.

Or download the archive for your system from the [releases](https://github.com/kadoppe/pefleet/releases), unpack it, and link `pefleet` into a directory in your `PATH`. Leave the executable next to the directories that come with it. macOS blocks an archive that a browser has downloaded, because pefleet is not notarized. Get it with `curl -LO` or `gh release download` instead.

Or build it from source, with Rust 1.88 or later. Here too, the executable has to stay where it is, because it finds its files from there:

```bash
git clone https://github.com/kadoppe/pefleet.git
cd pefleet
cargo build --release
ln -s "$PWD/target/release/pefleet" /usr/local/bin/pefleet    # or another directory in your PATH
```

`pefleet --version` prints the version. [CHANGELOG.md](CHANGELOG.md) says what is new, and how to change over from `pefleet.sh`, the bash script that pefleet was before.

### Updating

With Homebrew, `brew upgrade pefleet`. On Ubuntu and Debian, install the package of the new version in the same way as the first one.

A daemon that runs during an update goes on with the old version and its files. To change to the new one, run `pefleet stop` and then `pefleet start`. Workers and the queue stay as they are. If `start` says `already running`, the old daemon is still finishing something, such as a prompt that it is sending. Try again a little later. Do not stop it while a goal is being launched, if you can wait: [that goal can end up parked](#when-a-goal-waits-for-a-person) at the next start.

The same goes for the prompts, pipelines, checks and watchers that come with pefleet: the daemon copies them when it starts, so an edit of the originals does not reach it. An update can also replace the originals. Put files of your own into `prompts/`, `pipelines/` and `extensions/` in `$PEFLEET_HOME`, which is [`.pefleet` in the main checkout](#where-the-state-is) by default. They win over the shipped ones of the same name, and a change to them needs no restart. To start from a shipped file, look in `$(brew --prefix pefleet)/libexec`, in `/usr/lib/pefleet` if you have installed the package for Ubuntu and Debian, or next to the executable.

## Quick start

This makes a throwaway repository and queues one small goal. The settings file it writes lets Claude Code edit files and commit in that repository without asking. Run all of it inside a Herdr pane, or in any terminal if you use Rex.

```bash
mkdir pefleet-demo && cd pefleet-demo && git init

mkdir .claude
echo '{"permissions": {"allow": ["Edit", "Write", "Bash(git add:*)", "Bash(git commit:*)"]}}' > .claude/settings.json
echo '.pefleet/' > .gitignore
git add -A && git commit -m "Initial commit"

pefleet init
```

If git asks who you are, tell it with `git config --global user.name "Your Name"` and the same with `user.email`, and commit again. The worker needs this too.

If you use Rex or tmux, say so in the settings file:

```bash
echo 'PEFLEET_BACKEND=rex' >> .pefleet/pefleet.conf    # or tmux
```

Add a goal, and see whether anything is missing for it:

```bash
pefleet add hello "Write a short greeting in hello.txt and commit it" --artifact hello.txt
pefleet doctor
```

`doctor` changes nothing. Repair what it lists under "Stops every goal" and "Stops only some goals", and run it again until the last line is `Nothing found that would stop a goal.` It cannot see whether Claude Code is logged in and trusts the new folder. So run `claude` once in this directory, answer what it asks, and leave it again.

Start the daemon. It works in the background and exits when every goal is done.

```bash
pefleet start
```

From anywhere in the repository, see how it is going:

```bash
pefleet list
```

If Claude Code asks something after all, such as whether you trust the folder, the goal is parked. Answer the dialog in the worker's terminal, which is the Herdr workspace or the Rex session `pefleet:hello`, and resume the goal:

```bash
pefleet continue hello
```

When the goal is done, look at the result and remove the worktree:

```bash
git show pefleet/hello
pefleet clean
```

For real work, give a goal a [pipeline](#shipped-pipelines-and-checks). `quick-trunk` implements it, runs all tests, waits for your approval and puts the result on your branch. `quick-pr` ends in a pull request instead:

```bash
pefleet add greeting "Greet people by their name" --pipeline quick-trunk
```

Its worker needs more permissions than the settings above give, such as running the tests and `git merge`, and writing to `.pefleet/goals`.

In a repository of your own, you need only `pefleet init`, `.pefleet/` in `.gitignore`, and `pefleet doctor` before the first `start`. Commit your `.claude/settings.json` if your permissions are there: a worktree has only what is committed.

The state lives in `.pefleet` at the top of the main checkout. You can run every command from any directory of the repository, also from a subdirectory or another worktree. See [Where the state is](#where-the-state-is).

## Talking to an agent about the queue

You can let an agent add goals, report how they are going, and ask you for decisions. Start a session of Claude Code for that in the terminal you are in, from anywhere in the repository:

```bash
pefleet orchestrate
```

- **It has a name that you can find:** `pefleet: ` and the directory of the project, such as `pefleet: my-project`. It is in the list of sessions, and in Herdr and Rex the tab gets it too. `PEFLEET_ORCHESTRATE_NAME` sets another one. The tab keeps the name after the session has ended.
- **There is one for each queue.** If a session with this name is running, pefleet says where and starts nothing. If one has ended, it goes on. For an empty conversation, type `/clear` in the session. It keeps the name.
- **Anything else you type goes to Claude Code,** for example `pefleet orchestrate --model opus "How is it going?"`. The settings for the workers, such as `PEFLEET_AGENT_ARGS`, do not count here. For another name, use the setting and not `--name`, because pefleet looks for the one of the setting. An `--append-system-prompt` of your own takes the place of what pefleet tells the agent.
- **It starts in the main checkout,** or in the current directory if you have set `PEFLEET_HOME` or are outside of a repository. It knows where the queue is and that `pefleet help` lists the commands. What it may do without asking is up to your settings for Claude Code.

If a conversation cannot be resumed, begin another one: `pefleet orchestrate --session-id "$(uuidgen)"`. pefleet does not resume anything when you choose a conversation yourself, with this option or with `--resume` or `--continue`.

A session that is running already can get the name by hand. Type `/rename pefleet: my-project` in it, and one of these for the tab. The `!` runs them inside the session:

```text
! herdr tab rename "$HERDR_TAB_ID" "pefleet: my-project"
! rex window rename "pefleet: my-project"
```

From then on, `pefleet orchestrate` finds it while it is running, and also afterwards if it was started in the main checkout. Tell the agent about `pefleet help` yourself.

### What an agent may change

pefleet cannot tell an agent from a person, so this is an agreement and not a lock.

**An agent may [change the goals](#changing-a-goal-in-the-queue) that it has added itself. For all others, it asks you first.**

- A dependency is there for a reason that is not in the queue. Adding one costs time, and can change what the branch starts from. Taking one away can let a goal start without the work that it needs, so an agent should say what it was for before it uses `--not-after`.
- `--first` and `--ahead-of` take the turn of somebody else's goal. An agent uses them, also with `add`, only if you have said what comes first.
- `--pipeline` can drop a check that somebody relies on, such as a run of the tests. An agent uses it only after you have changed the pipeline or said so.
- It reads the answer of the command, and tells you which goals have been passed or wait longer.
- Workers do not change the queue, unless their goal says so.

If you want to be asked each time, have the settings of your agent ask for `pefleet change`. `pefleet.log` has every change.

### Skills for Claude Code

This repository has a plugin for Claude Code with two skills. They tell the agent you talk to how to work with pefleet:

| Skill | You say, for example | What the agent does |
|---|---|---|
| `/pefleet:add-goals` | "Let pefleet add full-text search, and fix the two open bugs in the import" | Looks whether the work fits earlier decisions and is still needed, cuts it into goals, shows them to you, and adds them |
| `/pefleet:operate` | "Take over the queue. What do you need from me?" | Finds out how the goals are doing, waits for events, looks at results at gates, deals with parked goals, and reports |

```bash
claude plugin install pefleet --marketplace https://github.com/kadoppe/pefleet.git
```

Restart Claude Code after that. A version older than 2.1.292 needs two commands: `claude plugin marketplace add https://github.com/kadoppe/pefleet.git` and `claude plugin install pefleet@pefleet`. The skills need pefleet 0.5.0 or later.

- The agent uses them when they fit what you say. You can also type their names. They work in every session, also in one that you did not start with `orchestrate`.
- **Approving stays your decision,** unless you tell the agent what it may approve. But it deals with parked goals by itself where no decision of yours is needed: it answers a worker from the text of the goal, lets it go on, sends it back to repair a mistake, or accepts a step that was finished late. It also sends back a design that only plans too much checking. It tells you about all of this. These are instructions to an agent and no lock: what it can do is up to your settings for Claude Code.
- Claude Code does not update the plugin by itself. To get the latest version, run `claude plugin marketplace update pefleet` and `claude plugin update pefleet@pefleet`, and restart it.

## How it works

A **goal** is a piece of work with a prompt. The [**daemon**](#the-daemon) (`start`) repeats a **round** every 20 seconds. In each round it:

1. applies gate verdicts that arrived from outside,
2. checks the errands and the running goals: finished, waiting for an answer, timed out or stalled,
3. checks whether parked goals have met their completion conditions since,
4. runs the checks of goals and errands whose other conditions are met. See [Checks](#checks),
5. asks the conditions of gates that goals have just reached. See [Gates that open by themselves](#gates-that-open-by-themselves),
6. starts or resumes goals whose dependencies are met and whose resources are free, up to `PEFLEET_MAX_PARALLEL` at a time, and some beyond that. See [Who goes first](#who-goes-first),
7. runs the watchers of goals that wait, when it is time. See [Watching goals that wait](#watching-goals-that-wait).

To start a goal, pefleet creates its worktree, opens a **place** for it in the terminal (a Herdr workspace, or a session of Rex or tmux), starts the agent there and sends the prompt. The agent in that place is the **worker** of the goal. pefleet confirms from a change in the worker's status that the prompt arrived. If it sees no change after two attempts, it parks the goal. In tmux, Claude Code itself reports the prompt, and there is only one attempt.

### When a goal is complete

All of these must hold:

- The worker wrote the **declaration**, a line in an agreed format. It contains a **token** that changes with every request, so an old declaration does not count.
- The **artifacts** exist. These are the files you listed with `--artifact` or `done_when.artifacts`.
- The worktree is on the goal's branch and has no uncommitted changes.
- The **checks** of the step pass, if it has any. See [Checks](#checks).

If a worker declares completion too early, pefleet tells it once what is missing. The next time, the goal is parked.

### Goal status

| Status | Meaning |
|---|---|
| `pending` | Not started |
| `launching` | Being started, or being given a step |
| `running` | The worker is on it, or its result is being checked |
| `waiting` | Under way, and will resume when it is its turn and a slot and its resources are free |
| `gate` | Stopped at a gate, waiting for a person, or for a moment while its conditions are asked |
| `park` | Stopped because pefleet cannot go on by itself, waiting for a person |
| `done` | Complete |

`list` shows the status, the current step, how long the worker has been silent, and what the goal waits for:

```text
ID           STATUS   STEP        QUIET  WAITING-ON               NOTE
tags-schema  running  -           12s    -                        -
tags-api     pending  -           -      after:tags-schema        -
search       running  1/4 design  2m05s  -                        -
search-docs  pending  -           -      after:search@acceptance  -
```

WAITING-ON can show:

| Shown | Meaning |
|---|---|
| `after:ID`, `after:ID@STEP` | This goal or step has to come first |
| `res:NAME` | Another goal has this resource. If it has [several places](#several-places), all of them are taken |
| `turn:ID` | The resource is free, but this goal needs it and is ahead in line. If the resource has several places, goals ahead need all that are free, and this is the first of them. See [Who goes first](#who-goes-first) |
| `check` | A [check](#checks) of the goal itself has not ended yet |
| `slot` | Only a slot is missing |
| `(ready)` | The next round starts it, unless something changes before that |

For a goal at a gate, NOTE says how long ago it got there: `waiting for review for 3h12m`. This includes [errands](#watching-goals-that-wait). If the gate has [conditions](#gates-that-open-by-themselves), it also says that they are being asked, or why they leave the gate to you. After an opening without you, it names the gate and the conditions.

### Where the time goes

`times` shows how long each goal has spent working and waiting. With an ID, it shows the steps of that goal:

```text
$ pefleet times
GOAL    WORKING  WAITING  PARKED  GATE   ERRANDS  NOTE
search  1h48m    5m12s    -       3h12m  6m40s    now at impl: working
tags    22m05s   -        41m10s  -      -        now at main: parked; incomplete, recorded since 2026-12-13 14:02:10
export  -        -        -       -      -        not started

$ pefleet times search
STEP           VISITS  WORKING  WAITING  PARKED  GATE   ERRANDS  NOTE
design         2       43m10s   5m12s    -       -      -        -
design-review  2       -        -        -       3h12m  6m40s    -
impl           1       1h05m    -        -       -      -        now: working
total          -       1h48m    5m12s    -       3h12m  6m40s    -
```

| Column | Meaning |
|---|---|
| VISITS | How often the goal came to the step. After a rejection, the time of the new visit is added to that of the earlier ones |
| WORKING | The worker had the step. This includes the launch, the setup and the checks |
| WAITING | The goal waited for a slot or a resource before a step |
| PARKED, GATE | It waited for a person |
| ERRANDS | The worker was on an [errand](#watching-goals-that-wait). This time is not part of GATE. An errand of a done goal counts for the last gate it passed |

- Time passes by the clock, also while no daemon is running. The end of a step counts from the round that notices it, and a parked goal counts as parked even if its worker goes on.
- The time before the first start does not count, nor does the time after `reset` until the next start. What was recorded before a `reset` stays. `continue` has the same effect as `reset` if the goal is at its first step and its worker is gone.
- A goal without steps has one step called `main`.
- pefleet does not guess. `incomplete` means that a part of the time is missing: the goal was under way before pefleet recorded times, it was taken over with `adopt`, or an older pefleet or an edit of `queue.json` has moved it since. Setting the clock back can have the same effect. `not recorded` means that nothing is known.

For other programs, `times --json` and `times <id> --json` print one JSON object per line and goal, always with the steps. This one is shortened to its first step:

```json
{"goal":"search","status":"running","as_of":1797163900,"since":1797150000,"complete":true,"now":{"step":"impl","state":"working","since":1797160000},"steps":[{"step":"design","visits":2,"working":2590,"starting":45,"waiting":312,"parked":0,"gate":0,"errand":0}]}
```

| Key | Meaning |
|---|---|
| `goal`, `status` | The ID, and the [status](#goal-status) |
| `as_of` | The time at which the numbers are right, in seconds since 1970 like all times here |
| `since` | When the record begins. `null` if nothing was recorded, or nothing is known |
| `complete` | `false` if a part of the time is missing. The numbers are then what is known, and the real ones can be higher |
| `now` | What is being counted: `step`, `state` (`starting`, `working`, `waiting`, `parked`, `gate` or `errand`) and `since`, from when it is being counted, which is `null` if unknown. `now` itself is `null` if nothing is being counted, because the goal has not started or is done |
| `steps` | The steps that the goal has come to, in its order. All durations are in seconds and include the time up to `as_of` |
| `step`, `visits` | The name of the step, and how often the goal came to it |
| `working` | As WORKING above |
| `starting` | The part of `working` before the request had arrived, with the setup |
| `waiting`, `parked`, `gate`, `errand` | As the columns above |

`working`, `waiting`, `parked`, `gate` and `errand` add up to all the time that was recorded. These keys keep their meaning. Later versions can add keys, and values of `state`, so ignore what you do not know. Read this and not `times` in `queue.json`, whose form can change.

`.pefleet/history.jsonl` keeps the past itself: a line whenever a goal comes to another step or state, a check asks for a fix, or a daemon starts or ends. It also knows goals that you have removed. [`pefleet state`](#the-whole-queue-for-other-programs) shows it. Later versions can add keys and events. There are no prompts or other texts in it. pefleet never shortens it. With about 300 moves a day, it grows by about 25 MB a year. You can delete it at any time, and lose only the past.

### The queue on the whole screen

`pefleet top --from FILE` shows how a queue is: who works on what, what needs you, who waits for whom, and how it came to that. It only looks and changes nothing. So far, it can only show a file with the state of a queue, as [`pefleet state`](#the-whole-queue-for-other-programs) prints it. [`crates/pefleet/tests/texts/top.json`](crates/pefleet/tests/texts/top.json) is an example.

- **The graph at the top** shows how many records the workers wrote, with the newest on the right. The height of a column is their number in the minute before it, and the number at the top left is the end of the scale. An orange `▴` below it is a goal that got done at that time.
- **LINE** has a column for each step and a mark for each goal. `BOTTLENECK` names a resource that most of the waiting goals wait for.
- **TRACE** has a line for each goal, up to the last 3 hours. For longer spans, **FLOW** shows how many goals were in which state. A dotted line means that nothing is known about this time.

| Key | What it does |
|---|---|
| `t`, `T` | Show a longer or a shorter time: 1, 3, 12 or 24 hours, or 7 days |
| `m` | Stop what moves only for decoration, or start it again. `--still` begins without it |
| Ctrl-L | Draw everything again |
| `q`, Ctrl-C | Quit |

`top` reads the file again each second. All of it is how things were when the state was written down. If that was more than 15 seconds ago, the first line says when. The terminal needs at least 110 columns and 38 lines. If `COLORTERM` is `truecolor` or `24bit`, it gets exact colors, otherwise the nearest of 256.

### The whole queue for other programs

`pefleet state` prints one JSON object on one line, for programs that show the queue:

```console
$ pefleet state | jq -c '.goals[] | {goal, status, waits_for}'
{"goal":"search","status":"running","waits_for":[]}
{"goal":"filter","status":"pending","waits_for":[{"kind":"resource","resource":"db","goals":["search"],"step":null}]}
```

- It changes nothing, takes no lock and asks no terminal, so you can call it every few seconds. But it reads the whole history and the transcripts of the workers that are at work, which takes longer if they are long.
- `--span` is how far back `trace` goes: `30m`, `3h` or `7d`. The default is `3h`.
- **`--work` adds what the workers use their tools for.** These texts can contain secrets, for example in a command. Without it, they are `null`. No prompts and no feedback are in there in any case. But as in `list`, there are the reasons for which goals are parked and the notes of watchers. Such a reason can quote a worker that asked for a decision, or the output of a command that failed. So do not publish the object without a look.
- If the queue cannot be read, `queue.problem` says why, `goals` is empty, and the exit code is 1. The message is also on the standard error.

All times are in seconds since 1970, and durations in seconds.

| Key | Meaning |
|---|---|
| `as_of` | The time at which all of this is right |
| `queue` | `name` of the project, `home` (the directory with the state) and `problem` |
| `daemon` | `pid`, `version` and `since` of the daemon, or `null` if none runs. The last two are `null` if the history does not know it |
| `slots` | `limit` is the `PEFLEET_MAX_PARALLEL` that the daemon goes by, or that of the settings if that is not known. `taken` can be higher, because of steps with `past_limit` and [urgent goals](#who-goes-first). It is `null` if the queue cannot be read |
| `resources` | Each resource with its `name` and the goals in `held_by`, which is empty if nobody has it. With several [places](#several-places), it can be free although somebody is in there |
| `order` | The goals that wait for their turn, the next one first. See [Who goes first](#who-goes-first). Goals that need something that only a person can free are not in it |
| `bottleneck` | What most goals in line wait for in the end, or `null`. See below |
| `goals` | The goals, see below |
| `pulse` | How busy the workers are: `counts` has the number of records that they wrote in each part of the last hour. A part has `every` seconds |
| `quiet_from` | After so many seconds of silence, a worker is worth a look. It is half of `PEFLEET_STALL_SECS`, and `null` if that is 0 |
| `history_since` | When the [history](#where-the-time-goes) begins, or `null` |
| `span` | How many seconds `trace` goes back |
| `trace` | Where goals were, also removed ones: `goal`, `step` with its `index` from 0, `of` how many, whether it is a `gate`, its `resources`, `state` as `now` in `times`, `from` and `to`, which is `null` for the present |
| `done` | `goal` and `at` for everything that got done within `span`, and at least within the last 24 hours |
| `wire` | The last 100 events, oldest first: `at`, `goal`, `event`, `step`, `tool` and `text`. `event` is `tool` for a call by a worker in the last hour. For a goal that moves, it is `start`, `wait` (for its turn), `arrive` (at a gate), `park`, `errand`, `return` (from an errand), `approve` (also by the conditions of a gate), `reject`, `continue`, `accept`, `done`, `reset` or `remove`. `fix` is a check that asks for one |

A goal has these keys:

| Key | Meaning |
|---|---|
| `goal`, `status`, `step` | The ID, the [status](#goal-status) and the name of the current step |
| `steps` | All steps, with `name`, `gate` and `resources` |
| `since` | Since when the goal has been in its present state, or `null` if that is not known or it is not under way |
| `done_at` | When it got done |
| `needs_person` | What only a person can do, or `null`, as while the [conditions](#gates-that-open-by-themselves) of a gate are being asked. `why` is `gate`, `park`, `ready` (a parked goal that meets its conditions by now), `watch` (a watcher found something at a done goal) or `check` (a check whose answer nobody needs any more does not end, and keeps its resources). `since` can be `null`. `text` is what there is to know, `gate` the name of the gate, and `commit` the one that the goal had when it got there |
| `waits_for` | What a goal waits for that has not started or waits for its turn. `kind` is `after` (the goal in `goals` has to be done, or to come to `step`), `resource` (the `goals` hold it, and with several places one of them is enough), `turn` (it is free, but the one in `goals` goes first), `slot` or `check` (a check of the goal itself has to end). Empty if the next round starts the goal |
| `holds` | The resources that it holds |
| `holds_up` | The goals that cannot go on before this one does, also because of others in between. If it shares a resource with several places, another holder can let go of it first |
| `quiet`, `record_at` | How long the worker has been silent, as QUIET in `list`, and when it wrote its last record. `null` if it is not at work |
| `doing` | What the worker is doing, or `null` if it is not at work: the call of a tool that has not ended, with `open` as `true`, or else the last one since the request: `tool`, `at`, `open` and `text` |
| `busy_with` | `check` while a check runs for the goal, `errand` while its worker is on one, otherwise `null` |
| `activity` | The number of records that the worker wrote in each of the last 60 minutes, or `null` if it is not at work |
| `times` | The keys `since`, `complete`, `now` and `steps` of [`times --json`](#where-the-time-goes) |
| `branch`, `worktree`, `target` | Where the work is and where it goes |
| `worker` | `name` and `terminal` of the worker, whether or not it still runs. `null` if there has been none or the goal is done. `look` is always `null` in this version |
| `commands`, `diff` | Always `[]` and `null` in this version |

There is a `bottleneck` if at least three goals wait for the same in the end, these are more than half of those in line, and three of them have waited for five minutes. For this, pefleet goes from each goal to the one that holds what it needs, and on to what that one waits for. `kind` is `resource` (a goal at work has the one in `name`), `person` (the goal in `name` needs one) or `slot`. `goals` are those that wait, and `since` is when the third of them began to. Goals that come after others do not count, because that is how you planned it.

These keys keep their meaning, and all of them are always there, also if there is nothing to say. Later versions can add keys, and values of `kind`, `why`, `state`, `event` and `busy_with`, so ignore what you do not know. The wording of texts and the order of `goals` can change.

### Tokens

Programs control the work, and they use no tokens. With `--tokens`, `times` shows what the agents have used, next to the time of their work:

```text
$ pefleet times --tokens
GOAL    WORKING  ERRANDS  INPUT  CACHE-WRITE  CACHE-READ  OUTPUT  NOTE
search  1h48m    6m40s    430k   398k         6.4M        98.6k   now at impl: working; model-a, model-b
tags    22m05s   -        ?      ?            ?           ?       now at main: parked; tokens unknown
export  -        -        -      -            -           -       not started

$ pefleet times search --tokens
STEP           WORKING  ERRANDS  INPUT  CACHE-WRITE  CACHE-READ  OUTPUT  NOTE
design         43m10s   -        310k   150k         2.0M        61.5k   model-a, model-b
design-review  -        6m40s    12     18.0k        310k        4.1k    model-a
impl           1h05m    -        120k   230k         4.1M        33.0k   now: working; model-a, model-b
total          1h48m    6m40s    430k   398k         6.4M        98.6k   models added up, see --json
```

INPUT is new input, CACHE-WRITE is input that was written to the cache, and CACHE-READ is input that came from it. The kinds are never added up, because their prices differ a lot. So do the prices of models. A row adds up the models in NOTE, and `--json` has them apart.

**The numbers are a lower bound.** In a comparison on 2026-12-13, up to 19% of the output and 8% of the cache reads of the main model were missing, most in sessions that had been compacted, and a part of that is unexplained. They come from the transcript of Claude Code and count each answer in it, also those of subagents and of other models that were asked for advice. Not counted are, as far as known:

- what Claude Code does for itself and does not record, such as titles, summaries while you are away, and parts of the compaction of long sessions
- agents that the worker, a check or a watcher starts as a program of its own
- a new session that somebody starts in the place of the worker
- what a worker goes on doing after its goal is done, for example because you used `done` while it was busy

What belongs to which step:

- A step has everything from its request until the next request in the same session, also if the goal was parked or somebody talked to the worker at a gate. When the goal comes to the step again, this is added.
- A request that a watcher asks for belongs to the gate, like the time of the [errand](#watching-goals-that-wait).
- If the worker was replaced, the sessions of both count.

pefleet does not guess here either:

- `?` means unknown: the transcript is gone, cannot be read or is not understood, `PEFLEET_TRANSCRIPT` is `0`, or the agent is not Claude Code. A sum with an unknown part is unknown too.
- `tokens incomplete` means that requests are missing, for the same reasons as with the times. The numbers are those of the other requests. If it cannot be told what the request before a missing one has used, that is unknown. `tokens not recorded` means that there are none to show.

pefleet stores the numbers in the first round after a goal is done. They stay when Claude Code deletes the transcript, which it does after some weeks, and after `clean`. What is unknown then stays unknown. Until then, `times --tokens` reads the transcripts each time. `list`, and `times` without `--tokens`, do not count anything.

With `--json`, each object has `tokens_complete` in addition, and each step has `tokens`, here shortened:

```json
{"goal":"search","tokens_complete":true,"steps":[{"step":"design","tokens":{"model-a":{"input":40,"cache_write":150000,"cache_read":2000000,"output":31500},"model-b":{"input":310000,"cache_write":0,"cache_read":0,"output":30000}}}]}
```

| Key | Meaning |
|---|---|
| `tokens_complete` | `false` if requests are missing. The numbers are then those of the other requests |
| `tokens` | The tokens by model. `{}` if there was no request, or none is recorded and `tokens_complete` is `false`. `null` if they are unknown |
| `input`, `cache_write`, `cache_read`, `output` | As the columns above |

## Dependencies and resources

```bash
pefleet add tags-schema "Write a migration that adds a tags table" \
  --resources db-schema --artifact notes/tags-schema.md
pefleet add tags-api "Implement the API for tags" --after tags-schema
```

**`after`** lists what must happen first. It has two forms:

| Form | Met when |
|---|---|
| `"<id>"` | That goal is done |
| `"<id>@<step>"` | That goal has reached that step, so every step before it is complete |

**`resources`** are names you make up, such as `db-schema`. Two goals that declare the same name never run at the same time, unless you give the resource [several places](#several-places).

### Starting at a reached step

With `--after search@acceptance`, a goal starts as soon as `search` arrives at its `acceptance` step. It does not wait for the review there. `search` has to be in the queue already.

- The new goal starts from the commit at which the other goal reached that step, even if that goal has moved on. To start from the final result, use the form with only the ID.
- If the other goal is rejected back to an earlier step, goals that have not started wait until it arrives again. Goals that have already started keep running.
- If you mark the other goal as `done` before it reaches the step, or before it reaches it again after a rejection, the new goal starts from the end of the other goal's branch.
- The step must exist and cannot be the first one. `add` refuses other values, and it refuses cycles.

The work you build on may still change. Use this form only where that is acceptable.

### Who goes first

All goals that could go on stand in one line:

1. goals that you have [marked as urgent](#putting-a-goal-first),
2. goals whose next step has [`past_limit`](#steps-and-gates), such as `land` in the shipped pipelines,
3. other goals that are under way,
4. goals that have not started.

Within each group, the order is that of the queue.

**No goal takes a resource that a goal ahead of it needs**, even if that one cannot start yet. So a resource can be idle for a while, but a goal that needs two resources gets its turn. This also holds for a running goal: if its next step needs something that a goal ahead is waiting for, it becomes `waiting` and lets that one pass. What a goal holds already, it keeps.

Some things are outside of this order:

- A goal that waits for something that another goal holds at a gate or parked is not in line. Only you can end that, so nobody keeps clear for it.
- `continue`, errands and a gate with `hold` that gets its resources back take what is free.
- A goal that has reserved its resources keeps them until it resumes, also if a landing or an urgent goal needs them.
- A new goal can be passed by goals that are under way. If you keep adding goals, one that needs a busy resource can wait for long. `list` shows `turn:` then.

### Several places

Some resources bear more than one goal at a time. If your machine can run all tests twice at the same moment, say so in `pefleet.conf`:

```bash
PEFLEET_PLACES="suite=2"    # for several: "suite=2 build=3". All others have one place
```

Then up to two goals hold `suite` at the same time, and the third one waits. A goal takes one place, however often it and its step name the resource.

**This is not for things that exist once**, such as a port, a database or a test account. Two goals with a place each would use the same one, and pefleet does not tell them apart. Use it only if each goal brings its own, or if the resource stands for the load on your machine. Before you set it for tests, run them in two worktrees at the same time.

- The order stays the same. Nobody takes the last place that a goal ahead needs. With `suite=2`, one goal can land while another one is in its step `suite`. Two never land together, because `land` still has one place. While a second one waits to land, it keeps the other place of `suite` free.
- If all places are held at gates, by parked goals or by checks that only you can end, goals that need one are not in line. As long as one place gets free without you, they are.
- **If you lower the number** or remove the setting while more goals than that hold the resource, nobody is interrupted: workers finish the step that they are in. After that, or when you continue a parked goal, a goal goes on with the resource only if fewer goals than the new number are at work with it. Otherwise it waits, and `continue` refuses. Goals without a place get none until fewer goals hold the resource than the new number.
- The setting is about your machine, so it is not part of a pipeline. Restart the daemon after a change. Commands use the new number at once, but the daemon goes on with the old one, so until then `list` can show something else than what happens.
- The request of the step `suite` says that no other goal runs all tests at the same time. With `suite=2`, copy `prompts/suite.md` from where pefleet is installed to `$PEFLEET_HOME/prompts/`, and say there that another goal may, so that no worker stops the tests of another one.

### Putting a goal first

```text
$ pefleet urgent search
search is urgent. It starts as soon as these are done: after:tags-api (not urgent)
```

An urgent goal is ahead of all others in line, with every step until it is done. The command says what the goal waits for, if anything. `list` shows `urgent` under NOTE. `pefleet urgent search --off` takes the mark back.

- **One urgent goal at a time goes beyond `PEFLEET_MAX_PARALLEL`.** You can mark more. While one of them is at work, the others need a free slot, and get the next one. A goal that has gone beyond the limit counts towards it, so no ordinary goal starts until there is room again.
- **Nobody is interrupted.** If another goal has a resource that the urgent one needs, the urgent one gets it next. A goal that has reserved the resource goes on first, and may have to wait for a slot itself.
- **Others keep clear of what an urgent goal needs, also while it waits for a slot.** If you mark a second goal that needs `suite`, approved goals cannot land until it has had its turn, and that can take as long as the first one works. Mark a second goal only if it is worth that.
- **`after` stays in force.** The goals that come first do not become urgent too. If it has to be fast, mark them as well.
- **The mark ends when the goal is done.** It survives `reset`, a gate, a rejection and a park. If you take it back while the goal runs, the goal is not interrupted, and keeps its slot like any other that is under way.
- **This is for you to decide.** No pipeline, check, watcher, verdict or rule of pefleet marks a goal. pefleet cannot tell an agent from a person, though. An agent that looks after the queue must use `urgent` only when its person asks for it, and a worker never. `pefleet.log` says when a goal was marked.

### Changing a goal in the queue

```text
$ pefleet change tidy --after checks-record,step-times
tidy waits for clean-fixes, checks-record, step-times
Waiting for: after:checks-record, after:clean-fixes, after:step-times
Its branch will start from their work, in this order

$ pefleet change slow-test --first
slow-test is now ahead of line, guide (passed 2 times now), search
These go first all the same, because they are further on: line
Waiting for: slot
```

The daemon can go on meanwhile. All options of one call are done together, or none of them.

| Option | What it does | Until when |
|---|---|---|
| `--after a,b@STEP` | The goal waits for these too. For a goal that is in `after` already, the new entry takes the place of the old one: `--after a@review` waits only until `a` is at `review` | It starts |
| `--not-after a,b` | It no longer waits for these | Always. Once the goal has started, this only tidies `queue.json` |
| `--prompt TEXT` | Another prompt. The answer has the old one, because the log does not | It starts |
| `--pipeline NAME` | The steps that it has not begun, from this [pipeline](#shipped-pipelines-and-checks) | It is done, or has begun a step with `past_limit` |
| `--first` | Ahead of all others that are not done | It is done |
| `--ahead-of ID` | Directly ahead of this one, unless it is ahead already | It is done |

`add` has `--first` and `--ahead-of` too.

- **A place counts within a group** of [the order above](#who-goes-first). So `--first` puts a new goal ahead of other new ones, and goals under way still go first. It needs a free slot like any other. [`urgent`](#putting-a-goal-first) is for a goal that cannot wait for that.
- **The order of `after` matters,** because the branch starts from the first one and the others are merged into it. New ones go to the end. The last line says what the branch will start from. Without a dependency, the goal starts without that work.
- **A goal has started** as soon as a round launches it. From then on, its branch is there and its worker has the prompt, so use `reject` or `continue` with a text. One exception: if a goal was parked before it had a directory, for example because the results of two others cannot be merged, it can still be changed. That counts after `continue`.
- **After `rm` of a goal that others wait for,** rounds do not run and nothing can be added. `--not-after` with the ID that is gone repairs it, for one goal after the other.
- **pefleet counts how often a goal was passed** by others that you have put ahead of it. `list` shows `passed 2 times` under NOTE from the second time on, until the goal starts. It changes nothing about the order. Goals that go first because of the order above do not count.

#### Other steps

A goal has its own copy of the steps, so an edit of a pipeline changes nothing for goals in the queue. `change --pipeline` gives them the new steps, one goal at a time:

```text
$ pefleet change search --pipeline quick-trunk
quick-trunk is /home/me/app/.pefleet/pipelines/quick-trunk.json
search: impl, await-review, land (gone: suite)
It waits for a person at 2/3 await-review
```

- **What the goal has begun stays as it is.** After that comes what the pipeline has after the last of these steps. A goal that has not started gets the whole pipeline, and so does one after `reset`. After `continue` without its worker, a goal is `pending` too, but keeps its first step.
- **A step that the goal only waits for has not begun.** If it is gone, the goal arrives at what comes in its place, as here. But it stays if a worker can have done something for it: it was given the step, you have sent the goal back there, or the goal was parked or taken over there.
- **The checks of a step go with it.** Without `suite`, nobody runs all tests.
- **Later steps must not need what a step that is gone would have written.** The request of `land` can name a file of `suite`, for example. pefleet cannot see that, so look at the requests of the pipeline.
- If another goal waits for a step that would go, the change is refused. The answer says what to change first.
- The first line says which file was read. The pipelines that come with pefleet are those of the daemon while it runs, so after an update, restart it first.
- A changed request in `prompts/` needs no command. It is read when the step begins.

### How long resources are held

- A goal's `resources` are held while it runs. A step's `resources` are held only during that step.
- If another goal holds what the next step needs, or needs it too and is ahead in line, the goal becomes `waiting` and releases everything, including its own `resources`. This avoids deadlocks.
- At a gate, everything is released. A gate with `"hold": true` keeps the goal's resources and those of the work step before it.
- A goal can reach a gate with `hold` after it released its resources: when the step before is a gate without `hold`, or when you `accept` it with `PEFLEET_PARK_HOLDS=0`. It gets them back if all of them are free. If another goal has one of them, it stops at the gate without any, and the log, the notification and `list` say so. It does not get them later at that gate, except for an [errand](#watching-goals-that-wait). The next work step waits until what it needs is free.
- A parked goal keeps its resources, unless `PEFLEET_PARK_HOLDS=0`. With that setting, `continue` refuses while another goal has them, and so does `accept` if the step has checks.
- When you approve, reject or accept a goal that still holds resources, it reserves what its next step needs until it resumes. If another goal has part of that, or is ahead in line and needs a part that this goal does not hold yet, it releases everything and waits.
- `done` and `reset` free the resources at once, or at the end of a [check](#checks) that still runs, even if the worker is still busy, and so does `reject` with those that the earlier step does not need. pefleet cannot interrupt the worker, so another goal may then start and use the same resources. The command warns you about that right away, also if the worker is blocked, for example at a dialog. Stop the worker, or let it finish before another goal that needs them starts. There is no warning if the terminal does not answer.

## Steps and gates

A goal can have steps that run in order. A **work step** gives the worker a request, and is checked for completion like a goal. A **gate** stops the goal until a person approves, unless you let it [open by itself](#gates-that-open-by-themselves). The same worker does all the steps.

Put the steps in a JSON file, for example `steps.json`:

```json
[
  { "name": "design", "prompt": "Write a design note in notes/search.md. Do not implement anything yet.",
    "done_when": { "artifacts": ["notes/search.md"] } },
  { "name": "design-review", "type": "gate", "note": "read notes/search.md" },
  { "name": "impl", "prompt": "Implement the design in notes/search.md.", "resources": ["db-schema"] },
  { "name": "acceptance", "type": "gate", "hold": true, "note": "try it out" }
]
```

```bash
pefleet add search "Add full-text search for bookmarks" --steps-file steps.json
pefleet add search-docs "Write docs/search.md about the search" --after search@acceptance
```

| Key | Meaning |
|---|---|
| `name` | Name of the step, unique within the goal. Same format as a goal ID, up to 24 characters |
| `type` | `agent` (a work step, the default) or `gate`. The first step must be a work step |
| `prompt` | The request. A work step needs this or `prompt_file`. The goal's own `prompt` is sent before it |
| `prompt_file` | A file with the request, looked up in `$PEFLEET_HOME/prompts/` and then among those that come with pefleet |
| `done_when.artifacts` | Files that must exist for this step to be complete |
| `resources` | Resources held only during this step |
| `past_limit` | `true` lets the step begin although `PEFLEET_MAX_PARALLEL` goals run already, and before other goals that are not [urgent](#putting-a-goal-first). Only for the last step, and only if it is a work step with `resources` of its own, so that such steps do not all run at once |
| `checks` | Programs that decide whether the step is complete. See [Checks](#checks) |
| `timeout_min` | Timeout of this step in minutes. Defaults to that of the goal |
| `push` | `true` lets the worker push in this step. Without it, the request tells the worker not to |
| `any_branch` | `true` lets the step end on a branch other than that of the goal, for example to split the work. Everything still has to be committed |
| `hold` | For a gate: `true` keeps resources while it waits |
| `note` | For a gate: a short note shown to the person |
| `approve_if` | For a gate: programs that can open it without a person. See [Gates that open by themselves](#gates-that-open-by-themselves) |
| `watch`, `watch_checks` | For a gate: programs that look after the goal while it waits. See [Watching goals that wait](#watching-goals-that-wait) |

`push` changes what the request says. It does not enforce anything: an agent that has the credentials can push in any step.

The paths in `done_when.artifacts` can contain `{{state}}` and `{{id}}`. In a goal with steps, only the artifacts listed on the steps count. `--artifact` applies to goals without steps.

### Prompt files and rules

A prompt file is read when the step starts, so an edit of your own files applies to the next request without restarting the daemon. [Shipped ones](#updating) are read when the daemon starts. It can contain these placeholders:

| Placeholder | Becomes |
|---|---|
| `{{id}}` | The goal ID |
| `{{branch}}` | The branch of the goal |
| `{{base}}` | The commit the branch started from. For a branch that already existed, the commit it shares with the starting point of the goal |
| `{{target}}` | The branch the work is meant for, for example as the base of a pull request: the goal's `base` or `PEFLEET_BASE`, without the name of the remote. With `HEAD`, the branch that is checked out in `cwd` when the worktree is created. Tags and commits are not branches, so the goal has none then |
| `{{state}}` | `$PEFLEET_HOME/goals/<goal ID>`, a directory for files that do not belong in the repository |

Rules are text added to every request. Put those for all steps in `$PEFLEET_HOME/rules/all.md`, and those for one step in `$PEFLEET_HOME/rules/<step name>.md`. They can contain the same placeholders. A project can bring [rules and prompts for everybody](#sharing-with-a-team).

### Checks

A check is a program of yours that looks at the result of a step after the worker has declared completion. If it finds something wrong, its output goes back to the worker.

```json
{ "name": "impl", "prompt": "Implement the design.",
  "checks": ["tests", { "run": "docs/links", "on_fail": "warn" }] }
```

Each name is an executable file in `$PEFLEET_HOME/extensions/`, or one that comes with pefleet. `add`, `adopt` and `check` refuse one that does not exist or is not executable. It runs at the top of the goal's worktree without standard input, and answers with its exit code:

| Exit code | Meaning | What pefleet does |
|---|---|---|
| `0` | Fine | Goes on |
| `10` | The worker has something to fix | Sends the output to the worker, once. If the check fails again, parks the goal, or goes on with a warning if `on_fail` is `warn` |
| `20` | A person has to decide | Parks the goal with the output as the reason |
| `30` | Cannot tell yet | Asks this check again in the next round, but not the ones before it. Parks the goal after 10 rounds |
| Other | The check itself is broken | Parks the goal. The worker gets nothing. If it ran, the reason has the exit code, the file, and the last lines of the standard error, or of the standard output if there is no other |

```bash
#!/usr/bin/env bash
# .pefleet/extensions/tests
out=$(make test 2>&1) && exit 0
echo "The tests fail:"; tail -30 <<<"$out"; exit 10
```

A check that runs longer than `PEFLEET_EXTENSION_TIMEOUT_SECS` is stopped and counts as `30`. All rounds wait while a check runs, so keep checks short. `accept` runs them too, and `done` does not. The full output of the last run is in `$PEFLEET_HOME/extension-logs/`. If a check passes and prints something, the first line goes to the log, and so does that of any check whose answer nobody needs any more.

A check can run more than once for the same result, for example after the daemon was stopped. If it changes something, the second run must do no harm.

**The answer stands for the work that the check saw.** pefleet compares the branch of the goal and the commit in its worktree with those from the time when the first check began. If they differ, because the worker went on or a check made a commit, no answer counts, and the checks begin again in the next round. The third time, the goal is parked. So a check must not commit. If git does not name these commits any more, that counts as `30`. Without worktrees there is nothing to compare. If a check leaves files that git does not ignore, its answer counts and the log has a warning, unless the worker has been active meanwhile. With `PEFLEET_REQUIRE_COMMIT=0`, such files do not matter.

While a check runs:

- `done` and `reset` take effect at once, and the answer does not count any more. The check itself goes on until it ends or reaches its time limit. Until then, the goal keeps its resources and does not start again.
- The same goes for `reject` during the checks of an errand.
- The worker may still notice a problem and ask for a human decision. pefleet sees that when the check has ended, and parks the goal whatever the answer is. An errand ends.
- `rm`, `clean`, `continue` and `accept` refuse the goal. Try again when the check has ended.
- `stop` ends the check, and the next daemon starts it again. If pefleet is killed, the check goes on by itself. The rounds of the next daemon leave the goal alone until the check has ended, and then run the check again. After the third time, the goal is parked. It is also parked if the check is still there a minute after its time limit, because pefleet does not end a program that another process has started. This can also be a program that the check has left in the background. The reason names the process group and a file in `$PEFLEET_HOME/check-runs/`, and `lsof` shows who uses that file. End that program, or delete the file if it does no harm. Then pefleet takes the check as ended. A check that `accept` has started is not run again by itself. The goal stays parked, so use `accept` once more.

If your check needs programs that not everybody has, name them in a line of their own among the first lines: `# pefleet-needs: jq gh`. If one is not in the `PATH` of pefleet, the check is not started and counts as broken. Otherwise it could go on without the program and say that all is fine. `pefleet doctor` says so before a goal starts, and for `gh` also if it is not logged in. Where `PEFLEET_GH` is set, `gh` means the program named there. Write only names, with blanks between them, or whole paths.

If your check uses something that older versions of pefleet do not have, add the version: `# pefleet-needs: jq pefleet>=0.7`. What counts is the version that runs the check. A daemon keeps its version until you restart it. The line works for [watchers](#watching-goals-that-wait) as well. Without it, the check is simply run.

**To try a check or a watcher**, you need no goal, no queue and no agent:

```bash
pefleet extension run tests                  # one in extensions/, on your branch and its uncommitted changes
pefleet extension run ./my-check             # any file
pefleet extension run tests --goal search    # as a goal would see it now
```

A branch is compared with the place where it has left `PEFLEET_BASE`. By default, this is the branch of the main checkout. If you work on your branch there, name the other one: `--base main`.

This says how the program ended, what it wrote, and what pefleet would do then. It ends with the answer: `0`, `10`, `20` or `30`, or `1` if the program is broken. Nothing in the queue, the logs and the state directories changes, because the program gets a state directory of its own, with `--goal` a copy. **But the program runs for real, with your permissions and without a sandbox**, so read one that somebody else wrote before you try it.

If your check does more than look, say so in a line among the first ones: `# pefleet-changes: sends a mail`. `extension run` then refuses it without `--for-real`. A check without such a line is simply run. Of those that come with pefleet, `trunk/land` and `github/pr` have one. If you have made your own copy of them, add the line.

Checks get these variables, and every `PEFLEET_*` setting, including your own from `pefleet.conf`:

| Variable | Meaning |
|---|---|
| `PEFLEET_GOAL_ID`, `PEFLEET_GOAL_BRANCH` | The goal and its branch |
| `PEFLEET_GOAL_WORKTREE`, `PEFLEET_GOAL_WORKDIR`, `PEFLEET_GOAL_REPO` | The worktree, the directory the worker started in, and the main checkout |
| `PEFLEET_GOAL_BASE` | The commit the branch started from |
| `PEFLEET_GOAL_STATE` | A directory for files of this goal outside the repository |
| `PEFLEET_GOAL_TARGET` | The branch the work is meant for, as in `{{target}}`. Empty if there is none |
| `PEFLEET_GOAL_STATUS` | The [status](#goal-status) of the goal. `park` means that a person runs the check with `accept` |
| `PEFLEET_GOAL_TRANSCRIPT` | The transcript of the worker, if there is one |
| `PEFLEET_STEP`, `PEFLEET_STEP_ATTEMPT`, `PEFLEET_STEP_STARTED_AT` | The step, how often it has been started, and when (epoch seconds). For `watch_checks`, the time is that of the errand |
| `PEFLEET_STEP_COMMIT` | The commit at which the goal reached the step. After a gate, that is the one that was approved. Empty for the first step |
| `PEFLEET_STEP_APPROVED_BY` | Who opened the last gate that the goal has passed: `person`, `verdict` for a [verdict from another tool](#gate-verdicts-from-other-tools), or `conditions`. Empty before the first one |
| `PEFLEET_ERRAND_KEY` | The key of the errand while `watch_checks` run, otherwise empty |

**The output of a check is an instruction to an agent.** Do not print text that strangers can write, such as comments on a public pull request.

### Shipped pipelines and checks

| Pipeline | Steps |
|---|---|
| `full-pr` | `requirements`, `design`, `impl`, `split`, `pr`, `verify`, and the gate `await-review` |
| `full-trunk` | `requirements`, `design`, `impl`, `verify`, `suite`, the gate `await-review`, and `land` |
| `quick-pr` | `impl`, `pr`, and the gate `await-review` |
| `quick-trunk` | `impl`, `suite`, the gate `await-review`, and `land` |

```bash
pefleet add search "Build the search API" --pipeline full-pr
```

The first half of the name says how the work starts: `full` with a design, `quick` with the implementation. The second half says where it ends. `full-pr` was called `overnight` up to version 0.4.0, and `quick-pr` was called `quick`.

All of them need worktrees and Claude Code. Designs, notes and records go to `{{state}}`, outside the repository, so the agent also needs permission to write there.

- **`-pr`** ends in draft pull requests on GitHub. While a goal waits for your review, and after that until `clean`, its pull requests are [watched](#shipped-watchers) for conflicts and failed checks. These pipelines need the [GitHub CLI](https://cli.github.com/), a remote, and an agent that may push. They leave running all tests to your CI.
- **`-trunk`** ends on the branch that the work is meant for, in your local repository. All tests run in the step `suite` before you are asked. See [Landing on the trunk](#landing-on-the-trunk).

The step `suite` runs what your repository asks for before a change goes in. It holds the resource `suite`, so two goals never run all tests at the same time, unless you give it [several places](#several-places). To add it to a pipeline of your own, for example because you have no CI, copy the step from `quick-trunk`.

Copy a pipeline to `$PEFLEET_HOME/pipelines/` or a request to `$PEFLEET_HOME/prompts/` to change it. Often a rule for the step is enough. Goals that are in the queue already keep their steps until you use [`change --pipeline`](#other-steps).

| Check | Sends the worker back when | Settings |
|---|---|---|
| `review/ran` | it has not started another agent in this step | `PEFLEET_REVIEW_AGENT`: the type of agent that has to run. By default any agent counts, whatever its task was |
| `split/check` | `segments.json` is malformed, a branch lacks commits of the one before it, or the last branch does not have the same files as the branch of the goal | |
| `suite/ran` | there is no record that all tests passed on the files it has now. The worker writes the commit to `{{state}}/tested`. The check cannot see whether the tests really ran | |
| `trunk/merged` | its branch does not contain the latest commits of the trunk | |
| `trunk/land` | as for the two checks above. Otherwise it [puts the work on the trunk](#landing-on-the-trunk) | |
| `github/pr` | a branch has no pull request, or the pull request is at another commit or goes to another branch | `PEFLEET_GITHUB_CLOSE_STALE=1`: close drafts of this goal that a new split left behind |
| `github/screenshots` | the goal changes certain files, and no pull request has an uploaded picture | `PEFLEET_SCREENSHOT_PATHS`, `PEFLEET_SCREENSHOT_IGNORE`: regular expressions. Without the first, the check always passes |

`github/pr` and `github/screenshots` ask again later when GitHub cannot be reached. The GitHub CLI cannot upload pictures into a description by itself, so the worker needs another tool for that. In `full-pr`, a missing screenshot is only a warning.

The pull request of a goal that builds on another one with `--after` goes to the same branch. Until the other goal is merged, it contains that goal's changes too.

### Landing on the trunk

In `full-trunk` and `quick-trunk`, approving at the gate means: this may go into the **trunk**, the branch that the work is meant for. That is `{{target}}`, usually the branch that was checked out when the goal started. The step `land` then does this:

1. The worker merges the current trunk into the branch of the goal, and resolves conflicts. It asks you if a conflict needs a decision about behavior.
2. If that changed any file, it runs all tests again.
3. The check `trunk/land` moves the trunk forward to the result. It never forces anything.

An approved goal does not wait for a slot, because `land` has `past_limit`, and it comes before all others but [urgent ones](#putting-a-goal-first) when `suite` has a free place. While it lands, it counts towards `PEFLEET_MAX_PARALLEL`, so no new goal starts in the meantime if the limit is reached.

Goals land one after the other, each tested on top of the one before. **Nothing is pushed.** pefleet does not fetch either, so if somebody else has pushed in the meantime, you find out when you push.

**Your checkout.** If the trunk is checked out in the main checkout, your files are updated with it, as `git merge` does. That leaves out the directories of submodules. Unstaged changes, staged changes and untracked files stay as they are. If one of them is in the way, or you are in the middle of a merge, a rebase or the like, nothing changes and the goal is parked. The same happens if another worktree has the trunk checked out. Git hooks do not run when the trunk moves.

**What you approved.** The merge can change the result after your approval. If only files with conflicts differ from what git makes of the commit you approved and the trunk, the work lands. The log names these files, and `git show --remerge-diff <merge>` shows how they were resolved. If the worker changed other files too, for example because a test failed after the merge, the goal is parked and you look again. The difference is in `{{state}}/landing.diff`. You are also asked if the work of another goal would land with this one, because it builds on that goal or has merged its branch, and that one has not landed.

If the gate [opened by itself](#gates-that-open-by-themselves), nobody has looked, so `trunk/land` trusts the worker less. A resolved conflict may then only keep what both sides did. If the worker wrote a new line there, changed one, or left out a part of either side, the goal is parked and you look. The same goes for a conflict in a file that was renamed, in a binary file, and for a link or a changed mode.

When a goal is parked in `land`:

| Command | What it does |
|---|---|
| `accept` | Runs the checks again, and lands the goal if nothing is in the way any more. Use it when you have looked at the difference, or cleared your checkout |
| `continue` | Lets the worker go on. Use it if the trunk has moved, for example because you committed your changes to it |
| `reject` | Goes back to `suite`, or to `--to impl`, and then through the gate again |
| `done` | Ends the goal. **It does not land**, unless `trunk/land` is already running. The same goes for `done` at the gate. You can still run `git merge pefleet/<goal ID>` yourself |

Good to know:

- `reject` at the gate goes back to `suite`, the work step before it. Use `--to impl` if the code has to change.
- `done`, `reset` and `reject` do not stop a check that is running, for example during `accept`. If that is `trunk/land`, the work can still land after the command. The log says so. If pefleet ends at that moment, it says only that the answer of the check is lost, so look at the trunk yourself. Undo it with git if you do not want it.
- If pefleet is killed while `trunk/land` runs, the trunk may have moved already. The next round runs the check again. It sees that the trunk contains the work, and the goal goes on. If it was `accept` that ran it, the goal stays parked. Use `accept` again.
- `land` holds the resources `suite` and `land`. A goal parked there keeps them, so no other goal runs its `suite` or lands until you have dealt with it. If `suite` has [several places](#several-places), it blocks only one of them, and other goals can still run their `suite`. See [How long resources are held](#how-long-resources-are-held).
- A goal with `--after` starts when the other one has landed, from that result. If you use `done` on the other goal instead, the new one starts from work that is not on the trunk, and you are asked before it lands.
- A goal that started from a tag, a commit or a detached HEAD has no branch to land on, and is parked when `land` begins. Stop the daemon, set `target` of the goal in `queue.json`, start the daemon, and use `continue`.

### Approving and rejecting

```bash
# Go on to the next step
pefleet approve search

# Go back to the work step before the gate
pefleet reject search "Include tags in the search"

# Go back to a step you name
pefleet reject search "Compare the options again" --to design

# Read the feedback from standard input
pefleet reject search - < review.txt
```

- Both commands only change the queue. The next round gives the work to the worker, so you can run them while the daemon is running.
- The feedback is saved in the queue and goes into the next request to the worker.
- A rejection leaves the files and commits alone. The worker addresses the feedback on top of its earlier work.
- The goal goes through all steps after that point again, including the gates.
- `reject` also works on a parked goal. Without `--to` it goes back to the work step before the current one.

### Gates that open by themselves

A gate can name **conditions**, programs that look at the result in your place. If all of them agree, pefleet opens the gate and the goal goes on without you. In every other case it waits for you as usual. No shipped pipeline does this.

**First, what can go wrong.** Nobody reads what passes such a gate, and with `trunk/land` after it, the work is on your branch when you wake up.

- **A program cannot know whether a change is right.** A document can say something wrong. One line can switch off a login. A small change can remove the assertion that would have noticed a mistake.
- **The shipped conditions look at the result, and not at the commits on the way to it.** If the worker commits a password and removes it again, it is still in the history that lands.
- **Some documents are instructions.** Agents follow `CLAUDE.md`, prompts and everything that these name, and some programs read Markdown files or have them built in. pefleet knows only the usual names. You have to name the others in `PEFLEET_GATE_PROTECTED`.
- **What a worker says is no evidence.** That all tests passed, or that users have to do nothing, is its own word. `suite/ran` only looks for a note of the worker. If it matters, let a [check](#checks) of your own run the tests in the step before the gate.
- **This is no protection against a hostile agent.** There is no sandbox. A worker without permission checks can run `pefleet approve`, write a verdict, or change `queue.json` and the conditions. What this does is keep the normal work of a worker, such as edits, commits and merges, from opening a gate that should stay shut.

**To switch it on,** name the conditions in the gate. For example, copy `quick-trunk.json` to `.pefleet/pipelines/` and change its gate, to let documents land while code waits for you:

```json
{ "name": "await-review", "type": "gate", "note": "review the changes", "approve_if": ["gate/docs"] }
```

Name the documents that agents and programs follow in `pefleet.conf`, and restart the daemon:

```bash
PEFLEET_GATE_PROTECTED='^(prompts|rules)/|(^|/)(skills|commands|agents)/|^CONTRIBUTING\.md$'
```

The gate is the only place to switch it on. Goals get a copy of their steps from `add`, so those in the queue stay as they are. Put the gate right before the step that lands. If there is another work step in between, nobody looks at what that one does. In the `-pr` pipelines, an opening merges nothing: the goal is done, goals that wait for it with `--after` start, and the pull request still waits for you.

#### Shipped conditions

| Condition | Agrees if | Settings |
|---|---|---|
| `gate/docs` | only documents have changed, none of them is protected, and none can be run as a program | `PEFLEET_GATE_DOCS`: regular expression for the paths of documents. By default `\.(md\|markdown\|rst\|adoc)$` |
| `gate/small` | at most 50 lines were added and deleted, taken together, no new line has more than 500 characters, and no changed file is protected | `PEFLEET_GATE_LINES`: another number. `PEFLEET_GATE_PROTECTED` is required here |

- **`PEFLEET_GATE_PROTECTED`** is an extended regular expression for paths. Upper and lower case are the same, except for letters such as `Ä`. Use it also for what is dangerous in your project, such as `(^|/)(Cargo\.(toml|lock)|package(-lock)?\.json|Makefile)$|^(migrations|src/login)/`. Always protected are `CLAUDE.md`, `AGENTS.md`, `GEMINI.md` and `SKILL.md`, also as `CLAUDE.local.md` and the like, and every path with a name in it that begins with a dot, such as `.github/`. If one of these is a link, name the file behind it too.
- Both compare the commit at the gate with the place where it has left `{{target}}`, so a merge of the trunk does not count as a change of the goal. If the branch that your `{{target}}` tracks (or that of `origin`, if it tracks none), or the one in `PEFLEET_BASE`, has the same name and more of the goal's commits, they take that one. What is already there lands too, and they do not count it. Branches of other remotes, such as a fork, do not matter.
- Both leave it to you if lines do not show the change: binary files, files in Git LFS, links, submodules, a changed mode, and names with unusual characters. Also if the goal started from work that is not on `{{target}}` yet.
- To try one on a goal that is at a gate, use `pefleet extension run gate/docs --goal ID`. It words the answer as for a check.

#### Conditions of your own

A condition is an executable file below `$PEFLEET_HOME/extensions/gate/`, and its name in `approve_if` begins with `gate/`. No other extension is accepted there, because the `0` of a check does not mean that nobody has to look. It is run and limited in time like a check, and gets [the same variables](#checks). `PEFLEET_STEP` is the gate, and `PEFLEET_STEP_COMMIT` the commit to judge.

| Exit code | Meaning |
|---|---|
| `0` | It agrees. The first line of the output says why, for the log |
| `20` | A person decides. The first line says why |
| Any other, or too slow | A person decides too. The worker never hears of it, also not with `10` |

```bash
#!/usr/bin/env bash
# .pefleet/extensions/gate/nothing-to-do: the changelog must not ask users to do something
# Without this variable and --text, the repository of the worker could hide a change.
export GIT_NO_REPLACE_OBJECTS=1
changes=$(git diff-tree -p --text --no-textconv "$PEFLEET_GOAL_BASE" "$PEFLEET_STEP_COMMIT" -- changelog.d) || exit 1
if grep -q '^+.*What you have to do' <<<"$changes"; then echo "users have to do something"; exit 20; fi
echo "the changelog asks for nothing"
```

This one is only useful as a veto next to another one, as in `["gate/small", "gate/nothing-to-do"]`: a worker can forget to write it down.

- **Never run or trust what the worker controls:** scripts, hooks and configuration in the worktree, its Makefile, files in `PEFLEET_GOAL_STATE`, the transcript. Look at commits and not at files.
- They are asked in the order of the list, and the first that does not agree ends it. For "one or the other", write a condition that calls both. `$PEFLEET_DIR` is the directory with what comes with pefleet:

  ```bash
  #!/usr/bin/env bash
  # .pefleet/extensions/gate/docs-or-small
  if said=$("$PEFLEET_DIR/extensions/gate/docs"); then echo "$said"; exit 0; fi
  exec "$PEFLEET_DIR/extensions/gate/small"
  ```

- A condition must change nothing. If there are uncommitted changes afterwards, or the branch has moved, the gate stays shut.
- `$PEFLEET_DIR/extensions/changes/list` prints the changed files as the shipped conditions see them, and `changes/protected` picks the protected ones out of a list of paths. Their first lines say more.

#### When they are asked

Once, in the round in which the goal arrives. If CI is still running then, the gate does not open later by itself. All rounds wait meanwhile. The conditions are not asked at all, and you decide, if:

- you have switched them off, see below,
- the goal has been rejected before, at any gate,
- a check has left a warning,
- nobody knows the commit, for example because the goal has no branch of its own,
- you have used `adopt` to bring the goal to this gate. Later gates of the goal are asked.

If the daemon ends while they are asked, you decide as well. `approve`, `reject` and `done` work at any time, also in this moment, and then the answers no longer count.

#### Switching it off

| For | Use |
|---|---|
| One goal | `add --ask-person`, `adopt --ask-person`, or later `pefleet ask-person <id>` |
| All goals in the queue, at once | `pefleet ask-person --all`. The daemon can go on running |
| Everything, also goals to come | `PEFLEET_APPROVE_IF=0` in `pefleet.conf`. Restart the daemon |

`ask-person` applies to all gates that the goal has still to reach, and there is no way back. It does not stop a goal that has passed its gate already, but says so. Use `done` to keep that from landing. A [verdict from another tool](#gate-verdicts-from-other-tools) still counts, because that is how some people answer.

#### What has opened

You get **no notification** for a gate that opened, because a notification means that you are needed. If you use this, look at `opened` from time to time:

```text
$ pefleet opened --since 12h
2026-12-14 02:10  help-typo (done)
  await-review (gate/docs: 3 lines in 1 document)
  git diff 5fe98feb31...3f2a9c1b7e
```

It also has goals that you have removed or reset since. Without `--since`, it shows all, and `--since` also takes `2d` or a local time such as `"2026-12-13 22:00"`. The command in the last line shows the work of the goal, and also what came in if the worker merged the trunk before the gate.

`--json` prints one object per line, with `goal`, `status` (that of now, or `removed`), `gate`, `at` (seconds since 1970), `source` (the names of the conditions), `said`, `commit`, `base` and `repo`. The last four can be `null`.

If conditions did not agree, the notification, the log and `list` say why.

### Watching goals that wait

A goal can wait at a gate for days. Meanwhile its pull requests can get conflicts, or their CI can fail. A gate can name **watchers**, programs that notice such things, and the worker then fixes them while the goal goes on waiting.

```json
{ "name": "await-review", "type": "gate", "watch": ["github/conflicts", "github/ci"], "watch_checks": ["github/pr"] }
```

A watcher is found, run and limited in time like a [check](#checks), and gets the same variables. `PEFLEET_STEP` is the gate. pefleet runs the watchers of a goal every `PEFLEET_WATCH_SECS` while it is stopped at the gate. It also does so when the goal is done, until `clean`, with the last gate the goal passed. Two watchers [come with pefleet](#shipped-watchers), and you can write your own.

| Exit code | Meaning | What pefleet does |
|---|---|---|
| `0` | Fine | Nothing |
| `10` | The worker has something to fix | Sends it an **errand**. The first line of the output is the key, the rest is the request |
| `20` | A person has to look | Notifies you once |
| `30` | Cannot tell yet | Looks again at the next interval, however often |
| Other, or `10` without a key or a request | The watcher is broken | Notifies you once |

You are notified again about `20` or a broken watcher only after the watcher has answered `0` or sent an errand, or at another gate.

The **key** names the problem, for example `conflict:` and the commits involved. A goal never gets an errand for the same key twice, not even after a failure, a rejection or a `reset`. If the key comes up again, you are notified, once. The keys of all watchers of a goal share one list, so start them with what they are about.

```bash
#!/usr/bin/env bash
# .pefleet/extensions/conflicts
git fetch -q origin main || exit 30
git merge-tree --write-tree HEAD origin/main >/dev/null
case $? in 0) exit 0 ;; 1) ;; *) exit 30 ;; esac
echo "conflict:$(git rev-parse HEAD origin/main | cut -c1-12 | tr '\n' ' ')"
echo "Your branch conflicts with origin/main. Merge origin/main into it and resolve the conflicts."
exit 10
```

**The output of a watcher is an instruction to an agent**, like that of a check.

While the worker is on an errand:

- The goal stays at its gate, or done. `list` shows the errand.
- The errand is complete under the same conditions as a step: a declaration, everything committed, and the right branch. Then the `watch_checks` run, with one chance to fix each. The worker may push and switch branches if an earlier step was allowed to. The timeout is that of the goal.
- The errand holds the resources of the goal and of the last work step. If they are not free, or `PEFLEET_MAX_ERRANDS` errands are open, the watcher is asked again once there is room. Errands do not count towards `PEFLEET_MAX_PARALLEL`.
- If the errand stalls, times out, fails its checks or needs a person, it ends. You are notified, and `list` keeps the reason. The goal is not parked.
- `approve` is refused, because the result may still change. An approving verdict file waits until the errand has ended, and then takes effect, whether the errand succeeded or not.
- `reject`, `done` and `reset` cancel the errand. pefleet cannot interrupt the worker, so it may still be busy with it for a while. The request for the next step tells it to stop.
- `rm` is refused, and `clean` keeps the goal.

A goal is not watched while its worker is busy or sits at a dialog. If the worker is gone, or its terminal does not answer, `list` says so. pefleet does not start a new one just to watch.

#### Shipped watchers

| Watcher | Sends an errand when | Looks again later while |
|---|---|---|
| `github/conflicts` | an open pull request of the goal conflicts with its base. A new commit on either side makes it a new problem | GitHub is still computing whether it can be merged |
| `github/ci` | a check failed on an open pull request. Cancelled runs do not count. A new commit on the pull request makes it a new problem | any check on an open pull request is still running |

Both look at the pull requests in `prs.json`, which the check `github/pr` writes to the state directory of the goal. Merged and closed ones are left alone. All pull requests with the same trouble go into one errand and one key, so if one of them is merged, closed or recovers, the rest counts as a new problem too. Without that file there is nothing to watch. The gates of `full-pr` and `quick-pr` have both watchers. For a gate of your own:

- An earlier step needs the check `github/pr` and `push`, and also `any_branch` if the work is split into several branches.
- Put `github/pr` into `watch_checks`. It makes sure that the fix was pushed, and updates `prs.json`. During an errand it accepts a pull request that you have closed, so that the worker does not open another one. It leaves out pull requests from forks, unless the fork is a git remote of the repository.
- If there is a `segments.json`, put `split/check` before it. It makes sure that the fix is in all branches. Without a `segments.json` it fails.

For a conflict, the worker merges the base into the lowest open branch and that branch into the ones above it. It never rebases. If the stack is too long for one request, you are notified instead. If a conflict needs a decision about behavior, it pushes nothing and you are notified. For a failed check, it finds the cause. It does not fix what fails on the base branch as well, but says so. The request contains the names and links of the failed checks and nothing else from them, because strangers can write into logs and descriptions.

`PEFLEET_GITHUB_CI_IGNORE` is an extended regular expression for the names of checks that do not matter, for example `^(coverage|review)`. It is empty by default, so all matter. If it is not valid, you are notified that the watcher is broken. **Ignore checks that can stay unfinished**, such as a status that waits for an approval. Until they end, `github/ci` reports no failure at all. If several checks have the same name, workflow and event, only the one that started last counts, as in `gh pr checks`.

Both watchers and the checks above use the [GitHub CLI](https://cli.github.com/). It has to be logged in (`gh auth login`) for the user and in the environment that the daemon runs in, and to be allowed to read pull requests, checks and commit statuses. The login that `gh auth login` creates in the browser is enough. Others report that fine-grained personal access tokens cannot read checks. We have not tried them. For GitHub Enterprise, log in to its host.

If GitHub cannot be asked, or the answer is not as expected, the watchers look again at the next interval and tell nobody, even if `gh` is logged out. The last answer is in `$PEFLEET_HOME/extension-logs/<goal>.github.conflicts.out` and `<goal>.github.ci.out`.

## The daemon

`pefleet start` starts the daemon in the background and returns when it runs. If it does not, `start` says why. The daemon goes on when you close the terminal or end the agent session in which you started it. `pefleet stop` ends it. If the daemon is busy for longer than 10 seconds, `stop` says so and leaves it to finish. One that never finishes, for example because the terminal does not answer, ends at once with a second `stop`. A goal can then end up parked. There is one daemon for each queue.

`pefleet run` does the same in the foreground, for when you want to watch, or for a service manager such as launchd or systemd. It ends with Ctrl-C and with its terminal.

- **What it does** is in `$PEFLEET_HOME/pefleet.log`, also if it crashes: look for `CRASH` and `ERROR`. `tail -f` shows it as `run` would.
- **Whether it runs:** `list` says so if no daemon runs although there is something to do. [`wait`](#letting-an-agent-look-after-the-queue) reports it too. If none runs, and the log has neither `RUN finished`, `RUN stopped` nor `the daemon has stopped` after the last `RUN started`, it was killed. After a restart of the computer, start it again.
- **When it ends by itself:** when nothing is left to do without a person, and no goal waits for one. If you add a goal after that, start it again.
- **Its environment** is that of the shell in which you typed `start`. This includes `PATH`, with which it finds your terminal's command, git and `gh`, and all `PEFLEET_*` variables. After a restart from another shell they can be different. Put what it needs into [`pefleet.conf`](#settings), which can also set `PATH` with `export`.
- **A named session of Herdr:** in its panes, Herdr says which session pefleet has to use. If you start the daemon elsewhere, set `HERDR_SESSION` to the name. The default session needs nothing.
- **Started by an agent:** if the shell of the agent has a sandbox, the daemon stays in it and may not reach the terminal of the workers. Let the agent run `pefleet start` outside of it.
- **Directory:** with `PEFLEET_HOME`, the daemon works in the directory in which you start it. Do not use a worktree that will be removed. If you remove or move `.pefleet` itself, the daemon ends before its next round.
- **On macOS**, access to folders such as Documents and Desktop belongs to the app in which you started the daemon. We do not know what happens to it when you quit that app. If git or a check then fails with `Operation not permitted`, start the daemon again.
- **On Linux**, systemd can be set to end all your processes when you log out (`KillUserProcesses=yes`). This includes the daemon. `loginctl enable-linger` and `systemd-run --user pefleet run` should help, but we have not tried it.

## When a goal waits for a person

You get a notification when a goal waits for you at a gate, when it is parked, when a parked goal turns out to meet its completion conditions after all, and when a watcher or a failed errand needs you.

While any goal is at a gate or parked, or is done and still watched, the daemon keeps running, so your decision takes effect in the next round. Stop it with `pefleet stop`. The workers and the queue stay as they are, and `pefleet start` picks them up again. The exception is a goal that was just being launched: it can end up parked at the next start, because nobody knows how far the launch got. `continue` launches it again. With `PEFLEET_WAIT_HUMAN=0`, the daemon exits when there is nothing left to do without a person. It never exits during an errand.

### Dealing with a parked goal

Look at the worker in its terminal, then choose:

| Command | What it does |
|---|---|
| `continue <id> [text]` | Resumes the same step, with extra instructions if you give any |
| `accept <id>` | Checks the completion conditions again. If they hold, moves on to the next step, or finishes the goal after the last one. Otherwise changes nothing |
| `reject <id> <feedback>` | Sends the goal back to an earlier work step |
| `done <id>` | Marks the whole goal as done without checking anything. Remaining steps are skipped |
| `reset <id>` | Sets the goal back to pending at its first step. The worktree and its commits stay |

The last three can free resources that a busy worker is still using. They warn you then, see [How long resources are held](#how-long-resources-are-held).

If the worker sits at a dialog, close the dialog before you use `continue`. If the last request never reached the worker, or pefleet could not confirm that it did, `continue` sends all of it again, with any feedback. Look at the worker first: if the request did arrive, the worker would do the work twice. If the worker is gone, the next round starts a new one.

If the terminal does not answer, pefleet cannot know whether the worker is still there. `continue` then refuses and the goal stays parked, because a second agent could start beside the first one. A running goal stays as it is until the terminal answers or the goal times out. A goal that needs the worker for its next step is parked, and so is one that is about to start. Start the terminal again if it has ended.

A parked worker may still finish. pefleet sends it nothing, but keeps watching. When the conditions are met, `list` says so:

```text
ID           STATUS  STEP  QUIET  WAITING-ON  NOTE
tags-schema  park    -     -      -           meets its completion conditions (check, then accept or done). Parked because: timed out (60 min, agent status: working)
```

The goal stays parked, and the goals after it stay pending, until you decide.

### Letting an agent look after the queue

`wait` ends as soon as something needs attention, and prints it. An agent runs it in the background, acts on what it says, and starts it again:

```text
$ pefleet wait
2026-12-13 14:02:10 gate search: waiting for a person at 2/3 design-review
2026-12-13 14:02:11 park tags: timed out (60 min, agent status: working)
This was the first call, so it shows what waits already. From now on, wait ends only when something new happens.
```

- **Between two calls**, nothing gets lost. What happened meanwhile comes with the next call, which then ends at once. pefleet remembers in `$PEFLEET_HOME/wait.json` how far it has read the log. It does so after printing, so if `wait` is stopped, the next one tells the same again.
- **The first call** does not repeat what is in the log already. It prints the goals that are at a gate or parked now, and then says on the standard error that this was the first call. If there are none, it waits. An agent that takes over does not know what the one before it was told, so it should look at `pefleet list` first. To begin like the first call again, delete `wait.json`.
- **Two at the same time** both print what happens while they run. But there is only one memory: what one of them has printed does not come again in a later call, whoever makes it.
- **Without a limit**, it waits for as long as nothing happens. With `--timeout-min N`, it ends after N minutes with the event `timeout`, which says whether a daemon is running and which goals wait for a person, and since when. An agent can use that to look at them again, and to see that all is well. With `0`, it prints what is new and does not wait.
- **A daemon that is gone** is reported once, after three rounds without one, but at most a minute. A shorter restart is not reported. After the report, `wait` goes on without a daemon until something happens.
- It only reads the queue and the log. It has no effect on goals or on the daemon. If the log gets shorter or is replaced, all that is in the new one counts as new. What came into the old one after the last call is not looked up.
- An error that lasts is in the log again after each round, and so ends every call.

For other programs, `wait --json` prints one JSON object per line and event:

```json
{"at":1797170530,"event":"gate","goal":"search","text":"waiting for a person at 2/3 design-review"}
```

| Key | Meaning |
|---|---|
| `event` | What happened. See below |
| `goal` | The ID of the goal, or `null` if it is not about one |
| `at` | When it happened, in seconds since 1970. The log has local time, so `wait` needs the same time zone as the daemon |
| `text` | Details for people. The wording can change. Can be empty |

| Event | Meaning |
|---|---|
| `gate` | The goal waits at a gate for a person |
| `opened` | A gate has [opened by itself](#gates-that-open-by-themselves) |
| `park` | The goal is parked |
| `ready` | A parked goal now meets its completion conditions |
| `done` | The goal is done, or a person has marked it as done |
| `watch` | A [watcher](#watching-goals-that-wait) needs a person |
| `errand_failed` | An errand has failed |
| `warning`, `error` | Something went wrong. With `error`, pefleet could not do what it was about to do, and tries again in the next round if the goal is still there. Or the daemon had to stop, as the text says |
| `verdict_ignored` | A [verdict from another tool](#gate-verdicts-from-other-tools) was refused |
| `run_finished` | The daemon has ended, because nothing is left to do without a person |
| `no_daemon` | No daemon is running |
| `timeout` | Nothing happened within the limit. It always comes alone |

These keys and events keep their meaning. Later versions can add some, so ignore what you do not know. The text of the log can change, so do not read that. The exit code is `0` for all events, also for `timeout`, and `1` if `wait` could not do its work.

## Worktrees

Each goal works in a git worktree of its own, created from the repository in its `cwd` (by default, the top of the main checkout, wherever in the repository you ran `add`). A goal whose `cwd` is not in a git repository is parked. Set `PEFLEET_WORKTREE=0` to let the workers run directly in `cwd` instead.

| | |
|---|---|
| Location | `<repository>.worktrees/<goal ID>`, next to the repository. If `cwd` is a subdirectory, the worker starts in the same subdirectory of the worktree. Once a goal has a worktree, it keeps that one as long as it exists |
| Branch | `pefleet/<goal ID>`, or the one you set with `--branch` |
| Reuse | An existing worktree is used as it is. If only the branch is left, the new worktree continues from that branch |
| Cleanup | Only when you run `clean` |

### Starting point

When pefleet creates the branch of a goal, it starts from the first of these that applies:

1. The goal's `base`, if set.
2. The results of the goals in `after`. With several, pefleet merges them in the order you wrote them. `PEFLEET_MERGE_AFTER=0` turns the merge off, and such a goal then starts from `PEFLEET_BASE`.
3. `PEFLEET_BASE`, by default `HEAD` of the checkout in `cwd`.

If the starting point is a branch of a remote, such as `origin/main`, pefleet fetches it first. When the remote cannot be reached, the goal starts from the last known commit, and the log has a warning.

pefleet does not resolve merge conflicts. It undoes the merge, removes the new worktree and branch, and parks the goal with the names of the conflicting files. To go on, prepare a merged branch and set it as the goal's `base` in `queue.json`, or fix the branches of the earlier goals. Then use `continue`.

### Cleaning up

```bash
# All finished goals
pefleet clean

# Only this one
pefleet clean tags-schema
```

`clean` removes the worktree of a finished goal and closes the worker's place, unless the worker [was taken over](#taking-over-existing-work). That also ends watching. It keeps a worktree that has uncommitted changes or untracked files, or whose `HEAD` is detached at a commit that no branch or tag contains. Files that git ignores are deleted with the worktree. Branches are always kept. `rm` removes a goal from the queue and keeps both its worktree and its branch.

### Copying untracked files

A new worktree contains only the files git tracks. Local settings and installed packages are missing. Nothing else is copied by default.

**For everybody:** a file `.worktreeinclude` at the top of the repository names ignored files for each new worktree. It has the syntax of `.gitignore`. [Claude Code](https://code.claude.com/docs/en/worktrees#copy-gitignored-files-into-worktrees) and other tools read the same file.

```
.env.local
config/*.local.json
vendor/cache/
```

- **It counts only as it is committed on the base branch, and once you have allowed it** with [`pefleet allow`](#sharing-with-a-team). That also shows which files it names at the moment. Until then nothing is copied because of it. `add`, `start`, `run` and `check` mention that, but no work stops.
- **Only files that git ignores are copied.** A directory that matches is copied with its contents. Links are copied as links.
- **In a directory that is ignored as a whole, only the patterns that name this directory match.** So `**/.env` does not reach into `node_modules`. `vendor/**/config.json` reaches into an ignored `vendor`, and `**/.claude/skills/*.md` into each ignored `.claude`. But `config/**/*.key` does not reach into an ignored `config/secrets`: write `config/secrets/*.key`.
- **Never copied because of a pattern:** other repositories and worktrees inside of yours, except for bare ones, and the directory of the queue. And what the new worktree would not ignore, because the branch that it starts from has another `.gitignore`.
- If you also use [Orca](https://orca.dev/docs/model/orca-yaml), write only plain paths. It skips patterns.

**For yourself,** list more files or directories in a setting, or for one goal:

```bash
# For every goal, in pefleet.conf
PEFLEET_WORKTREE_COPY=".env.local:config/local.json"

# For one goal, in addition to the setting
pefleet add tags-api "Implement the API for tags" --copy vendor-cache
```

- Write paths relative to the top of the repository. Patterns do not work here. A directory is copied with its contents.
- They add to what `.worktreeinclude` names. Neither takes anything away from the other.
- A path is copied only if it exists in the original checkout, git ignores it, and the worktree does not have it yet. A file that git does not ignore could end up in the worker's commits.
- Absolute paths, paths with `..` and anything in `.git` are never copied. `add --copy` refuses them.
- A path that cannot be copied does not stop the goal. The log and the goal's `copy_skipped` say why.

Files are copied only into a newly created worktree. The agent can read everything you copy. Keep that in mind for files with secrets.

### Running a setup command

To install packages or generate code before the worker starts, give pefleet a command. Nothing runs by default.

```bash
# For every goal, in pefleet.conf
PEFLEET_WORKTREE_SETUP="./scripts/prepare-worktree.sh"

# A different command for one goal
pefleet add tags-api "Implement the API for tags" --setup "./scripts/prepare-worktree.sh --with-fixtures"

# No setup for this goal
pefleet add tags-notes "Write a design note about tags" --setup ""
```

`prepare-worktree.sh` stands for a script in your own repository.

A project can bring a [setup for everybody](#sharing-with-a-team).

- **How it runs:** with `bash -c`, at the top of the worktree, without standard input. It runs after merges and copies, and before the worker starts.
- **Permissions:** it runs with the same permissions as pefleet. The agent's permission settings do not apply.
- **Failure:** a nonzero exit code, or running longer than `PEFLEET_SETUP_TIMEOUT_SECS`, parks the goal before the worker starts. The time limit also stops the processes the command started. The full output is in `$PEFLEET_HOME/setup/<goal ID>.log`.
- **Repeats:** after a failure, fix the cause and use `continue`. The setup runs again, so write it in a way that allows this. After a success it does not run again in the same worktree.
- **Files it creates:** git should ignore them. Otherwise they get into the worker's commits or block completion. pefleet logs a warning and records them in `setup_run.dirty`.
- **Other goals wait:** rounds stop while a setup runs.
- **Stopping the daemon:** `stop` also ends a setup that is running. The next daemon parks the goal, and `continue` runs the setup again.
- **Without worktrees** (`PEFLEET_WORKTREE=0`), no setup runs.

The command gets these variables:

| Variable | Meaning |
|---|---|
| `PEFLEET_GOAL_ID` | ID of the goal |
| `PEFLEET_GOAL_WORKTREE` | The goal's worktree |
| `PEFLEET_GOAL_WORKDIR` | The directory the worker will start in |
| `PEFLEET_GOAL_BRANCH` | The goal's branch |
| `PEFLEET_GOAL_REPO` | The main checkout of the repository |
| `PEFLEET_HOME` | [Where the state is](#where-the-state-is) |

**One script for several tools.** Tools have no common file for such commands, but they can call the same script. They differ in how it finds the main checkout:

```bash
#!/usr/bin/env bash
# scripts/prepare-worktree.sh: prepares a new worktree, whichever tool has made it
set -euo pipefail

# From pefleet, Conductor or Orca, or else from git
main=${PEFLEET_GOAL_REPO:-${CONDUCTOR_ROOT_PATH:-${ORCA_ROOT_PATH:-}}}
if [ -z "$main" ]; then
  main=$(git worktree list --porcelain | sed -n '1s/^worktree //p')
fi

pnpm install --frozen-lockfile
# Too large to copy, and nobody changes it. Some tools also call this in the main checkout itself
[ "$main" -ef . ] || ln -sfn "$main/.model-cache" .model-cache
```

Git has to ignore `.model-cache` without a slash at the end of the pattern, because a link is no directory. Use `.worktreeinclude` for files to copy, so that the script does not have to.

## Sharing with a team

A repository can bring rules, checks and settings for everybody who works on it with pefleet. Put them into `.pefleet-project` at its top, and commit them:

```
.pefleet-project/
  settings.conf      NAME=value
  setup              an executable that prepares a new worktree
  rules/             all.md, <step>.md
  prompts/  pipelines/  extensions/
```

All of these are optional, and work like those in `$PEFLEET_HOME`. A check can use other files in the directory through `$(dirname "$0")`, but should not write there: pefleet stops if its copy is not what you have allowed.

A [`.worktreeinclude`](#copying-untracked-files) beside this directory is treated like a part of it: `pefleet allow` shows both, and you allow both at once. Only if a project has that file alone, no work stops before you have allowed it.

**The directory counts as it is committed on the base branch** (`PEFLEET_BASE`). Until you have allowed a version that names one, that is `HEAD` of the main checkout, unless you have set it yourself. And pefleet uses only a copy of it that you have allowed, because these files are programs that run on your machine, and instructions to agents that may run without permission checks. So a clone, a pull, another branch and the commit of a worker change nothing by themselves.

**These files can also let gates open without you.** A pipeline of the project can have [`approve_if`](#gates-that-open-by-themselves), and the project can bring the conditions. Look for that before you agree. `PEFLEET_APPROVE_IF=0` in your own `pefleet.conf` switches it off, and a project cannot set that. Nor can it set what the [shipped conditions](#shipped-conditions) count as a document, as small or as protected, so everybody says that for themselves. But it can set `PEFLEET_BASE`, and with it a branch that they compare with.

```bash
pefleet allow
```

This shows all files the first time, and what is new later, with a summary at the end. A line that is too long for the terminal goes on in the next one after a `~`. Then it asks. If you agree, pefleet keeps a copy in `$PEFLEET_HOME/project`.

- **Nothing allowed yet:** `add`, `adopt`, `start`, `run`, `tick`, `continue`, `accept` and `change --pipeline` stop and say so. `doctor` names it among the things that stop a goal, and the other commands only mention it.
- **A new version on the base branch:** pefleet goes on with the one that you have allowed, and mentions the new one. A running daemon sends one notification for it.
- **A running daemon keeps the version with which it was started.** After `allow`, use `stop` and then `start`. The workers stay.
- **If git cannot tell,** for example because the base branch is missing, pefleet goes on with what you have allowed and says so.
- **To work without all this,** set `PEFLEET_PROJECT=0` in your `pefleet.conf`.
- **Without a terminal,** `allow` only shows the files and prints the command that allows exactly this version, such as `pefleet allow 5fe98feb313d4a91c1bff658c4fb284115b3bf43`. With `.worktreeinclude`, a version has two such numbers with a `+` in between. An agent that looks after your queue can ask you and then run it. Nothing can prove that it asked.
- **To try something that is not merged yet,** put it into your own `.pefleet`.

### What wins

Yours comes first, then what the project brings, then what comes with pefleet.

| | |
|---|---|
| Prompts, pipelines, checks and watchers | The first file with the name counts |
| Rules | All are sent: those of the project, then yours. If both have some, the request says that yours count where they contradict |
| Files to copy | All are copied: those that `.worktreeinclude` names, and yours |
| Setup | `add --setup`, then your `PEFLEET_WORKTREE_SETUP`, also if it is empty, then the file `setup` |
| Settings | `pefleet.conf` and the environment, then the project, then the default. A setting that you have left empty leads to the default |

So everybody can replace a check of the team on their own machine. What has to hold for everybody belongs into CI. `pefleet check` lists what of yours takes the place of something of the project.

### Settings of a project

`settings.conf` is not a script. Each line is `NAME=value`, and the value is taken as it is, without quotes, variables or commands. A comment needs a line of its own that begins with `#`.

```
# Where goals start from
PEFLEET_BASE=origin/main
PEFLEET_TIMEOUT_MIN=120
PEFLEET_GITHUB_CI_IGNORE=^(preview|nightly)
```

A project can set only these:

- `PEFLEET_BASE`, `PEFLEET_TIMEOUT_MIN`, `PEFLEET_SETUP_TIMEOUT_SECS`, `PEFLEET_EXTENSION_TIMEOUT_SECS`
- for the [checks and watchers that come with pefleet](#shipped-pipelines-and-checks): `PEFLEET_REVIEW_AGENT`, `PEFLEET_SCREENSHOT_PATHS`, `PEFLEET_SCREENSHOT_IGNORE`, `PEFLEET_GITHUB_CI_IGNORE`, `PEFLEET_GITHUB_CLOSE_STALE`

It cannot choose the agent or its arguments, the terminal, or the programs that pefleet calls. A version that sets anything else cannot be allowed, and neither can one with a `PEFLEET_BASE` that your repository does not have. If the branch has another name there, set `PEFLEET_BASE` in your `pefleet.conf`.

### What `allow` does not cover

- **What a check or the setup calls in the worktree.** If a check runs `make test`, the worker can change the Makefile. What a worker must not change belongs into `.pefleet-project`.
- **A worker that wants to get around it.** There is no sandbox. A worker without permission checks can write to `$PEFLEET_HOME`, or run `pefleet allow`. This only keeps its normal work, such as edits, commits and merges, from changing its own checks.
- **Other files of the repository that programs read by themselves,** such as `.claude/`.
- **Files that match a pattern later.** `.env*` also copies the `.env.production` of next month. And `.gitignore`, which nobody has to allow, decides with the patterns what is copied.

### Moving over

1. Copy what everybody needs from your `.pefleet` to `.pefleet-project`: rules, prompts, pipelines and `extensions/`. Save the setup as an executable file `setup`, and write the shared settings to `settings.conf`. Take out what is only true on your machine. Make sure that `.pefleet/` is in `.gitignore`, and merge this like any other change.
2. Pull, so that your main checkout has the directory. Then use `pefleet stop` and `pefleet allow`.
3. Delete your own copies of what is shared now. Otherwise they go on winning. `pefleet check` lists them. Then use `pefleet start`.

Goals in the queue go on, as long as the names of the files stay the same. Everybody needs a version of pefleet that knows `.pefleet-project`. An older one ignores it without a word.

## Taking over existing work

`adopt` puts work into the queue that was started without pefleet, or with another orchestrator. The goal begins at a later step, with a branch that exists already, and if you like with its worktree and the agent that works there.

```bash
# The pull requests are open and wait for a review. Keep the agent and its conversation
pefleet adopt search "Build the search API" --pipeline full-pr --at await-review \
  --branch feature/search --worktree ../search --agent searcher --base origin/main

# Only a branch is left. A new worker goes on with the implementation
pefleet adopt tags "Add tags to bookmarks" --pipeline quick-pr --at impl --branch feature/tags
```

`--at` names a gate or a work step:

- At a gate, the goal waits there for you.
- At a work step, it is `waiting`, and the next round gives that step to the worker.
- At a work step with `--park REASON`, it is parked there. `list` shows the reason. `continue` gives the whole step to the worker. `accept` works only after that, because the worker has not declared anything to pefleet yet.

All steps before that count as reached, at the commit the branch is at now. From there on, the goal is like any other.

| Option | Meaning |
|---|---|
| `--pipeline NAME`, `--steps-file JSON` | The steps. One of the two is required |
| `--at STEP` | Where the goal is. Required |
| `--branch NAME` | The branch, which has to exist locally. Required. `adopt` never creates one, and neither does pefleet later if this one is deleted |
| `--worktree PATH` | The worktree of the work. It is used where it is. Without it, the next work step creates one at the usual place |
| `--agent NAME\|PANE` | A running agent in that worktree, by its name or its pane ID. Herdr only. pefleet renames it to `pf-<goal ID>`. Without it, the next work step starts a new worker. Until then, there is nobody for errands, so the watchers of a gate do not run |
| `--park REASON` | Park the goal at the work step |
| `--base REF` | The branch the work is meant for, such as `origin/main`. Defaults to `PEFLEET_BASE`. With `HEAD`, that is the branch checked out in the main checkout |
| `--base-commit SHA` | Where the branch started. Defaults to the commit it shares with the base |
| `--asked WATCHER=KEY` | An [errand](#watching-goals-that-wait) that the worker has had before. It is not sent again. Repeatable |
| `--resources`, `--timeout-min`, `--cwd`, `--agent-args`, `--backend` | As for `add` |
| `--copy`, `--setup` | As for `add`, but only for a worktree that pefleet creates. Setup does not run in one that was taken over |

Before you use it:

- Stop whatever has driven the work so far. pefleet cannot see another orchestrator.
- Put files that earlier steps would have left outside the repository, such as `design.md` or `prs.json`, into `$PEFLEET_HOME/goals/<goal ID>/`. Do it first: a running daemon can start the step within seconds.
- If you have updated pefleet, restart the daemon. An old one does not know that a goal can have its worktree elsewhere.

`adopt` checks everything before it changes anything. Among other things, it refuses

- a branch that is checked out anywhere but in `--worktree`, and a worktree on another branch, unless the current or an earlier step has `any_branch`,
- the main checkout as the worktree,
- a branch that an unfinished goal uses, and a worktree that any goal uses, even a done one, or will use when it starts,
- an agent that is not idle, that works outside the worktree, or that is the worker of another goal,
- resources that the goal would hold at once, as a parked goal or at a gate with `hold`, while another goal has them.

pefleet never closes the terminal of an agent that it took over, because other things of yours may be in there. `clean` removes the worktree and leaves the agent running. If you `reset` the goal after that, rename or close the agent first. Otherwise the goal is parked, because the agent has lost its directory.

If `adopt` is killed in the middle, the agent may have its new name while the goal is not in the queue. Run it again with `--agent pf-<goal ID>`, or rename the agent.

To go back, remove the goal first, and then give the agent its old name. In the other order, a daemon could find the goal without a worker and start one. `adopt` and `rm` print the command for your case.

```bash
pefleet rm search
herdr agent rename pf-search searcher    # or --clear, if it had no name
```

`rm` refuses a running goal. Use `done` first then. It also deletes `$PEFLEET_HOME/goals/<goal ID>/`, so save what you need from there. The branch and the worktree stay as they are.

## Stall detection

pefleet measures how long a running worker has been silent. It uses the newest timestamp in the **transcript**, the session file that Claude Code writes, including those of subagents. `list` shows this time under QUIET.

| Worker | Counts as a **stall** after |
|---|---|
| Idle, without a declaration | `PEFLEET_IDLE_GRACE_SECS` of silence |
| Looks busy | `PEFLEET_STALL_SECS` of silence |
| Waits for a command, idle or busy | `PEFLEET_STALL_COMMAND_SECS` of silence |
| Looks busy, and waits for an answer of the model | `PEFLEET_STALL_COMMAND_SECS` of silence |

A stalled worker gets one **nudge**, a message asking it to carry on. Each request allows a single nudge, and the message about a declaration made too early counts as one. If the worker needs a second nudge, the goal is parked. A worker that waits for an approval or an answer gets no message and is parked at once.

- A worker counts as waiting for a command when the transcript has a tool call without a result, or a background command that has not ended, and a process started by the agent is alive. `list` then shows `waiting for a command (Bash)`, or `(in the background)`, once the silence exceeds the limit that would otherwise apply.
- pefleet cannot tell a slow command from one that never ends. `PEFLEET_STALL_COMMAND_SECS` is the limit for both.
- Another agent that the worker has started in the background counts in the same way, without a process to look for. Until it ends, a declaration does not count either.
- A server that a worker starts in the background and leaves running also counts as a running command. If such a worker then stalls, it is noticed only after `PEFLEET_STALL_COMMAND_SECS`.
- A worker can still look busy after its last reply. Its declaration counts once the transcript has been silent for `PEFLEET_IDLE_GRACE_SECS`, with no open tool call and no command in the background.
- Claude Code writes an answer of the model to the transcript late, so a long one leaves it silent. A busy worker counts as waiting for the model when the last thing in its transcript is a request without an answer. `list` then shows `waiting for the model`. If the connection hangs and Claude Code does not notice, you learn of it only after `PEFLEET_STALL_COMMAND_SECS` and a nudge, or at the timeout.
- Claude Code before 2.1.300 does not record its requests. With such a version, raise `PEFLEET_STALL_SECS` if your goals often need long answers.
- Without a transcript, QUIET shows `?`. pefleet then only notices workers that stay idle. The timeout covers a worker that looks busy but is stuck.

The timeout applies to each step, and starts again with each new request and with `continue`.

## Terminals and agents

`PEFLEET_BACKEND` chooses the terminal: `herdr` (default), `rex` or `tmux`. A goal can have its own, with `add --backend rex` or `"backend": "rex"` in `queue.json`. Goals on different terminals can run side by side. The backend is written to the goal at launch, so changing the setting later does not affect workers that already exist.

| | Herdr | Rex | tmux |
|---|---|---|---|
| The worker's place | A workspace labeled `pefleet:<id>`, listed under the one of its repository | A session labeled `pefleet:<id>`, with the worker as its only block | A session called `pf-<id>` on a tmux server of pefleet's own |
| `PEFLEET_AGENT_KIND` | Passed to `herdr agent start --kind` | The command to run | The command to run. It has to be `claude` |
| Which agents can work | Those Herdr supports | Those that report their state to Rex | Claude Code only. `add` refuses others |
| Notifications | Herdr's own | The desktop: `osascript` on macOS, `notify-send` elsewhere | As with Rex |

None of them opens a new place in front of what you are looking at.

Under Rex, pefleet reads the worker's state from `program_status`. An agent that is running but has reported no state counts as blocked, and its goal is parked. Claude Code is the only agent checked.

To handle notifications yourself, set `PEFLEET_NOTIFY` to a program. It gets the title and the body as two arguments. The value must be a single command name or path, without arguments of its own. It is cut off after 5 seconds, so let it do in the background what can take longer. The terminal used for notifications comes from `PEFLEET_BACKEND`, even for a goal with a different backend.

### Workers in tmux

tmux does not know what an agent does, so pefleet asks Claude Code. It starts the worker with `--settings` and a file with hooks, which report each request, the end of each turn and the last message. Your own settings and hooks stay in force. Whether the worker sits at a dialog comes from `claude agents --json`. pefleet never guesses from the text on the screen. If one of the two sources is missing, for example because hooks are switched off, the worker counts as blocked and its goal is parked.

pefleet checks both versions before it opens a session. Claude Code has to be 2.1.335 or later, because that is the first version with a hook for a turn that somebody interrupts. (`claude agents --json` exists since 2.1.145.) tmux has to be 3.2 or later. `PEFLEET_AGENT_ARGS` and `agent_args` cannot contain `--settings`.

Each `PEFLEET_HOME` has a tmux server of its own, so goals with the same ID in two queues do not meet, and your own sessions are never touched. The server does not read your `tmux.conf`. `PEFLEET_TMUX_CONF` can name a file for it, which is read when the server starts.

To look at a worker, take the command from the log. pefleet writes it there each time it starts a worker:

```text
INFO search: to look at the worker: tmux -L pefleet-3f9a1c07 -f /dev/null attach -t '=pf-search'
```

- Leave with `Ctrl-b d`. The worker goes on.
- If you scroll back in the window (copy mode) when the next request comes, pefleet ends that mode. The request would not reach the agent otherwise.
- The command names the configuration file because it starts the server if there is none. Without it, that server would read your `tmux.conf`.
- From inside another tmux, put `env -u TMUX` before the command.
- `tmux -L pefleet-3f9a1c07 ls` lists all workers of this queue. The name of the server and that of the session are also in the `workspace` of the goal in `queue.json`.
- The window keeps 200 columns and 50 lines, whatever the size of yours.
- If a worker has ended, its session stays with its last words until a new worker starts or the goal is cleaned up. While you look at a session, `clean` can close it.

A few things are different from the other terminals:

- A worker gets the environment of the pefleet that starts it, usually that of `pefleet run`, with what `pefleet.conf` exports. It does not get that of a new login shell. If an agent started that pefleet, variables that begin with `CLAUDE_` are left out, except `CLAUDE_CONFIG_DIR`, because most of them describe the session of that agent. If you set such a variable yourself, for example to choose a provider, start pefleet from your own shell, or put the variable into the settings of Claude Code. A variable that was there when the tmux server started, and is not set any more, stays until the server ends.
- If `TMUX_TMPDIR` is set, it has to be the same for every call of pefleet, and for you.
- Without `clean`, workers of finished goals stay on a server that you may never see. Goals without a worktree have nothing to clean up, so end their sessions yourself.

## Gate verdicts from other tools

A review tool can approve or reject a gate by writing a file. pefleet does not know or call any particular tool.

1. Read which gates are waiting. `gates` prints one JSON object per line:

   ```bash
   pefleet gates
   ```

   ```json
   {"goal":"search","gate":"design-review","since":1795400000,"note":"read notes/search.md","hold":false,"branch":"pefleet/search","worktree":"/path/to/your/repo.worktrees/search","commit":"3f2a...","errand":false,"conditions":null,"ask_person":false}
   ```

2. Write the verdict to a file in `$PEFLEET_HOME/verdicts/`. Use another name first, then rename it to `*.json` with `mv`, so that pefleet never reads half a file.

   ```json
   {"goal": "search", "gate": "design-review", "since": 1795400000, "verdict": "reject",
    "feedback": "The note does not say how the index is updated", "to": "design", "source": "example-review"}
   ```

3. The next round applies it. While `errand` is `true`, an approval waits until the [errand](#watching-goals-that-wait) has ended.

`conditions` is `null`, or says what became of the [conditions of the gate](#gates-that-open-by-themselves). Leave out goals whose `conditions.state` is `due` or `asking`: pefleet is still asking, and perhaps nobody is needed. With `person`, `why` is the reason, and `name` the condition that gave it. `ask_person` is `true` if no gate of the goal opens by itself.

| Key | Meaning |
|---|---|
| `goal`, `gate`, `since` | Which stop the verdict is for. Copy them from `gates`. Required |
| `verdict` | `approve` or `reject`. Required |
| `feedback` | What to fix. Required for `reject` |
| `to` | The work step to go back to. Defaults to the one before the gate |
| `source` | Who decided. Kept in the queue and the log |

A verdict has the same effect as the `approve` and `reject` commands. Applied files move to `verdicts/applied/`. A file that is malformed, or is for another gate or an earlier stop at the same gate, changes nothing. It moves to `verdicts/ignored/`, with the reason in a `.reason` file next to it.

Any program that can write to this directory can pass a gate, and its feedback goes into the worker's prompt. Decide in your adapter whose verdicts to forward.

[examples/verdict-adapter.sh](examples/verdict-adapter.sh) is an adapter for a made-up review tool. For a real one, change the part that reads the result.

## Reference

### Commands

| Command | What it does |
|---|---|
| `init` | Create an empty queue |
| `add <id> <prompt> [options]` | Add a goal |
| `adopt <id> <prompt> [options]` | Take over work that exists already. See [Taking over existing work](#taking-over-existing-work) |
| `list` | Show all goals. If no daemon runs although there is something to do, it says so on the standard error |
| `check` | Validate `queue.json`, and print the directory with the state and what of yours [takes the place](#what-wins) of something of the project |
| `doctor` | Say what is missing here for a goal to run, and how to repair it. See [`check` or `doctor`?](#check-or-doctor) |
| `next` | Print the goals that could start or resume now, in this order and without starting them. It does not matter whether a slot is free |
| `start` | Start [the daemon](#the-daemon) in the background. It runs rounds until every goal is done |
| `run` | The same in the foreground |
| `tick` | Run a single round |
| `stop` | Stop the daemon, and wait up to 10 seconds for its end. Workers and the queue stay |
| `gates` | Print the goals waiting at a gate as JSON |
| `top --from FILE [--still]` | Show the state of a queue on the whole screen. See [The queue on the whole screen](#the-queue-on-the-whole-screen) |
| `state [--span 3h] [--work]` | Print everything about the queue as one JSON object. See [The whole queue for other programs](#the-whole-queue-for-other-programs) |
| `times [id] [--tokens] [--json]` | Show how long goals have spent working and waiting, for each step with an ID. See [Where the time goes](#where-the-time-goes). With `--tokens`, show what they have used. See [Tokens](#tokens) |
| `wait [--json] [--timeout-min N]` | End as soon as something needs attention, and print what is new since the last call. See [Letting an agent look after the queue](#letting-an-agent-look-after-the-queue) |
| `allow [VERSION]` | Show what the project brings for pefleet, or what is new in it, and use it if you agree. With the full version that was shown, it does not ask. See [Sharing with a team](#sharing-with-a-team) |
| `approve <id>` | Approve a gate. Refused during an errand |
| `ask-person <id>... \| --all` | From now on, no gate of these goals [opens by itself](#gates-that-open-by-themselves). There is no way back |
| `opened [--since 12h\|2d\|"YYYY-MM-DD HH:MM"] [--json]` | Show [which gates opened](#what-has-opened) without a person, the newest last |
| `reject <id> <feedback> [--to STEP]` | Send a goal at a gate, or a parked one, back to a work step, and cancel its errand. `-` reads the feedback from standard input |
| `continue <id> [text]` | Resume a parked goal |
| `accept <id>` | Accept a parked goal that now meets its conditions |
| `urgent <id> [--off]` | Put a goal first, also if no slot is free, or no longer. Only for a person to decide. See [Putting a goal first](#putting-a-goal-first) |
| `change <id> [options]` | Change what a goal waits for, its prompt, its steps or its place in the queue. See [Changing a goal in the queue](#changing-a-goal-in-the-queue) |
| `done <id>` | Mark a goal as done, whatever its state. Cancels an errand and a check |
| `reset <id>` | Set a goal back to pending at its first step. Cancels an errand and a check |
| `rm <id>` | Remove a goal that is not running and has no errand, and whose check has ended. Its directory under `goals/` is deleted |
| `clean [id...]` | Remove the worktrees of finished goals |
| `orchestrate [words...]` | Start or resume the session in which you [talk to an agent about the queue](#talking-to-an-agent-about-the-queue). The words are arguments for Claude Code |
| `extension run NAME\|./FILE [options]` | [Try a check or a watcher](#checks) and say what pefleet would do with its answer. `--watch` takes it for a watcher, `--goal ID` tries it on a goal, `--base REF` compares with another commit (not with `--goal`), and `--for-real` lets it change what it says it changes |
| `help` | Show the usage |
| `--version` | Print the version |

Options of `add`:

| Option | Meaning |
|---|---|
| `--after a,b@STEP` | Dependencies, separated by commas. Repeatable |
| `--resources r,s` | Resources, separated by commas. Repeatable |
| `--steps-file JSON` | File with the steps |
| `--pipeline NAME` | Take the steps from `pipelines/NAME.json` in `$PEFLEET_HOME`, from the [project](#sharing-with-a-team), or from those that come with pefleet. Same format as `--steps-file`. The steps are copied, so later edits do not affect the goal until you use [`change --pipeline`](#other-steps) |
| `--artifact PATH` | A file that must exist at the end. Repeatable |
| `--timeout-min N` | Timeout in minutes |
| `--cwd DIR` | Working directory. Defaults to the top of the main checkout. A relative path starts where you are. In another worktree, it stands for the same directory in the main checkout, unless `PEFLEET_WORKTREE=0` |
| `--base REF` | Starting point of the branch |
| `--branch NAME` | Branch of the goal. Defaults to `pefleet/<goal ID>`. If the branch exists, the goal continues from it. Two unfinished goals cannot use the same branch, and the worktree of a finished goal has to be removed with `clean` first |
| `--agent-args ARGS` | Extra arguments for the agent of this goal, such as `--model opus`. They follow `PEFLEET_AGENT_ARGS` |
| `--copy PATH` | Untracked file or directory to copy. Repeatable |
| `--setup CMD` | Setup command. An empty string turns setup off |
| `--backend herdr\|rex\|tmux` | Terminal for this goal |
| `--ask-person` | No gate of this goal [opens by itself](#gates-that-open-by-themselves) |
| `--first`, `--ahead-of ID` | Put it ahead of all others, or of this one. See [Changing a goal in the queue](#changing-a-goal-in-the-queue) |

The values of a repeatable option add up: `--after a --after b` is the same as `--after a,b`. Any other option that is given twice is refused, also by `adopt` and `reject`.

#### `check` or `doctor`?

| | `check` | `doctor` |
|---|---|---|
| The question | Is the queue valid, do the files and terminals it names exist, and are its checks executable? | Can a goal run here and now? |
| It looks at | `queue.json`, pipelines, prompts, checks and watchers | All of that, and the terminal, the agent, git, the starting point and target branch of each goal, the programs that its checks need, and the daemon |
| Use it | After an edit, also in a script or on a machine without a terminal for workers | Before the first `start`, where you will start it |

`doctor` changes nothing and starts no agent and no server. It ends with 1 if something would stop a goal, and with 0 otherwise.

- What stops every goal comes first, then what stops only some, with their IDs. A program that only a pipeline in `$PEFLEET_HOME/pipelines/` needs is mentioned if it is missing. One that nothing here needs is never mentioned.
- It looks at what the unfinished goals use. Without any, it looks at what the first one would get from the settings.
- It cannot know whether the agent is logged in, trusts the directory and has enough permissions. It says where to look.
- The terminal starts the agent, and may find another installation than `doctor` does. Compare the path in the output if you have several.
- It calls `gh auth status` if a goal or a pipeline of your own needs the GitHub CLI. That asks GitHub, and it fails if the account in use has trouble on any host.
- If a setting is invalid, it prints only that, like every other command. Repair it first.

### queue.json

To change what a goal waits for, its prompt, its steps or its place, use [`change`](#changing-a-goal-in-the-queue). For anything else, you can edit `.pefleet/queue.json` directly. Stop the daemon first, so that your editor does not overwrite its changes, and run `pefleet check` afterwards. [examples/queue.sample.json](examples/queue.sample.json) shows a complete queue.

| Key | Meaning |
|---|---|
| `id` | Up to 29 lowercase letters, digits and hyphens, starting with a letter |
| `prompt` | The request. In a goal with steps, it comes before the request of each step |
| `cwd` | Working directory. The worktree is made from the repository it is in |
| `after` | Array of dependencies: `"<id>"` or `"<id>@<step>"` |
| `resources` | Array of resource names |
| `base` | Ref the branch starts from |
| `branch` | Branch of the goal. Without it, pefleet records the default name here at launch |
| `agent_args` | Extra arguments for the agent of this goal, separated by spaces |
| `timeout_min` | Timeout in minutes. Defaults to `PEFLEET_TIMEOUT_MIN` |
| `done_when.artifacts` | Array of files that must exist, relative to the directory the worker starts in. Ignored if the goal has steps |
| `copy` | Array of untracked paths to copy, relative to the top of the repository |
| `setup` | Setup command. Replaces `PEFLEET_WORKTREE_SETUP`. An empty string turns setup off |
| `backend` | `herdr`, `rex` or `tmux`. Defaults to `PEFLEET_BACKEND` and is fixed at launch |
| `steps` | Array of steps. Without it, the goal is a single step |
| `status` | See [Goal status](#goal-status) |

pefleet adds keys of its own while it works. These are the ones worth knowing when you look into a goal:

| Keys | Meaning |
|---|---|
| `worktree`, `repo`, `workdir` | The worktree, the main checkout, and the directory the worker started in |
| `base_commit`, `base_ref` | The starting point and where it came from |
| `target` | The branch the work is meant for, settled when the worktree is created. Empty if there is none |
| `adopted` | When the goal was taken over, and the worktree and the agent that came with it |
| `copied`, `copy_skipped` | Untracked paths that were copied, and those that were not, with the reason. Each has at most 100 paths that a pattern has named |
| `setup_run` | The last setup: command, where it was set, result, exit code, duration, log |
| `workspace`, `pane`, `agent` | Handles of the worker in its terminal |
| `step`, `reached` | Position of the current step (from 0), and the commit at which later steps were reached. `done` removes steps that the goal did not get back to after a rejection |
| `released` | `true` at a gate with `hold` that the goal reached without its resources |
| `urgent_at` | When a person marked the goal as [urgent](#putting-a-goal-first). Absent if it is not |
| `passed` | How often you have put another goal [ahead of this one](#changing-a-goal-in-the-queue). Absent once it has started |
| `attempts`, `warnings` | How often each step was started, and checks that failed with `on_fail: warn` |
| `check_run`, `check_moves` | The check that waits or runs, or that has not ended yet although nobody needs its answer (`cancelled`). How often the work changed while it was checked |
| `times` | How long the goal has spent where. See [Where the time goes](#where-the-time-goes) |
| `usage` | The requests that the worker was given, with their steps, and what was used for them once the goal is done. See [Tokens](#tokens) |
| `errand`, `errands` | The errand the worker is on, and all errands with their keys and results |
| `watching`, `watched_at` | What the watchers found at this stop, and when they last ran |
| `feedback`, `approvals` | Rejections and approvals, with who decided. If it was [conditions](#gates-that-open-by-themselves), also the commit and what they said |
| `conditions` | Where the conditions of the gate are: `due`, `asking` or `person` |
| `ask_person` | `true` if no gate of the goal opens by itself |
| `park_reason`, `done_ready_at` | Why the goal was parked, and when it was found to meet its conditions after that |
| `transcript`, `nudged_at` | The transcript in use, and the time of the nudge |

Beside `goals`, the key `opened` keeps what `pefleet opened` shows of goals that were removed. Nothing ever shortens it.

### Where the state is

In a git repository, there is one queue: `.pefleet` in the main checkout, or the place that `git config pefleet.home` names. pefleet works as if you had started it at the top of the main checkout, and only the paths that you type start where you are.

So `pefleet list` shows the same from a subdirectory and from any worktree, and a goal means the same wherever you add it. `pefleet check` prints the directory in use. In this README, `$PEFLEET_HOME` stands for that directory, also if you have not set the variable.

To keep the state elsewhere, say so once per repository. A relative path starts at the main checkout:

```bash
git config pefleet.home ../notes/pefleet
```

- Only the configuration of the repository itself counts, not the global one and not a file that it includes.
- `PEFLEET_HOME` in the environment wins over all of this. A relative path starts at the current directory then, as do the paths in the settings and the default for `--cwd`. The same goes for `./.pefleet` outside of a repository.
- A `.pefleet` with a queue in a subdirectory or in another worktree is not used, because it could be a copy. If you are in that directory or below it, pefleet mentions it. If there is no other queue, pefleet stops and says how to go on with that one.
- A bare repository has no main checkout, so set `pefleet.home` to an absolute path there, and call pefleet from one of its worktrees. The same goes for the other worktrees of a repository that was made with `--separate-git-dir`. A submodule is a repository of its own.
- If `pefleet.conf` names files of the state, such as the queue, begin their paths with `$PEFLEET_HOME`. Another relative path starts somewhere else when that variable is set, as it is for checks and setup commands that call pefleet.
- pefleet runs programs from this directory: `pefleet.conf` is a script, and checks are in `extensions/`. So it must not be part of the repository. Files for a team belong into [`.pefleet-project`](#sharing-with-a-team). If git tracks anything in it, or the directory itself as a link or a submodule, every command except `stop` refuses to work. The message says how to take it out of git, or how to keep your queue elsewhere. If you have read what is in the directory and want to use it, set `PEFLEET_HOME` to it. Then pefleet does not ask git.
- The directory can also become part of the repository while the daemon runs, through a pull or the landing of a goal. So the daemon asks git again in every round and before it uses your files. If git tracks anything in the directory by then, the daemon starts nothing more with these files, sends one notification and ends. The goals wait where they are. Only a request that a watcher or `continue` was just sending is given up, and you are told. `pefleet check` says what you can do. After that, look into `.pefleet`, and start the daemon with `pefleet start`. A check that was running begins again.
- While another git command changes the main checkout, the daemon waits for it, as do `tick`, `accept` and `continue` before they use your files, because git lists new files only at the end. This includes a `git commit -a` whose editor is open. If it takes longer than a minute, pefleet tells you.
- `pefleet stop` also works if the directory is part of the repository. It refuses only if git tracks `daemon.pid` or `daemon.lock`, which say what process to stop, or the directory itself as a link or a submodule. The daemon ends by itself then, at the latest in its next round.
- git does not know where every file comes from. If a pull breaks off, or you use `git reset` to leave somebody's branch, files can stay behind that git does not track, and pefleet would use them. Look into `.pefleet` then. And do not start pefleet while a pull is running, because the first look at a command's start does not wait for git.
- Checks and setup commands get `PEFLEET_HOME`. If one of them changes the main checkout and calls pefleet after that, that call does not ask git.
- Outside of a repository, pefleet cannot tell where `./.pefleet` comes from. If you have unpacked an archive that contains one, read it first.

### Settings

Set these as environment variables, or in `$PEFLEET_HOME/pefleet.conf`. That file is a bash script that pefleet runs at startup, so restart the daemon after a change.

A plain `NAME=value` in `pefleet.conf` overrides the environment. Write `: "${NAME:=value}"` if the environment should win. `PEFLEET_HOME` itself can only be set in the environment. A project can bring [values for some of them](#settings-of-a-project), which count where you have set nothing. Relative paths start at the top of the main checkout.

| Variable | Default | Meaning |
|---|---|---|
| **General** | | |
| `PEFLEET_HOME` | `.pefleet` in the main checkout | [Where pefleet keeps its state](#where-the-state-is) |
| `PEFLEET_QUEUE` | `$PEFLEET_HOME/queue.json` | The queue |
| `PEFLEET_LOG` | `$PEFLEET_HOME/pefleet.log` | The log |
| `PEFLEET_VERDICT_DIR` | `$PEFLEET_HOME/verdicts` | Where other tools put gate verdicts |
| `PEFLEET_PROJECT` | `1` | Use what the [project brings for pefleet](#sharing-with-a-team), once you have allowed it. With `0`, it is ignored |
| `PEFLEET_MAX_PARALLEL` | `2` | How many goals run at the same time. Steps with `past_limit` and one [urgent](#putting-a-goal-first) goal can begin beyond that. With `0`, no goal starts or resumes |
| `PEFLEET_MAX_ERRANDS` | `2` | How many errands are open at the same time. With `0`, watchers still run, but no worker gets an errand |
| `PEFLEET_TICK_SECS` | `20` | Seconds between rounds |
| `PEFLEET_WATCH_SECS` | `300` | Seconds between two looks of the watchers at a goal. `0` means every round |
| `PEFLEET_TIMEOUT_MIN` | `60` | Default timeout in minutes |
| `PEFLEET_WAIT_HUMAN` | `1` | Keep the daemon running while goals wait for a person |
| `PEFLEET_PLACES` | empty | How many goals can hold a resource at the same time, as in `suite=2 build=3`. Those that are not named have one place. Not for things that exist once, such as a port or a database. See [Several places](#several-places) |
| `PEFLEET_PARK_HOLDS` | `1` | Parked goals keep their resources |
| `PEFLEET_EXTENSION_TIMEOUT_SECS` | `60` | Time limit of one check, watcher or condition in seconds. `0` means no limit |
| `PEFLEET_APPROVE_IF` | `1` | Let conditions [open gates](#gates-that-open-by-themselves). With `0`, every gate waits for a person |
| **Terminal and agent** | | |
| `PEFLEET_BACKEND` | `herdr` | Terminal for the workers: `herdr`, `rex` or `tmux` |
| `PEFLEET_AGENT_KIND` | `claude` | The agent. See [Terminals and agents](#terminals-and-agents) |
| `PEFLEET_AGENT_ARGS` | empty | Extra arguments for the agent, separated by spaces |
| `PEFLEET_CLAUDE` | `claude` | Claude Code, as `orchestrate` calls it. Workers are started with `PEFLEET_AGENT_KIND` |
| `PEFLEET_ORCHESTRATE_NAME` | empty | Name of the session that `orchestrate` starts. Empty means `pefleet: ` and the directory of the project |
| `PEFLEET_NOTIFY` | empty | Program that shows a notification. Empty uses the default of the terminal |
| `PEFLEET_VERIFY_SECS` | `15` | Seconds to wait for a status change, or in tmux for a report of the agent, after sending a prompt |
| `PEFLEET_READ_LINES` | `400` | Lines of output to search for the declaration |
| `PEFLEET_REX_READY_SECS` | `60` | Rex: seconds to wait until a started agent accepts input |
| `PEFLEET_REX_ENTER_DELAY` | `1` | Rex: seconds between writing a prompt and pressing Enter |
| `PEFLEET_TMUX_SERVER` | empty | tmux: name of the server for new workers, as for `tmux -L`. Empty means a name made from `PEFLEET_HOME`. `default` is refused |
| `PEFLEET_TMUX_CONF` | empty | tmux: configuration file of that server. Empty means none |
| `PEFLEET_TMUX_READY_SECS` | `60` | tmux: seconds to wait until a started agent accepts input |
| `PEFLEET_TMUX_ENTER_DELAY` | `0.3` | tmux: seconds between pasting a prompt and pressing Enter |
| **Worktrees** | | |
| `PEFLEET_WORKTREE` | `1` | Create a worktree for each goal |
| `PEFLEET_WORKTREE_ROOT` | empty | Where worktrees go. Empty means `<repository>.worktrees` next to the repository |
| `PEFLEET_BASE` | `HEAD` | Where goals start from, unless they have a `base` or an `after` |
| `PEFLEET_BRANCH_PREFIX` | `pefleet/` | Prefix of the branch names |
| `PEFLEET_MERGE_AFTER` | `1` | Start a goal with several `after` entries from a merge of their results |
| `PEFLEET_REQUIRE_COMMIT` | `1` | A goal is not complete while its worktree has uncommitted changes |
| `PEFLEET_WORKTREE_COPY` | empty | Untracked paths to copy, separated by colons |
| `PEFLEET_WORKTREE_SETUP` | empty | Setup command |
| `PEFLEET_SETUP_TIMEOUT_SECS` | `600` | Time limit of the setup in seconds. `0` means no limit |
| **Stall detection** | | |
| `PEFLEET_IDLE_GRACE_SECS` | `120` | Seconds of silence before an idle worker counts as stalled |
| `PEFLEET_STALL_SECS` | `300` | Seconds of silence before a busy worker counts as stalled. `0` turns this off |
| `PEFLEET_COMMAND_WAIT` | `1` | Tell a worker that waits for a command or the model apart from a stalled one |
| `PEFLEET_STALL_COMMAND_SECS` | `1800` | Seconds of silence before waiting for a command or the model counts as a stall. `0` means no limit |
| `PEFLEET_TRANSCRIPT` | `1` | Measure silence from the transcript, and read the [tokens](#tokens) from it |
| `PEFLEET_TRANSCRIPT_ROOT` | `~/.claude/projects` | Where Claude Code keeps its transcripts. With `CLAUDE_CONFIG_DIR` set, `projects` in that directory |
| `PEFLEET_TRANSCRIPT_TAIL` | `200` | Lines to read from the end of a transcript |

For settings that are on or off, `1` means on and `0` means off.

## What has been tested

The real runs below were made with `pefleet.sh`, the bash script that pefleet was up to v0.3.0. The program in Rust passes the same stub tests, and it drives the work on this repository on Herdr, on macOS. The runs below have not been repeated with it one by one.

- **Stub tests:** the test suite covers the features above, and what depends on the terminal on all three backends. It uses stand-ins for the terminals and the agent, so it says nothing about how the real ones behave.
- **Real runs on Herdr with Claude Code:** steps, gates, approval, completion after park, starting at a reached step, and stall detection. Each was tried once, on macOS, before the prompts were translated into English. With the English prompts, one goal with two work steps and a gate has run to the end.
- **Real runs on Rex with Claude Code:** with the English prompts, each tried once or twice, on macOS: steps, a gate, approval, rejection with feedback, waiting for a slow command, a question to a person and `continue`, `clean`, and a goal on Herdr next to a goal on Rex.
- **Real runs in tmux with Claude Code, with the program in Rust on macOS, each tried once:** one goal with two work steps and a gate, from `add` to `done` under `pefleet run`. Also the trust confirmation and `continue` after it, a request with many special characters, a question to a person, `continue` while the question was still open (nothing was typed), a draft in the input line, a request while the pane was in copy mode, and `clean`.
- **Real runs of the newer features, on Herdr and Rex:** a check that sent the worker back and passed after the fix, a step that pushed to a local remote, a pipeline with a prompt file and rules, and a wait for a background command. On Herdr only: a setup command, a branch name and a model set for one goal, a step that ended on another branch, and a check that only warns. On Rex only: a nudge for an agent that stopped without a declaration, a check that asked for a person, and a check that ran into its time limit. Each was tried once or twice, on macOS.
- **One real run of `full-pr`, when it was still called `overnight`, on Herdr on macOS:** a small command-line program, from the requirements to two stacked pull requests, then a rejection back to `impl` and the same way again. The remote was local, and a script took the place of the GitHub CLI. The checks `github/pr` and `github/screenshots` have been tried on their own with pull requests on GitHub, without changing them.
- **Real run of watchers and errands, on Herdr on macOS:** one goal, with a watcher that looked for conflicts with a local branch. The worker resolved a conflict and then did what a `watch_checks` entry asked for. An errand went on after the daemon was killed, another was cancelled by a rejection, and a done goal got one too. `approve`, `rm` and `clean` were refused during an errand.
- **Real run of `github/conflicts` and `github/ci`, on Herdr on macOS:** one goal with two stacked pull requests. The remote was local, and a script took the place of the GitHub CLI. The worker asked for a decision about one conflict, carried the solution of the next one up the stack, and fixed a check that failed because of somebody else's commit. Each watcher has also been run on its own for public pull requests on GitHub, without changing them.
- **Real run of `adopt`, on Herdr on macOS:** an agent that was started by hand, taken over at a gate with its worktree. It kept its conversation and its transcript was found. An errand, a rejection, an approval, `clean` (the agent kept running), `rm` and the way back to the old name worked too.
- **The two skills, on macOS:** each with one request to a fresh agent, pefleet 0.5.0 and a throwaway queue, with the stand-ins in place of the terminal and the workers. Neither has been tried with real workers, and waiting for events over a longer time has not been tried.
- **The package for Ubuntu and Debian:** installed, updated while a daemon ran, and removed, in containers with Ubuntu 22.04 and 24.04 on arm64, with a stand-in for Herdr and the agent. On Debian 13, only installed and removed.
- **Never tried for real:** a daemon that was started outside of Herdr, or whose terminal was closed, `orchestrate` in a terminal, `adopt` without an agent, watchers and errands on Rex and in tmux, a request to a worker in tmux that is still busy, errands with pull requests on GitHub, `quick-pr`, `full-trunk` and `quick-trunk`, a gate that opened by itself, closing stale drafts, gate verdicts from a real review tool, and Linux.

## Known limits

- A goal is parked as soon as its worker asks for an approval. Claude Code in auto mode can refuse such a request by itself after a while, and the worker goes on. If it finishes, `accept` moves the goal on.
- The first agent in a repository stops at the folder trust confirmation of Claude Code, and the goal is parked. In our runs, confirming it once covered all later worktrees of that repository.
- There is no adapter for a real review tool.
- Nobody is reminded about a goal that has waited for a person for a long time, except by `wait --timeout-min`, and there is no limit to that wait.
- `wait` learns from the log. If pefleet is killed in the moment between a change of the queue and its line in the log, `wait` does not report that change. The goals that wait for a person are in its event `timeout` and in `list` all the same.
- A goal that started at a reached step does not get later changes or rejections of the goal it builds on.
- Merge conflicts between earlier goals are left to a person.
- A goal parked in `suite` or `land` keeps other goals from running all tests and from landing, unless `PEFLEET_PARK_HOLDS=0` or `suite` has another place. Goals for different repositories in one queue wait for each other there too.
- `land` stops if the trunk is checked out in a worktree other than the main checkout.
- A worker that wants to can open a gate, for example with `pefleet approve`, or by moving the trunk, with which [`gate/docs` and `gate/small`](#shipped-conditions) compare. Nothing here stops an agent that works against you.
- If a gate opens by itself just before you type `approve`, and the next step is a gate too, you approve that one. The answer of `approve` names the gate.
- That a goal has no branch to land on comes up only after the approval.
- If `trunk/land` is cut off while git updates your checkout, for example by `PEFLEET_EXTENSION_TIMEOUT_SECS` in a very large repository, some files can be new while the branch is not. They look like changes of yours. `git status` shows them. Restore them, remove `.git/index.lock` if it was left behind, and use `accept`.
- All rounds stop while a setup command, a check, a condition or a watcher runs. Once the watchers of a round have taken longer than `PEFLEET_TICK_SECS`, the goals that are left wait for the next round.
- Nobody is told when the watchers for GitHub cannot ask it for a long time, or when a check never finishes. See [Shipped watchers](#shipped-watchers).
- There is no limit to the number of errands of a goal. While a conflict waits for your decision, each new commit on the base leads to another errand, and a worker that keeps pushing fixes that do not work gets one for each push. An approval does not end this, but `clean` does.
- A file that you leave uncommitted in a worktree counts against the worker's errand, as it does in a step.
- pefleet cannot see that you are typing in the terminal of a worker at a watched gate. An errand can arrive in the middle.
- What you leave in the input line of a worker is sent together with the next request. In tmux, the log has a warning when that happens.
- In tmux, a worker whose state nobody knows is parked as if it were waiting for an approval or an answer, even if there is no dialog.
- In tmux, a worker also counts as gone if the socket of the server was deleted, or if the server has been hanging for a long time. Look for the old worker before you use `continue` if you did not expect it to be gone.
- `adopt` cannot see whether the agent has something in its input line, or has started another agent in the background.
- If an agent that was taken over was started in another directory, its transcript is not found. Stalls are then noticed as described for workers without a transcript, and `review/ran` cannot pass.
- Without worktrees, `clean` has nothing to remove, so a done goal is watched until `rm` or until its worker is gone.
- A command that never ends looks the same as a slow one.
- `orchestrate` knows a session by its name alone. Two projects in directories of the same name need a setting.
- If you call `orchestrate` twice within a few seconds, the second call may not see the first session yet. Then there are two sessions, or two processes in the one that was resumed, which can lose messages. Close one of them.
- `orchestrate` resumes only a session that was started in the directory where it would start one now. With `PEFLEET_HOME`, or outside of a repository, that is the current directory.
- With `PEFLEET_TRANSCRIPT=0`, `orchestrate` does not find a session that has ended, and starts a new one.

The end of [docs/PATTERN.md](docs/PATTERN.md) has more on these.

## Files

```text
crates/pefleet-kernel/       the rules: what happens to a queue of goals
crates/pefleet/              the program around them. Its tests/layers.rs says which module may use which,
                             and tests/outside/ has tests for the whole program
spec/                        the rules as data, for any implementation
extensions/                  checks, watchers and conditions for gates that come with pefleet
pipelines/, prompts/         pipelines and their requests
claude-plugin/               the skills for Claude Code
.claude-plugin/              makes this repository a place to install them from
docs/PATTERN.md              the design and its reasons
docs/ARCHITECTURE.md         the layers of the program, and where something new goes
CONTRIBUTING.md              how to report a problem, how to build and test, and what a change needs
SECURITY.md                  how to report a vulnerability, and what counts as one
CLAUDE.md                    what an agent has to know before it changes pefleet. AGENTS.md is a link to it
CHANGELOG.md                 what is new in each version
changelog.d/                 what is new since the last one, one file per change
examples/queue.sample.json   a sample queue for a made-up project
examples/verdict-adapter.sh  a sample adapter for a made-up review tool
packaging/                   what a release needs, with the Homebrew formula and the package for Ubuntu and Debian
tests/cargo.sh               runs the tests in Rust, several programs side by side
tests/run.sh                 more tests for the whole program, in bash
tests/extensions.sh          tests for the scripts in extensions/, without pefleet
tests/lib.sh                 what these two share
tests/fake-herdr             stand-in for the herdr CLI and the agent
tests/fake-rex               stand-in for the rex CLI
tests/fake-tmux              stand-in for tmux
tests/fake-claude            stand-in for Claude Code, as a person starts it and as pefleet asks it about workers in tmux
tests/fake-gh                stand-in for the GitHub CLI
tests/fake-ps                stand-in for ps
tests/fake-stty              stand-in for stty
tests/fake-notify            stand-in for the notification program
```

## Changing pefleet

[CONTRIBUTING.md](CONTRIBUTING.md) says how to report a problem, how to build and test pefleet, and what a change needs. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) says how the program is layered.

## The name

The name is "pe", the end of the account name of the maintainer on GitHub, plus "fleet". It is also a play on Ifrit, the spirit of fire, because pefleet and Ifrit sound alike in Japanese.

## License

[MIT License](LICENSE)

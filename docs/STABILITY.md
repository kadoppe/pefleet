# What stays stable

pefleet changes fast, and most of it can change with any version. This page is the short list of what does not, for people whose scripts, checks and pipelines use pefleet. If another page says something else, this one counts.

## What you can rely on

**What is in this table works from 0.10.0 on in every version before 2.0.** 1.0 removes nothing of it. If something gets a better form, the old one goes on working beside it.

| What | What stays |
|---|---|
| [Checks and watchers](EXTENSIONS.md#checks) | The answers `0`, `10`, `20` and `30`, and that everything else means "broken". That the standard output is the message, and that the first line of it is the key if a watcher ends with `10`. The names in the table of [variables](EXTENSIONS.md#variables), and what they stand for, except that the values of `PEFLEET_STEP_APPROVED_BY` can change with the [conditions](#not-yet). The lines [`pefleet-needs:` and `pefleet-changes:`](EXTENSIONS.md#lines-about-the-extension-itself). That an extension runs without standard input, and at the top of the goal's worktree if it has one |
| [Verdict files](GATES.md#gate-verdicts-from-other-tools) | The directory `verdicts/`, the keys `goal`, `gate`, `since`, `commit`, `verdict`, `feedback`, `to` and `source`, and that a file for another stop changes nothing |
| Output for programs | The keys of [`gates`](GATES.md#the-keys-of-gates), of [`wait --json`](OPERATING.md#letting-an-agent-look-after-the-queue), of [`times --json`](REPORTS.md#where-the-time-goes), and of [`state`](REPORTS.md#the-whole-queue-for-other-programs). A key that is listed there is always there, and keeps its meaning and its type. The exceptions are in [Output that can still change](#output-that-can-still-change) |
| [Steps](PIPELINES.md#steps-and-gates) | The keys `name`, `type`, `prompt`, `prompt_file`, `done_when.artifacts`, `resources`, `past_limit`, `checks` (a name, or `run` with `on_fail` and `exclusive`), `timeout_min`, `push`, `any_branch`, `hold`, `note`, `watch` and `watch_checks`, and the [placeholders](PIPELINES.md#prompt-files-and-rules) `{{id}}`, `{{branch}}`, `{{base}}`, `{{target}}` and `{{state}}` |
| Files of your own | That they are in `prompts/`, `rules/`, `pipelines/` and `extensions/` in [`$PEFLEET_HOME`](REFERENCE.md#where-the-state-is), that prompts, pipelines and extensions win over the shipped ones of the same name, and that your [rules](PIPELINES.md#prompt-files-and-rules) are added to the requests |
| [Shipped pipelines](PIPELINES.md#shipped-pipelines-and-checks) | The names `full-pr`, `full-trunk`, `quick-pr` and `quick-trunk`. That `full` begins with a design and `quick` with the implementation, that `pr` ends in pull requests and `trunk` on the branch that the work is meant for, and that nothing lands before its gate was approved. Their steps and requests can change. Copy one if you need it as it is |
| Commands | The ones [below](#commands), with exit code `0` if they did it, and another one if they refused it or failed |
| [Settings](REFERENCE.md#settings) | Their names, also of the documented ones that a shipped extension reads, and what their values mean. A default can change. Of a setting for something under [Not yet](#not-yet), only the name stays. `PEFLEET_GITHUB_RETRY_SECS`, `PEFLEET_GITHUB_ASK_AGAIN` and those that begin with `PEFLEET_GITHUB_MERGE` or `PEFLEET_GITHUB_COMMENT` are not promised at all. One for a single terminal or agent can lose its effect if that program changes |
| [Updating](INSTALL.md#updating) | A newer pefleet goes on with the queue of an older one from 0.4.0 on, whatever state its goals are in. Two things can happen: a goal that was just being given a request can end up parked, and an errand that was just being sent can be given up. Stop the daemon and start it again, and the workers stay. From a version that did not have this page yet, you may have to do more: the [changelog](../CHANGELOG.md) says it at the beginning of each version. The way back to an older version is not promised |

**And one thing that a new version does not do:** delete, push or land by default what the version before has left alone. Such a thing begins switched off. The only exception is `rm`: in versions after 0.13.0, it also [closes the worker and removes the worktree](WORKTREES.md#removing-a-goal) that pefleet has made for the goal, with the files that git ignores, but never the branch, nor a worktree in which it finds other work that is only there, and `rm ID --keep` does what `rm` did before.

### Commands

Each takes the ID of one goal, where it is about a goal.

| Command | What it goes on doing |
|---|---|
| `init` | Creates an empty queue, and never overwrites one |
| `add` | Puts a goal into the queue, with its prompt or `--prompt-file`, and with the options `--after`, `--resources`, `--steps-file`, `--pipeline`, `--artifact`, `--timeout-min`, `--cwd`, `--base`, `--branch`, `--agent-args`, `--copy`, `--setup` and `--backend`, and in versions after 0.16.0 `--agent-kind`, `--pr` and `--fits` |
| `approve`, `reject` with `--to` | Open a gate, or send the goal back with your feedback |
| `continue`, `accept` | Let the worker of a parked goal go on, with a text from you if you give one, or take its work as it is if it meets the conditions |
| `done`, `reset`, `rm` | End a goal, begin it again, or take it out of the queue |
| `clean` | Removes the worktree of a finished goal, with the files that git ignores. It never removes one with changes that are not committed or with files that git does not know. It can refuse for other reasons too, for example because it cannot find out whether the worker is still there |
| `start`, `run`, `stop`, `tick` | Start the daemon in the background or in the foreground, tell it to stop, or do a single round. `run` ends with `0` when nothing is left to do without a person, and in versions after 0.10.0 also after `stop` if it came to its own end. After a signal from somebody else, such as that of Ctrl-C, it ends with another one. `stop` also ends with `0` if none runs, or if the daemon still has to finish something. What becomes of the goals in a round does not change the exit code |
| `check`, `doctor` | End with `0` only if the queue is valid, or if nothing was found that would stop a goal |
| `gates`, `wait` with `--json` and `--timeout-min`, `times` with `--json`, `state` with `--span` and `--work` | Print what is described on their pages, and change no goal |
| `help`, `--version` | Print the commands, or `pefleet` and the version |

## What is no break

- **Something new:** keys, events, values such as another `kind`, options, commands, variables and settings. So ignore what you do not know.
- **Refusing what was ignored or never described,** such as words too many or a misspelled key.
- **A repair** of something that did not do what its page says.
- **A change that another program or a security hole leaves no choice about.** Then the section of that version in the [changelog](../CHANGELOG.md) begins with what you have to do.

## Which number goes up

The headings in the [changelog](../CHANGELOG.md) decide it:

| What the version brings | Example |
|---|---|
| Only something under "Fixed" | 0.14.0 → 0.14.1 |
| Anything under "What you have to do", "Added" or "Changed" | 0.14.1 → 0.15.0 |

So the number in the middle goes up often, and that alone does not mean that you have to do something. If you do, the section of the version begins with "What you have to do". The first number stays at 0: pefleet is a beta, and no 1.0 is planned. That takes nothing away from [what is promised here](#what-you-can-rely-on), which holds in every version before 2.0.

## Not yet

These can still change. They get the promise once they have proved themselves.

- [Conditions](GATES.md#gates-that-open-by-themselves) with `approve_if`, and the way [back to the gate](PIPELINES.md#back-to-the-gate) with `gate_again_min`
- [Pipelines on top of a shipped one](PIPELINES.md#on-top-of-a-shipped-pipeline): `base`, `change`, `insert` and the keys of a change
- [Quick decisions](PIPELINES.md#quick-decisions): the key `quick_decision` of a gate in a pipeline
- [Gates for questions](GATES.md#gates-for-questions): the key `only_if_asked` of a gate in a pipeline, and `card --nothing-open`
- [Asking the worker something](GATES.md#asking-the-worker-something): the command `ask` and what it prints, `?` in `inbox`, and `card --answer`. Also the files with which `inbox` passes on a question
- [Pausing a goal at its gate](OPERATING.md#pausing-a-goal-at-its-gate): the command `pause`, `p` in `inbox`, and what stops while a goal is paused
- When an errand starts a [new worker](EXTENSIONS.md#if-the-worker-is-gone), and what follows from it, with `PEFLEET_ERRAND_NEW_WORKER`
- The [check of issues](ISSUES.md#a-check-of-your-own): what it gets and answers, what `add` makes of it, and what the shipped one looks for. Only the name of the setting `PEFLEET_ISSUE_CHECK` stays
- [Trackers](ISSUES.md#another-tracker)
- [Themes and the focus](CONCEPTS.md#themes-and-the-focus): the command `focus`, and `--theme`
- `wait --follow --json`, its batch envelope and `monitor ack`
- `card` and `inbox`, the [form of a card](OPERATING.md#writing-a-card), what `card --take` [prints](OPERATING.md#reading-an-answer), and `wait --card`
- [A checker for the text of cards](OPERATING.md#a-checker-for-the-text-of-cards): what it gets and answers, and what pefleet makes of it. Only the name of the setting `PEFLEET_CARD_CHECK` stays
- [Reviewing in a tool of your own](GATES.md#reviewing-in-a-tool-of-your-own): the command `review`, which gates offer it, what a review tool gets and answers, and what `review/crit` and `split/parts` do. Only the name of the setting `PEFLEET_REVIEW_TOOL` stays
- [Gates that need a review](GATES.md#gates-that-need-a-review): the key `needs_review` of a gate in a pipeline, what counts as a review, and `approve --without-review`. Only the name of the setting `PEFLEET_NEEDS_REVIEW` stays
- [Questions of programs](EXTENSIONS.md#asking-a-person): `card` with `--to`, `--with` and `--state`, what they print, the key `yes` of a card, and the variable `PEFLEET_PROGRAM`, also its name
- [Who has the next move](OPERATING.md#who-has-the-next-move) at a gate: what a follower gets and answers, and what pefleet makes of it. Also when a gate [opens after the merge](OPERATING.md#gates-that-open-after-the-merge). Only the names of the settings `PEFLEET_FOLLOW` and `PEFLEET_FOLLOW_APPROVES` stay
- [Merging what you have allowed](OPERATING.md#merging-what-you-have-allowed): `github/mergeable` and `github/merge`, what they print, when they say yes, `PEFLEET_MERGE_ALLOWED`, the files `before-merge.md` and `after-merge.md`, and the settings that begin with `PEFLEET_GITHUB_MERGE`, also their names
- [Asking for another review](EXTENSIONS.md#asking-for-another-review): `github/ask-again`, what it prints and keeps, whom it finds, and the setting `PEFLEET_GITHUB_ASK_AGAIN`, also its name
- [Comments on your pull requests](OPERATING.md#comments-on-your-pull-requests): `github/comments`, `github/answers` and their helpers `github/open-comments`, `github/covers` and `github/proposal`, what they print and post, the files that they keep, and the settings that begin with `PEFLEET_GITHUB_COMMENT`, also their names
- The [output below](#output-that-can-still-change)
- What [`.pefleet-project`](TEAM.md#sharing-with-a-team) can contain
- The [notes for the agent](OPERATING.md#notes-for-the-agent-that-looks-after-the-queue) that looks after the queue: the name of the file, and who reads it
- The setting [`PEFLEET_GITHUB_RETRY_SECS`](EXTENSIONS.md#shipped-watchers), also its name
- All other commands and options

### Output that can still change

One point for each command, with a line for each key or event, in alphabetical order. What `card` and `inbox` print is above.

- `gates`
  - the key `ask_person`
  - the key `conditions`
  - the key `from`
  - the key `look`
  - the key `needs_review`
  - the key `next_move`
  - the key `paused_since`
  - the key `quick_decision`
- `insights`
  - all of its JSON
- `issues`
  - all of its JSON
- `opened`
  - all of its JSON
- `state`
  - the key `broken` in `needs_person` of a goal
  - the key `focus`
  - the key `focus_place` of a goal
  - the key `from` of a goal
  - the key `next_move` of a goal
  - the key `paused_since` in `needs_person` of a goal
  - the key `quick_decision` in `needs_person` of a goal
  - the key `theme` of a goal
  - the key `usage_limit`
  - the key `usage_limit` of a goal
  - the kind `usage_limit` in `waits_for` of a goal
  - the key `waits_elsewhere` of a goal
- `times --tokens`
  - all of its JSON
- `wait --json`
  - the event `answer`
  - the event `closed`
  - the event `decision_applied` and its `decision` object
  - the event `left_out`
  - the event `next`
  - the event `opened`
  - the event `paused`
  - the event `planned_follow_up`
  - the event `reply`
  - the event `unpaused`
  - the event `updated`
  - the event `wait_changed`
  - the key `quick_decision`

## Never

- **Texts:** messages, tables such as those of `list` and `times`, notes, reasons, notifications, requests to workers, and the log. Programs have the JSON.
- **The files in `.pefleet`** that are neither yours nor in the table above, such as `queue.json` and `goal.json`. You can [edit the queue by hand](REFERENCE.md#queuejson) for the version that you use. Programs use `state`, `gates` and `wait --json` instead.
- **The inside of pefleet:** its code, the interface for terminals and agents in it, and the cases in `spec/`.
- **What belongs to others,** such as the transcript of Claude Code.

## Terminals and agents

pefleet depends on details of Claude Code, Herdr, Rex, tmux and Orca that nobody has promised to pefleet. So no version of them is promised here, and neither is that pefleet goes on working with each of them. [Requirements](INSTALL.md#requirements) has the oldest ones that should work, and [What has been tested](TERMINALS.md#what-has-been-tested) those that have. If a new version of one of them breaks pefleet, the repair is in a new version of pefleet, and not in older ones.

## If something breaks all the same

Then it is a bug. [Open an issue](https://github.com/kadoppe/pefleet/issues/new/choose) with what worked before, and with which version.

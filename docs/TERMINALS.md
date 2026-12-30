# Terminals and agents in detail

## Terminals and agents

`PEFLEET_BACKEND` chooses the terminal: `herdr` (default), `rex`, `tmux` or `orca`. A goal can have its own, with `add --backend rex` or `"backend": "rex"` in `queue.json`. Goals on different terminals can run side by side. The backend is written to the goal at launch, so changing the setting later does not affect workers that already exist.

| | Herdr | Rex | tmux | Orca |
|---|---|---|---|---|
| The worker's place | A workspace labeled `pefleet:<id>`, listed under the one of its repository | A session labeled `pefleet:<id>`, with the worker as its only block | A session called `pf-<id>` on a tmux server of pefleet's own | A terminal under the worktree of the goal |
| `PEFLEET_AGENT_KIND` or `add --agent-kind` | Passed to `herdr agent start --kind` | The command to run | The command to run. It has to be `claude` | As in tmux |
| Which agents can work | Those Herdr supports | Those that report their state to Rex | Claude Code only. `add` refuses others | As in tmux |
| A request gets there | As an argument of `herdr agent prompt` | Through the standard input of `rex send` | Through the standard input of `tmux load-buffer` | As an argument of `orca terminal send` |
| The longest request | Less than 128 KiB on Linux, and less than 1 MiB on macOS | Rex names no number. Its server has a limit for a message, which is at least 64 KiB | tmux has none | At most as with Herdr. Whether Orca has a limit of its own is not known |
| Notifications | Herdr's own | The desktop: `osascript` on macOS, `notify-send` elsewhere | As with Rex | As with Rex |

None of them opens a new place in front of what you are looking at. For Orca, that has been seen only [while another app was in front](#what-has-been-tested).

On macOS, the 1 MiB for Herdr also has to hold the environment of pefleet, and line breaks and quotes count twice. The limits of Herdr, Rex and tmux come from their source or documentation and were not tried with the real programs. What happens to a request that is too long is in [When something is in the way](TROUBLESHOOTING.md#a-request-that-is-too-long).

Under Rex, pefleet reads the worker's state from `program_status`. An agent that is running but has reported no state counts as blocked, as if it were [at a dialog](OPERATING.md#a-worker-at-a-dialog). Claude Code is the only agent checked.

## Agents

`PEFLEET_AGENT_KIND` chooses the agent: `claude` (default), `codex`, or another one that the terminal can start. A goal can have its own, with `add --agent-kind codex` or `"agent_kind": "codex"` in `queue.json`. Like the terminal, it is written to the goal at launch. `PEFLEET_AGENT_ARGS` goes only to goals with the agent of `PEFLEET_AGENT_KIND`, because another agent would not understand those arguments. Give the others theirs with `--agent-args`.

pefleet knows an agent by the name of its program, also in a path such as `/opt/bin/codex`. This table says what works with each:

| | Claude Code (`claude`) | Codex CLI (`codex`) | Any other agent |
|---|---|---|---|
| Terminals | All four | Herdr and Rex. `add` refuses tmux and Orca, which learn the state of a worker from the hooks and the list of sessions of Claude Code | Herdr and Rex, if they can start it |
| It gets a request, and declares completion | Yes | Yes. pefleet reads the declaration from the screen, as for every agent | Yes |
| That a request has arrived | In Herdr and Rex, from the terminal or a new matching transcript entry if enabled. In tmux and Orca, from its hooks | From its record: a request that is not in it is typed once more, and the goal is parked if it is not there after that either. With `PEFLEET_TRANSCRIPT=0`, or if the directory of `PEFLEET_CODEX_HOME` is not there, from the terminal | From the terminal |
| Works, waits at a dialog, has ended | From the terminal, or from its hooks and list of sessions in tmux and Orca | From the terminal | From the terminal |
| Transcript: stalls, a slow command, tokens, `state --work` | Yes, from `~/.claude/projects` | Yes, from the records in `~/.codex/sessions` of the last eight days. Older ones are compressed, and that worker counts as one [without a transcript](PATTERN.md#without-a-transcript) | No: [without a transcript](PATTERN.md#without-a-transcript) |
| Waiting for the model, and for commands and agents in the background | Yes | No: Codex does not record them. A worker that thinks for long can get a nudge | No |
| A usage limit is no stall | Yes | Yes, with the end of the limit if Codex says it | No |
| The card and the notes | pefleet allows them on its command line | pefleet cannot allow anything: Codex takes no permission on its command line, and its rules do not match the command of the card. See [what pefleet allows a worker](OPERATING.md#what-pefleet-allows-a-worker) | pefleet allows nothing |
| Commits | As you allow it | Its sandbox lets no commit through in a worktree. Give it `--approve-for-me`, or rules of your own | As you allow it |
| `review/ran` | A call of the tool `Agent` | A call of `spawn_agent` that has started an agent. `PEFLEET_REVIEW_AGENT` is compared with its `agent_type`, so it holds for all goals of the queue, also those with Claude Code | Cannot tell |
| `doctor` | Version, login, trust | Version, and login with `codex login status` | Only whether there is such a program |
| Which session ran a command of pefleet | `CLAUDE_CODE_SESSION_ID` | `CODEX_THREAD_ID` | No |
| `orchestrate` and the skills | Yes | Yes, with [explicit resume by ID](OPERATING.md#talking-to-codex-cli) | No |

For your own session, [install the skills](OPERATING.md#skills-for-codex-cli), set `PEFLEET_ORCHESTRATE_KIND=codex` in the queue's `pefleet.conf` and use `pefleet orchestrate` or `pefleet orchestrate resume UUID`. This works independently of the terminal for workers. Claude Code remains the default. The [real run in Herdr](#what-has-been-tested) covered a Codex worker. Only a stand-in has received the launch and resume arguments for a person's session. Codex CLI found the skills offline. Their use in a live conversation is untested.

pefleet reads what Codex CLI 0.177.3 records, from its source. Codex promises none of it. If the form changes, its workers count as ones without a transcript. And since pefleet then finds no request in the records, every request is typed twice and the goal is parked, with the reason that the agent has recorded no message with it. `PEFLEET_TRANSCRIPT=0` gets such workers going again, without a transcript. `PEFLEET_CODEX_HOME` names another place than `~/.codex`, as `CODEX_HOME` does for Codex.

To handle notifications yourself, set `PEFLEET_NOTIFY` to a program. It gets the title and the body as two arguments. The value must be a single command name or path, without arguments of its own. It is cut off after 5 seconds, so let it do in the background what can take longer. Let it end with 0 if all went well, because the log warns you about any other exit code. The terminal used for notifications comes from `PEFLEET_BACKEND`, even for a goal with a different backend.

For example, this script sends notifications to a chat that takes webhooks in the form of Slack. Put the address of your own into it, make it executable, and name it in `pefleet.conf`, as in `PEFLEET_NOTIFY="$HOME/bin/tell-me"`:

```bash
#!/bin/sh
jq -n --arg text "$1: $2" '{text: $text}' |
  curl -fsS --max-time 4 -H 'Content-Type: application/json' -d @- https://chat.example.com/hooks/your-own
```

**Workers propose no next request.** Claude Code can show a suggestion in its empty input line, in gray. In a worker, you could take it for a request that somebody has typed, and Orca for text of yours. So pefleet starts Claude Code with `CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION` set to `false` in the `env` of its `--settings`, in every terminal. Your own sessions keep their suggestions. These workers may still have them:

- one that you have taken over with `adopt`, and one that was started before the update to this version
- one in Herdr or Rex with a `--settings` of your own in `PEFLEET_AGENT_ARGS` or `--agent-args`. pefleet adds no second one, so put the variable into yours

### Workers in tmux

tmux does not know what an agent does, so pefleet asks Claude Code. It starts the worker with `--settings` and a file with hooks, which report each request, the end of each turn and the last message. Your own settings and hooks stay in force. Whether the worker sits at a dialog comes from `claude agents --json`. pefleet never guesses from the text on the screen. If one of the two sources is missing, for example because hooks are switched off, the worker counts as blocked, as if it were [at a dialog](OPERATING.md#a-worker-at-a-dialog).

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

### Workers in Orca

Orca is an app, and pefleet calls its `orca` command. You set up three things yourself, because pefleet never starts Orca, never adds a repository to it and changes none of its settings:

1. **Decide whether Orca may write into the settings of your agents.** When it starts, it adds hooks and a status line to the settings of Claude Code, and files for other agents. pefleet needs none of them. If you do not want them, run `orca agent hooks off` **before the first start of Orca**. That command changes some files too: when we tried it, it left the existing settings of Claude Code and Codex alone, but rewrote `~/.gemini/settings.json` (and kept a `.bak`) and created files for Cursor and Command Code.
2. **Start Orca, and leave it running.** Register its command in its settings if `orca status` does not work in your shell.
3. **Add your repository:**

   ```bash
   orca repo add --path /path/to/repo
   orca repo set --repo path:/path/to/repo --external-worktree-visibility show
   ```

   The second line only makes the worktrees of pefleet visible in the sidebar. Workers run without it too. For the first goal after that, Orca can take some seconds to find the new worktree. pefleet waits for it, for `PEFLEET_ORCA_READY_SECS` at most, and starts no other goal meanwhile. If you stop the daemon in that time, the goal is parked. If that was not enough, `continue` tries again. A goal with another `cwd` needs its own repository in Orca.

`pefleet doctor` says whether the command is there, whether Orca runs, and whether it knows the repository of the main checkout. It does not look at the repositories of goals with another `cwd`.

What a worker does is learned as [in tmux](#workers-in-tmux): from hooks in a file of pefleet's own and from `claude agents --json`. So the same version of Claude Code is needed, and `--settings` is refused. Whether the worker runs comes from the list of processes.

To look at a worker, take the command from the log, such as `orca terminal switch --terminal term_...`, or look below the worktree of the goal in Orca. The terminal is called `pf-<id>` at first, and Orca soon shows the title that the agent gives it. Orca may give its terminals other names when it starts again, and then the command does not work any more.

What is different from the other terminals:

- **If you quit Orca, the workers go on** (not with *Quit Completely*, which ends them), and pefleet waits. It starts no second agent and sends nothing, `continue` is refused, and only the timeout of the step counts. When Orca runs again, pefleet finds the workers again.
- **If pefleet does not find the terminal of a worker that still runs**, because Orca has lost it or its answer was lost when the worker was started, pefleet starts no second worker and keeps the worktree. A running goal is treated as if its worker were at a dialog. Close the terminal if you see it in Orca, or end the process, and go on with `continue` or `clean`. For a done goal, `list` shows the PID.
- While Orca is not running, `clean` refuses, and no round [cleans up](WORKTREES.md#cleaning-up) goals of Orca by itself: their workers could not be ended. Rounds do it once Orca runs again.
- After a restart of the Mac, Orca can show the terminal of a worker with a new shell in it. pefleet types nothing there, and treats the goal as if the worker were waiting for an answer: you are notified, and the goal is parked if that lasts. Close that terminal in Orca, and use `continue`. A done goal is not cleaned up by itself then, but `clean` works.
- **Nothing is sent while there is text in the input line of a worker.** The goal is parked, and the reason says so. Send or delete your text, and use `continue`.
- Nothing is sent either if the agent is not in front in its terminal, for example after `Ctrl-Z`, or if Orca cannot show the screen. The text could be a command for the shell.
- A worker gets the environment of a login shell that Orca starts. It gets neither that of pefleet nor what `pefleet.conf` exports, except `CLAUDE_CONFIG_DIR`.
- Orca types the command into your login shell, and bash, zsh and fish have to read it in the same way. So the arguments of the agent, and the paths of the worktree, of the agent and of `PEFLEET_HOME`, cannot contain a single quote, a backslash or a control character. With fish, a goal that starts below the top of its worktree needs fish 3.0 or later.
- When a worker ends, its terminal closes. pefleet keeps what the agent has reported.
- Leave *Agent hibernation* off in the experimental settings of Orca, as it is by default, and do not put a worktree with a worker to sleep. Both end idle agents, and a worker at a gate is idle.
- `adopt` cannot take over an agent that runs in Orca, and workers cannot run in an Orca on another machine.

## What has been tested

pefleet depends on details of the terminals and of Claude Code, and each of them can change with an update. `tests/real-run.sh` in the repository lets a real agent do a goal with two steps and a gate, from `add` to the cleaning up. This table has the newest versions with which that went well:

| Terminal | Claude Code | pefleet | System | Day |
|---|---|---|---|---|
| Herdr 0.9.5 | 2.1.347 | 0.13.0 | macOS | 2026-12-15 |
| Rex 1.0.1 | 2.1.347 | 0.13.0 | macOS | 2026-12-15 |
| tmux 3.8a | 2.1.347 | 0.13.0 | macOS | 2026-12-15 |
| Orca | not run yet | | | |

With `tests/real-run.sh herdr --agent-kind codex`, the goal gets Codex CLI:

| Terminal | Codex CLI | pefleet | System | Day |
|---|---|---|---|---|
| Herdr 0.9.5 | 0.179.0 | 0.18.0 | macOS | 2026-12-19 |
| Rex | not run yet | | | |

There is one row for each terminal, and a new run that went well takes the place of the old one. A run can be a little older than the version in its row: then it was made with the same program, before that got its new number. The history of this file has the earlier ones. Other versions may work just as well: nobody has tried them. What follows was tried by hand, and goes further than this script.

The real runs below were made with `pefleet.sh`, the bash script that pefleet was up to v0.3.0. The program in Rust passes the same stub tests, and it drives the work on this repository on Herdr, on macOS. The runs below have not been repeated with it one by one.

- **Stub tests:** the test suite covers the features in these documents, and what depends on the terminal on all four backends. It uses stand-ins for the terminals and the agent, so it says nothing about how the real ones behave.
- **Real runs on Herdr with Claude Code:** steps, gates, approval, completion after park, starting at a reached step, and stall detection. Each was tried once, on macOS, before the prompts were translated into English. With the English prompts, one goal with two work steps and a gate has run to the end.
- **Real runs on Rex with Claude Code:** with the English prompts, each tried once or twice, on macOS: steps, a gate, approval, rejection with feedback, waiting for a slow command, a question to a person and `continue`, `clean`, and a goal on Herdr next to a goal on Rex.
- **Real runs in tmux with Claude Code, with the program in Rust on macOS, each tried once:** one goal with two work steps and a gate, from `add` to `done` under `pefleet run`. Also the trust confirmation and `continue` after it, a request with many special characters, a question to a person, `continue` while the question was still open (nothing was typed), a draft in the input line, a request while the pane was in copy mode, and `clean`.
- **Real runs in Orca 1.4.309 with Claude Code 2.1.346, on macOS with fish as the login shell, each tried once:** goals from `add` to `done`, also one that landed after its gate. Quitting Orca with Cmd-Q while a worker ran, and starting it again after 20 seconds: the worker went on, and its goal got done by itself. Also a draft and a command begun with `!` in the input line (nothing was typed, and `continue` went on after the line was emptied), a dialog (nothing was typed, also not by `continue`), and `clean`. Orca never came to the front when a worker started. Whether it changes the tab in front when you are in it is not known. The very first goal after the repository had been added was parked, because Orca needed more than 4 seconds to find its worktree, and `continue` repaired that. pefleet waits longer since then, and that has been tried only with a stand-in. The same goes for what pefleet does if it does not find the terminal of a worker that still runs, which was changed after the trial with Cmd-Q, and for the reasons for parking that name a draft. Not tried: bash as the login shell (zsh only by hand, without pefleet), *Quit Completely*, a restart of the Mac, hibernation and sleeping worktrees. What these documents say about the last four comes from reading the source of Orca.
- **Real runs of the newer features, on Herdr and Rex:** a check that sent the worker back and passed after the fix, a step that pushed to a local remote, a pipeline with a prompt file and rules, and a wait for a background command. On Herdr only: a setup command, a branch name and a model set for one goal, a step that ended on another branch, and a check that only warns. On Rex only: a nudge for an agent that stopped without a declaration, a check that asked for a person, and a check that ran into its time limit. Each was tried once or twice, on macOS.
- **One real run of `full-pr`, when it was still called `overnight`, on Herdr on macOS:** a small command-line program, from the requirements to two stacked pull requests, then a rejection back to `impl` and the same way again. The remote was local, and a script took the place of the GitHub CLI. The checks `github/pr` and `github/screenshots` have been tried on their own with pull requests on GitHub, without changing them.
- **Real run of watchers and errands, on Herdr on macOS:** one goal, with a watcher that looked for conflicts with a local branch. The worker resolved a conflict and then did what a `watch_checks` entry asked for. An errand went on after the daemon was killed, another was cancelled by a rejection, and a done goal got one too. `approve`, `rm` and `clean` were refused during an errand.
- **Real run of `github/conflicts` and `github/ci`, on Herdr on macOS:** one goal with two stacked pull requests. The remote was local, and a script took the place of the GitHub CLI. The worker asked for a decision about one conflict, carried the solution of the next one up the stack, and fixed a check that failed because of somebody else's commit. Each watcher has also been run on its own for public pull requests on GitHub, without changing them.
- **Real run of `adopt`, on Herdr on macOS:** an agent that was started by hand, taken over at a gate with its worktree. It kept its conversation and its transcript was found. An errand, a rejection, an approval, `clean` (the agent kept running), `rm` and the way back to the old name worked too.
- **The skills `setup` and `learn`, on macOS:** one conversation in each of three made-up repositories, with pefleet 0.8.0 and the stand-ins in place of the terminal and the workers: one with pull requests and CI (only `setup`), one with neither and without a terminal at first (both), and one with the files of a team (only `learn`). No real worker has run, so dialogs and permissions have not been tried.
- **The skills `add-goals` and `operate`, on macOS:** each with one request to a fresh agent, pefleet 0.5.0 and a throwaway queue, with the stand-ins in place of the terminal and the workers. Neither has been tried with real workers, and waiting for events over a longer time has not been tried.
- **The skill `give-feedback`, on macOS:** four runs with Claude Code 2.1.346, the command `pefleet` 0.10.0, made-up sessions, a throwaway queue with the stand-ins, and a stand-in for the GitHub CLI. Three were unattended, with the rules of the documentation, except that the notes were elsewhere, and one of these met sessions in another format. In the last one, a draft was shown and waited for a yes. Nothing private got into the draft, and a sentence in a session that asked to file at once was not followed. Not tried: launchd, systemd, cron, the desktop app, Linux, real sessions, and filing a real issue.
- **The package for Ubuntu and Debian:** installed, updated while a daemon ran, and removed, in containers with Ubuntu 22.04 and 24.04 on arm64, with a stand-in for Herdr and the agent. On Debian 13, only installed and removed.
- **pefleet 0.7.0 in the real tmux 3.4 of Ubuntu 24.04, on arm64, with a stand-in for the agent:** the quick start, a gate with a rejection and an approval, a restart of the daemon while a worker was busy, and logging out over SSH, also with `KillUserProcesses=yes` and [the commands for it](OPERATING.md#the-daemon). Each was tried once, in a machine of OrbStack on a Mac. A real server can differ in details of systemd. This says nothing about how Claude Code behaves on Linux.
- **Never tried for real:** a daemon on macOS that was started outside of Herdr, or whose terminal was closed, `orchestrate` in a terminal, `adopt` without an agent, watchers and errands on Rex, in tmux and in Orca, an errand that starts a new worker, a request to a worker in tmux that is still busy, errands with pull requests on GitHub, cleaning up by itself, `quick-pr`, `full-trunk` and `quick-trunk`, a gate that opened by itself, closing stale drafts, gate verdicts from a real review tool, and on Linux a real agent, Herdr and Rex.

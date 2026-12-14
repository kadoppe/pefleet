# Terminals and agents in detail

## Terminals and agents

`PEFLEET_BACKEND` chooses the terminal: `herdr` (default), `rex` or `tmux`. A goal can have its own, with `add --backend rex` or `"backend": "rex"` in `queue.json`. Goals on different terminals can run side by side. The backend is written to the goal at launch, so changing the setting later does not affect workers that already exist.

| | Herdr | Rex | tmux |
|---|---|---|---|
| The worker's place | A workspace labeled `pefleet:<id>`, listed under the one of its repository | A session labeled `pefleet:<id>`, with the worker as its only block | A session called `pf-<id>` on a tmux server of pefleet's own |
| `PEFLEET_AGENT_KIND` | Passed to `herdr agent start --kind` | The command to run | The command to run. It has to be `claude` |
| Which agents can work | Those Herdr supports | Those that report their state to Rex | Claude Code only. `add` refuses others |
| A request gets there | As an argument of `herdr agent prompt` | Through the standard input of `rex send` | Through the standard input of `tmux load-buffer` |
| The longest request | Less than 128 KiB on Linux, and less than 1 MiB on macOS | Rex names no number. Its server has a limit for a message, which is at least 64 KiB | tmux has none |
| Notifications | Herdr's own | The desktop: `osascript` on macOS, `notify-send` elsewhere | As with Rex |

None of them opens a new place in front of what you are looking at.

On macOS, the 1 MiB for Herdr also has to hold the environment of pefleet, and line breaks and quotes count twice. The limits of the three come from their source or documentation and were not tried with the real programs. What happens to a request that is too long is in [When something is in the way](TROUBLESHOOTING.md#a-request-that-is-too-long).

Under Rex, pefleet reads the worker's state from `program_status`. An agent that is running but has reported no state counts as blocked, as if it were [at a dialog](OPERATING.md#a-worker-at-a-dialog). Claude Code is the only agent checked.

To handle notifications yourself, set `PEFLEET_NOTIFY` to a program. It gets the title and the body as two arguments. The value must be a single command name or path, without arguments of its own. It is cut off after 5 seconds, so let it do in the background what can take longer. Let it end with 0 if all went well, because the log warns you about any other exit code. The terminal used for notifications comes from `PEFLEET_BACKEND`, even for a goal with a different backend.

For example, this script sends notifications to a chat that takes webhooks in the form of Slack. Put the address of your own into it, make it executable, and name it in `pefleet.conf`, as in `PEFLEET_NOTIFY="$HOME/bin/tell-me"`:

```bash
#!/bin/sh
jq -n --arg text "$1: $2" '{text: $text}' |
  curl -fsS --max-time 4 -H 'Content-Type: application/json' -d @- https://chat.example.com/hooks/your-own
```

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

## What has been tested

The real runs below were made with `pefleet.sh`, the bash script that pefleet was up to v0.3.0. The program in Rust passes the same stub tests, and it drives the work on this repository on Herdr, on macOS. The runs below have not been repeated with it one by one.

- **Stub tests:** the test suite covers the features in these documents, and what depends on the terminal on all three backends. It uses stand-ins for the terminals and the agent, so it says nothing about how the real ones behave.
- **Real runs on Herdr with Claude Code:** steps, gates, approval, completion after park, starting at a reached step, and stall detection. Each was tried once, on macOS, before the prompts were translated into English. With the English prompts, one goal with two work steps and a gate has run to the end.
- **Real runs on Rex with Claude Code:** with the English prompts, each tried once or twice, on macOS: steps, a gate, approval, rejection with feedback, waiting for a slow command, a question to a person and `continue`, `clean`, and a goal on Herdr next to a goal on Rex.
- **Real runs in tmux with Claude Code, with the program in Rust on macOS, each tried once:** one goal with two work steps and a gate, from `add` to `done` under `pefleet run`. Also the trust confirmation and `continue` after it, a request with many special characters, a question to a person, `continue` while the question was still open (nothing was typed), a draft in the input line, a request while the pane was in copy mode, and `clean`.
- **Real runs of the newer features, on Herdr and Rex:** a check that sent the worker back and passed after the fix, a step that pushed to a local remote, a pipeline with a prompt file and rules, and a wait for a background command. On Herdr only: a setup command, a branch name and a model set for one goal, a step that ended on another branch, and a check that only warns. On Rex only: a nudge for an agent that stopped without a declaration, a check that asked for a person, and a check that ran into its time limit. Each was tried once or twice, on macOS.
- **One real run of `full-pr`, when it was still called `overnight`, on Herdr on macOS:** a small command-line program, from the requirements to two stacked pull requests, then a rejection back to `impl` and the same way again. The remote was local, and a script took the place of the GitHub CLI. The checks `github/pr` and `github/screenshots` have been tried on their own with pull requests on GitHub, without changing them.
- **Real run of watchers and errands, on Herdr on macOS:** one goal, with a watcher that looked for conflicts with a local branch. The worker resolved a conflict and then did what a `watch_checks` entry asked for. An errand went on after the daemon was killed, another was cancelled by a rejection, and a done goal got one too. `approve`, `rm` and `clean` were refused during an errand.
- **Real run of `github/conflicts` and `github/ci`, on Herdr on macOS:** one goal with two stacked pull requests. The remote was local, and a script took the place of the GitHub CLI. The worker asked for a decision about one conflict, carried the solution of the next one up the stack, and fixed a check that failed because of somebody else's commit. Each watcher has also been run on its own for public pull requests on GitHub, without changing them.
- **Real run of `adopt`, on Herdr on macOS:** an agent that was started by hand, taken over at a gate with its worktree. It kept its conversation and its transcript was found. An errand, a rejection, an approval, `clean` (the agent kept running), `rm` and the way back to the old name worked too.
- **The skills `setup` and `learn`, on macOS:** one conversation in each of three made-up repositories, with pefleet 0.8.0 and the stand-ins in place of the terminal and the workers: one with pull requests and CI (only `setup`), one with neither and without a terminal at first (both), and one with the files of a team (only `learn`). No real worker has run, so dialogs and permissions have not been tried.
- **The skills `add-goals` and `operate`, on macOS:** each with one request to a fresh agent, pefleet 0.5.0 and a throwaway queue, with the stand-ins in place of the terminal and the workers. Neither has been tried with real workers, and waiting for events over a longer time has not been tried.
- **The package for Ubuntu and Debian:** installed, updated while a daemon ran, and removed, in containers with Ubuntu 22.04 and 24.04 on arm64, with a stand-in for Herdr and the agent. On Debian 13, only installed and removed.
- **pefleet 0.7.0 in the real tmux 3.4 of Ubuntu 24.04, on arm64, with a stand-in for the agent:** the quick start, a gate with a rejection and an approval, a restart of the daemon while a worker was busy, and logging out over SSH, also with `KillUserProcesses=yes` and [the commands for it](OPERATING.md#the-daemon). Each was tried once, in a machine of OrbStack on a Mac. A real server can differ in details of systemd. This says nothing about how Claude Code behaves on Linux.
- **Never tried for real:** a daemon on macOS that was started outside of Herdr, or whose terminal was closed, `orchestrate` in a terminal, `adopt` without an agent, watchers and errands on Rex and in tmux, a request to a worker in tmux that is still busy, errands with pull requests on GitHub, cleaning up by itself, `quick-pr`, `full-trunk` and `quick-trunk`, a gate that opened by itself, closing stale drafts, gate verdicts from a real review tool, and on Linux a real agent, Herdr and Rex.

### Added

- A goal can have its own agent: `add --agent-kind codex` (and `adopt --agent-kind`) starts Codex CLI for it in Herdr or Rex. pefleet reads the records of Codex for stalls, slow commands, usage limits, tokens and `review/ran`, and `doctor` looks at its version and login. `add` refuses Codex in tmux and Orca, with the reason. The table "Agents" in docs/TERMINALS.md says what works with each agent.
- The setting `PEFLEET_CODEX_HOME` says where Codex keeps its records. It defaults to `CODEX_HOME` or `~/.codex`.

### Changed

- `PEFLEET_AGENT_ARGS` goes only to goals with the agent of `PEFLEET_AGENT_KIND`. Until now every goal had that agent, so nothing changes for a queue without `--agent-kind`.
- A goal that waits behind a usage limit waits only for goals with the same agent. The kind of agent is written to a goal when its worker starts, as the terminal is.
- The request of the step `impl` asks for a review by a fresh subagent, without naming the tool of Claude Code.

### What you have to do

- A worker of Codex CLI gets no permission from pefleet, and its sandbox lets no commit, card or note through in a worktree. Give it `--approve-for-me` in `--agent-args`, or rules of your own. "What pefleet allows a worker" in docs/OPERATING.md has the details.

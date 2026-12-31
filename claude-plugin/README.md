# pefleet for Claude Code

[pefleet](https://github.com/kadoppe/pefleet) runs several coding agents in parallel from a queue of goals. These skills are for the agent that you talk to. They tell it how to set up a repository and show you pefleet, how to write goals that a worker can finish, how to look after the queue for you, and how to tell the project what could be better.

| Skill | What it does |
|---|---|
| `/pefleet:setup` | Finds out what pefleet needs in a repository, proposes it with reasons, and writes what you agree to |
| `/pefleet:guide` | Suggests one way to improve the current workflow and helps configure it on request |
| `/pefleet:learn` | Shows you pefleet with one small goal in your repository, and cleans up afterwards |
| `/pefleet:add-goals` | Files an issue on request or turns a wish into goals, shows them to you, and puts them into the queue |
| `/pefleet:operate` | Looks after a queue: the daemon, gates, parked goals, and reports to you |
| `/pefleet:give-feedback` | Finds what pefleet could do better, from its records and your own sessions, and drafts issues without private details. You decide which are filed |

```bash
claude plugin install pefleet --marketplace https://github.com/kadoppe/pefleet.git
```

They need pefleet, which is installed separately: `setup` and `learn` 0.7.0 or later, the others 0.5.0. `give-feedback` sees more with 0.8.0, and needs jq. The [README of pefleet](https://github.com/kadoppe/pefleet#skills-for-claude-code) has more, also on updates.

## Codex CLI

[Install, update or remove the Codex plugin](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#skills-for-codex-cli). The same page covers migration and manual links. Keep helper paths relative to the loaded skill. Claude permissions apply only in Claude Code. Codex feedback skips session histories.

## Changing the skills

The shared operate skill describes bounded and [explicitly ongoing monitoring](../docs/OPERATING.md#ongoing-monitoring) through native Monitor, local CLI hints or the owning client. Keep the latter's callback contract in sync with `operate/scripts/codex_wake.py`, `tests/fake-codex-host` and the operating guide. Never install an automatic watcher on skill installation.

- Use only what the latest release of pefleet has, because people get the skills from `main` and pefleet from a release. For anything newer, write "if `pefleet help` lists it", or for a setting, "if it is among the settings in the documentation of their version".
- Whatever an agent should use needs its name in a skill, with when to use it. A test, `crates/pefleet/tests/parts/skills.rs`, finds each command, option, event of `wait` and setting that no skill names. If agents need not know it, put it into the list there, with the reason. The events belong into "Wait without polling" in `operate`.
- `operate` has to stay short. After Claude Code has compacted a conversation, only the first 5,000 tokens of a skill are left, and an agent that looks after a queue works for hours. A test in `skills.rs` fails if its `SKILL.md` has more than 14,000 bytes. So this is what goes where:
  - **In `SKILL.md`:** what is needed all the time. What must not be done without being told, how to wait, and what to read again after a compaction stand near its top.
  - **In a file next to it:** what is needed only in some situations, such as [a gate](skills/operate/gate.md), [a parked goal](skills/operate/parked.md), [a card](skills/operate/cards.md) or [a merge](skills/operate/merge.md). The table in `SKILL.md` names each file with the situation in which to read it, and a test compares the two. `allowed-tools` lets Claude Code read these files without asking, but only until the next message of the person. A rule that belongs to a situation goes into its file. If breaking it does harm before anybody would open that file, it goes into `SKILL.md`.
  - **An event of `wait`** is named in `SKILL.md`. If there is more to say than a line, that goes into `events.md` or the file about its subject.
- Keep the guide’s situations, help names, handoffs and section titles current. The outside tests in `guide.rs` follow them from both marketplaces.
- Do not repeat options, defaults or formats. Name the section of the documentation that has them.
- "Before you begin" is the same in all skills, and a test compares them. Change it everywhere. What only some skills need stands below it, under "For this skill".
- What a worker may do is explained in `setup` and in `learn`, in the same words, and a test compares them. Change both.
- A worker that pefleet starts sees the skills too. Each description says that they are not for workers.
- `give-feedback` has scripts, because only a fixed filter can tell "nothing was said" from "the format has changed", and take out secrets before the agent reads what people typed. They need bash 3.2 and jq 1.6. Their tests are in `crates/pefleet/tests/parts/feedback.rs`. The optional helper in `add-goals` uses Python 3.9 or later and gh to check the destination for [one request](../docs/ISSUES.md#asking-to-file-one-issue) or a [filing grant](../docs/ISSUES.md#advance-consent-for-filing) and record each attempt before posting. Its tests are in `crates/pefleet/tests/outside/issues/filing.rs`. The read-only check in `operate/scripts/withdraw.py` uses Python 3.9 or later and Git to compare queue and issue observations across withdrawal and retry. Its tests are in `crates/pefleet/tests/outside/issues/withdrawal.rs`. The optional Python 3.9+ module `operate/scripts/codex_wake.py` is imported by a local client that owns the original chat. See [client setup](../docs/OPERATING.md#connecting-a-local-codex-client) and `crates/pefleet/tests/outside/wait/codex.rs`. For everything else, call pefleet and let the agent look.
- The Python 3.9+ helper `operate/scripts/codex_hint.py` requires separate consent for [one hint](../docs/OPERATING.md#a-one-shot-hint-in-codex-cli) or [a bounded run](../docs/OPERATING.md#continuing-hints-in-codex-cli). The same Codex outside tests exercise it with a private socket and a stand-in CLI.
- Both `.claude-plugin/plugin.json` and `.codex-plugin/plugin.json` omit the version. Keep their metadata in sync and the Codex skills path at `./skills/`. Claude Code then goes by the commit, so nobody stays on an old text because a number was not raised.
- Check the Claude marketplace and plugin with `claude plugin validate .` and `claude plugin validate claude-plugin`. Warnings about the missing version and the missing icon are expected.

# pefleet for Claude Code

[pefleet](https://github.com/kadoppe/pefleet) runs several coding agents in parallel from a queue of goals. These skills are for the agent that you talk to. They tell it how to set up a repository and show you pefleet, how to write goals that a worker can finish, and how to look after the queue for you.

| Skill | What it does |
|---|---|
| `/pefleet:setup` | Finds out what pefleet needs in a repository, proposes it with reasons, and writes what you agree to |
| `/pefleet:learn` | Shows you pefleet with one small goal in your repository, and cleans up afterwards |
| `/pefleet:add-goals` | Turns a wish into goals, shows them to you, and puts them into the queue |
| `/pefleet:operate` | Looks after a queue: the daemon, gates, parked goals, and reports to you |

```bash
claude plugin install pefleet --marketplace https://github.com/kadoppe/pefleet.git
```

They need pefleet, which is installed separately: `setup` and `learn` 0.7.0 or later, the other two 0.5.0. The [README of pefleet](https://github.com/kadoppe/pefleet#skills-for-claude-code) has more, also on updates.

## Changing the skills

- Use only what the latest release of pefleet has, because people get the skills from `main` and pefleet from a release. For anything newer, write "if `pefleet help` lists it".
- Do not repeat options, defaults or formats. Name the section of the documentation that has them.
- "Before you begin" is the same in all skills, and a test compares them. Change it everywhere. What only some skills need stands below it, under "For this skill".
- What a worker may do is explained in `setup` and in `learn`, in the same words, and a test compares them. Change both.
- A worker that pefleet starts sees the skills too. Each description says that they are not for workers.
- `plugin.json` has no version on purpose. Claude Code then goes by the commit, so nobody stays on an old text because a number was not raised.
- Check both files with `claude plugin validate .` and `claude plugin validate claude-plugin`. Warnings about the missing version and the missing icon are expected.

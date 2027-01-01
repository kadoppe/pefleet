---
name: setup
description: "Set up a repository for pefleet in a short conversation: find out what is missing on the machine, propose a pipeline, a setup command, files to copy and rules, and write what the person agrees to. Use when the person wants to set up, configure or introduce pefleet in a repository, or asks what it needs here. Not for adding goals, and not for a worker that pefleet has started."
---

# Set up a repository for pefleet

## Before you begin

1. If asked to end with `PEFLEET_DONE`, follow the worker request. Leave this skill and the queue alone.
2. **Before asking for a decision**, even before a goal exists, read [the card rules](../operate/cards.md) and check for an existing card. Repeat for pending decisions when you switch skills, resume or receive a reply. If unavailable, stop and report the decision and blocker.
3. Run `pefleet help`. If missing, explain pefleet and point to “Install” in README. Never substitute your own agents. Without `wait` offer “Updating” first. Updates affect all repositories and running daemons need a restart. Get consent before installing or updating.
4. Run `pefleet check` for STATE. Advice alone changes nothing. Before proposing `pefleet init`, check for wrappers or existing queues. Get consent and exclude `.pefleet/` from Git.
5. Use only commands and options in help. Match `pefleet --version` to `https://github.com/kadoppe/pefleet/raw/v<version>/README.md` and its Documentation. Use main only for background.
6. Use the person's language and listed names like `pefleet:learn`. Skip unsolicited suggestions already made or declined.

## For this skill

- **This skill needs pefleet 0.7.0.** If `pefleet help` does not list `doctor`, `allow` and `start`, say so and offer the update as above. Do not replace a missing command with steps of your own.
- Explain unfamiliar terms as needed.
- In point 4 above, do not ask about the queue yet. It is part of the proposal. Until there is one, STATE is the directory that `pefleet doctor` prints.
- Before proposing `pefleet init`, ask whether the project already uses a wrapper or a queue elsewhere. If `pefleet help` lists `inbox --here`, offer `PEFLEET_HOME='<queue-dir>' pefleet inbox --here` with the trusted absolute directory containing `queue.json`. Check for a stale `PEFLEET_QUEUE` in the environment or `pefleet.conf` first. For all worktrees, propose `git config --local pefleet.home '<queue-dir>'` only with permission. Clear any `PEFLEET_HOME` override first. See “Where the state is” in the reference for their version.

## 1. Is it set up already?

Run `pefleet doctor`. It changes nothing, and works without a queue. Look also for `STATE/pefleet.conf`, and for `.pefleet-project/` and `.worktreeinclude` at the top of the repository.

- **The project brings files for pefleet:** somebody has decided for everybody. Propose nothing that these files answer already. What is left belongs to this machine: the terminal, the queue, and that git ignores it. The person has to allow the files first. `allow` already writes to `.pefleet/`, so see that git ignores that directory before you run it. If it does not, propose that first, see "The queue" in section 4.
  1. Run `pefleet allow`. Without a terminal it only shows them.
  2. Sum them up: programs that will run on this machine, instructions for agents, ignored files that are copied, and any `approve_if`, with which a gate opens without a person.
  3. Ask. A yes counts for this version only.
  4. Run exactly the command that it has printed. A `.worktreeinclude` counts only as it is committed, and only with pefleet 0.8.0 or later. If `allow` does not mention one that is there, say which of the two it is, and offer the update if it is the version.
- **There is a `pefleet.conf`:** show what it sets, and propose only what is missing.

## 2. The machine

If asked for continuous monitoring, check the original conversation's access with `pefleet check`, `pefleet list` and, if help lists it, `pefleet monitor status`. Check for `monitor watch --bound STATE --if-on EPOCH --continuous` and `monitor recover` in help. Check the matching operate helper's help, local Codex CLI `codex queue --help` or Claude Code Monitor availability and a separate warning route. Send nothing. Leave activation to the original operator following operate/events.md. The operator needs explicit agreement to automatic starts in that queue and conversation before activation. An ongoing watch can start a turn for each new batch until stopped. Use `pefleet monitor off` to stop monitoring. Shared Codex CLI hints need their own opt-in and may arrive while typing. Never extend a trial or install a watcher during setup.

- Pass on what `doctor` says would stop a goal, with its repairs. A login and the question about trust are for the person.
- If `doctor` says that another pefleet is in the `PATH`, tell the person. Workers reach the right one, but a command that you or the person types can reach the other, so propose to update or remove that one.
- **The agent the person talks to.** If they want Codex CLI and `PEFLEET_ORCHESTRATE_KIND` is among the settings in the documentation of their version, propose `PEFLEET_ORCHESTRATE_KIND=codex` in `STATE/pefleet.conf`. Explain that `pefleet orchestrate` starts fresh and `pefleet orchestrate resume UUID` needs the ID of their closed thread. Point to "Skills for Codex CLI" in the documentation. Keep worker settings separate.
- Without a configured terminal, check `PEFLEET_BACKEND=herdr pefleet doctor` and repeat for `rex`, `tmux` and `orca`. Prefer a working backend the person already uses. Set `PEFLEET_BACKEND` in `STATE/pefleet.conf` with consent.
- If none works, explain that workers need a terminal. Check “Requirements” and local availability. Install only after a yes. Other setup can proceed.

## 3. The repository

Read this and do not ask for it:

| Question | Where to look |
|---|---|
| Where does work end: in a pull request, or on the local branch? | The remote, merges in `git log`, the instructions for contributors |
| What tests it before that? | CI workflows, the build files |
| How does one prepare a fresh clone? | The README, lock files, a script that another tool for worktrees uses already |
| What does a fresh worktree lack? | `git ls-files -oi --exclude-standard --directory` lists what git ignores. Look at the names only, and **do not open files that may hold secrets** |
| What do agents know already? | `CLAUDE.md`, `AGENTS.md` |

## 4. Propose

Only on request and if `pefleet help` lists `add --from-card`, point the owner to [direct Slack mentions](../../../docs/ISSUES.md#direct-slack-mentions). Explain that scheduled search can miss requests and requires an existing approved Slack user integration with access beyond the selected channels. A connector login alone is insufficient. Leave local credentials, queue bindings and enabling the listener to the owner. Never ask for tokens.

If their version documents “Answers from the last review” in GATES.md and they want replies in `review/crit`, show them examples/crit-answers.md. The worker saves answers and the extension posts them locally on opening the next review. Check the thread in crit before retiring custom scripts. Ask before changing queue rules.

If the person wants automatic retries of unrelated CI failures and `PEFLEET_GITHUB_CI_RETRY_WORKFLOWS` is among the settings in the documentation of their version, read “Retrying failed jobs” in EXTENSIONS.md. Ask which workflows they authorize after reviewing dependent jobs and retry limits. Leave it off without explicit permission.

If `pefleet help` lists `--project-sync` and the owner asks for Project updates, follow “Mirror progress to a Project” in ISSUES.md. Before enabling intake check for umbrella issues and follow “Split independent outcomes before intake”. Stage the mirror disabled and show `pefleet issues --project-sync`. Only the owner enables writes. Never change account permissions or infer a grant from intake.

Only when asked for automatic intake and `pefleet help` lists `--planned`, follow “Start implementation from Planned” in ISSUES.md. Have the owner review the policy, permissions and entire backlog in `pefleet issues --planned` before enabling. Check proposed names too, since title words can appear in branches and logs. Leave the daemon start to the operator.

Use “Read the Planned preview” in ISSUES.md. In its example, entry 1 (“Broken”, `x:i1`, https://x.invalid/1) lacks a greeting in `hello.txt` and leaves **Done when** empty. The disabled preview can propose `broken` before the project check runs. The shipped `issue/form` only advises. A project check can veto. If verification criteria are mandatory, keep intake off until the project enforces them.

Show one table: what, the value, the reason **from this repository**, and the file it goes to. Leave out what has no such reason, and say that the default is right there. Below it, say what stays open.

- **Pipeline** — choose `-pr` for pull requests or `-trunk` for local landing. Each goal chooses design (`full-`) or implementation first (`quick-`). If the person wants a warning about large pull requests, suggest `split/size` with `on_fail` set to `warn` if their version documents it. See "How much there is to review" for `PEFLEET_PR_LINES`, `PEFLEET_PR_DELETED` and `PEFLEET_PR_IGNORE`. Check their version’s treatment of target merges before suggesting exclusions for imported lines.
  - Name a fitting shipped pipeline. If the repository leaves the choice unclear, offer to record the destination in its agent instructions for `add-goals`.
  - Without CI, check who runs the full suite. If needed propose `STATE/pipelines/quick-pr.json` with `quick-trunk`’s `suite` before `pr` (`base` quick-pr, `insert` after impl).
  - Where supported, extend a shipped pipeline with just the additions so updates reach it. For older versions or removals use a copy and explain it stays fixed. Check `pefleet preview --pipeline NAME`.
  - If there are no tests, say that the person at the gate is then the only check.
  - If the person wants to check commits for private text and their version documents `PEFLEET_PRIVATE_HISTORY_FILE`, see “Check history for private text” in EXTENSIONS.md. Let them prepare the file privately. Never read it. Place `changes/private-history` before the step that pushes, or before `trunk/land`. Later commits need another check.
- **Who has the next move:** if work ends in pull requests on GitHub, and `PEFLEET_FOLLOW` is among the settings in the documentation of their version, propose `PEFLEET_FOLLOW='follow/github'`. pefleet then asks GitHub regularly who has the next move at each gate, and tells the person when it is theirs. It only reads, and needs the GitHub CLI. If they also want gates to open by themselves after the merge, that is `PEFLEET_FOLLOW_APPROVES`, if it is among those settings too. Do not propose that one by yourself.
- **Reviews before a yes:** only if the person says that they approve nothing without having looked at the diff in their review tool. If `PEFLEET_NEEDS_REVIEW` is among the settings in the documentation of their version, propose `PEFLEET_NEEDS_REVIEW=1`, together with `PEFLEET_REVIEW_TOOL`. "Settings" in the documentation leads to what it does.
- **The setup command:** what prepares a fresh clone, such as an installation from the lock file. Prefer a script that is there. Say that it runs as the person, outside of the permissions of the agent. "Running a setup command" in the documentation.
- **Files to copy** (`PEFLEET_WORKTREE_COPY`): only small local settings without which the build or the tests fail. Packages and caches are for the setup command. Say that the worker can read each of them, and point out those that look like secrets. "Copying untracked files" in the documentation.
- **Rules,** first [compare local rules](../operate/update.md#compare-local-rules) using safe summaries from setup. Propose only what the worker would otherwise get wrong here. Compare the same step before and after approved edits. "Prompt files and rules" in the documentation.
- **Limits** — propose documented settings only for observed constraints (setup time, `PEFLEET_MAX_PARALLEL`, `PEFLEET_MIN_FREE_GB`). Use a shared resource for exclusive ports or databases.
- **Policy** — if every goal must fit a direction and help lists `--fits`, offer secret-free `STATE/policy.md` wording. Explain that `add` and `adopt` print it and refuse goals without reasons. Get approval for the exact words.
- **The queue,** with `pefleet init`, and the line `.pefleet/` in `.gitignore`. If the person does not want to change the repository, the line can go into `.git/info/exclude` of this clone (`git rev-parse --git-path info/exclude` has the path, also in a worktree). If editing is refused, give them the line to add themselves, and go on when it is there.

**For whom?** By default for this person alone: everything goes into STATE and touches nobody else. If others work here too, say that it can also be shared, and what that means: the files go into `.pefleet-project/` and `.worktreeinclude`, are committed, and everybody has to allow them. A project can set only what "Settings of a project" in the documentation lists. Other settings, such as `PEFLEET_FOLLOW`, `PEFLEET_MAX_PARALLEL` and `PEFLEET_MIN_FREE_GB`, stay in the `pefleet.conf` of each person: with one of them in the shared files, nobody can allow these. "Sharing with a team" in the documentation.

Say that the setup command and the list of files are untried until the first goal. Do not imitate it by hand.

**Say what a worker may do,** in the language of the person and not only as a link:

> **A worker is an agent running on your machine as you.** Claude Code is the default. A worker can use your files, credentials and network as far as its own permissions allow. Its worktree keeps changes apart. pefleet adds no sandbox. Only you answer dialogs in the worker's terminal. For Claude Code, pefleet may allow `pefleet card` and, in newer versions, writing the goal's `notes.md` outside the repository. Check `/permissions` there. Codex workers use their own sandbox and approval settings. Choosing the agent you talk to changes none of this.

Look for `PEFLEET_AGENT_ARGS` and `PEFLEET_AGENT_KIND` in `STATE/pefleet.conf` and, with `printenv`, in the environment. Name what is set, because the first can switch off what the text says about asking, and with the second a worker may be another agent. A daemon that runs already may have been started with other values. Say that you change no permission unless they ask for it.

Name what the chosen pipeline needs beyond editing and committing, such as running the tests, merging, pushing, or writing to `STATE/goals`. Settings that are not committed may not reach a worker, and `doctor` says what to look at. Leave it at that. Only if the person asks for fewer questions, show the exact lines, the file and what each line allows, and write them after a yes. Never suggest switching the permission checks off.

## 5. Write

Apply each yes only to the change named in that question. Leave other proposals pending.

1. Make git ignore `.pefleet/` before you create the queue.
2. Add to files that exist, and never replace them. `pefleet.conf` is a bash script, so **put every value into single quotes**, as in `PEFLEET_WORKTREE_SETUP='npm ci'`. Without them, bash runs the second word as a command each time pefleet is called. `check` gives a hint for simple lines of this kind after its `OK`, and does not find all. If the value has a single quote itself, put the commands into a script. `settings.conf` in `.pefleet-project/` is the opposite: no quotes there.
3. Commit only if the person wants that, and only these files, by name. Files for everybody count once they are committed on the base branch. Then the person allows them as in section 1.
4. Run `pefleet check` and `pefleet doctor`. Repair what comes from you, and report the rest.
5. If you have written rules or requests, and `pefleet help` lists `preview`, look at what a worker gets: `pefleet preview --pipeline NAME --step STEP`. It names the file of each part, and says if one takes the place of another. Files in `.pefleet-project/` are in it only once they are committed and allowed. Look for texts that contradict each other, because pefleet does not. If a file of yours replaces a shipped request, "What a worker reads" in the documentation says what it has to keep.

## 6. At the end

- Say what is set now, and what is still open.
- `doctor` looks at what the goals in the queue need. So it can say nothing yet about a program that only a shipped pipeline needs, such as the GitHub CLI. jq is needed only by extensions of the person's own that use it, and no shipped one. Say that it should run again after the first goal with that pipeline is added, and before the daemon starts.
- Start no daemon and add no goal. For a first trial offer one small goal with `learn`. For a returning user unsure which pipeline fits, offer `pefleet:guide` once.

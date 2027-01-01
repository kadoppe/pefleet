---
name: setup
description: "Set up a repository for pefleet in a short conversation: find out what is missing on the machine, propose a pipeline, a setup command, files to copy and rules, and write what the person agrees to. Use when the person wants to set up, configure or introduce pefleet in a repository, or asks what it needs here. Not for adding goals, and not for a worker that pefleet has started."
---

# Set up a repository for pefleet

You find out what can be found out, and the person decides. Write and install nothing before their yes. Present the setup together. Give each change they can accept independently its own card as in "Before you begin".

## Before you begin

1. **Are you a worker?** If your request tells you to end with a line that begins with `PEFLEET_DONE`, pefleet has started you for one goal. Do that request, and leave the queue alone. This skill is not for you.
2. **Before asking for a decision**, even before a goal exists, read [the card rules](../operate/cards.md) relative to this skill and check for an existing card first. Repeat for pending decisions when you switch skills, resume or receive a reply. If the rules are missing, report the pending decision and why you cannot proceed.
3. Run `pefleet help`.
   - **There is no such command:** say what pefleet does and that it is missing, and point to "Install" in the README. Install it only after a yes. Do not imitate it with agents of your own.
   - **The list has no `wait`:** this pefleet is older than 0.5.0, too old for this skill. Say so, and offer the update as in "Updating" in the documentation. Ask first, because it concerns every repository on this machine that uses pefleet, and daemons that run go on with the old version until they are restarted.
4. Run `pefleet check` for the state directory (STATE). Leave the queue unchanged for advice alone. If work needs a missing queue, check for a wrapper or existing queue before proposing `pefleet init`. Get consent first and keep `.pefleet/` out of Git.
5. Use only commands and options in `pefleet help`. For details see the installed version's README at `https://github.com/kadoppe/pefleet/raw/v<version>/README.md` (use `pefleet --version`) and the pages under "Documentation". If that version is missing, use `main`.
6. Use the person's language and the listed skill names, such as `pefleet:learn`. Skip unsolicited suggestions already made or declined in the available context.

## For this skill

- **This skill needs pefleet 0.7.0.** If `pefleet help` does not list `doctor`, `allow` and `start`, say so and offer the update as above. Do not replace a missing command with steps of your own.
- **The person may have never seen pefleet.** Say what a word means when you use it for the first time: a goal is a piece of work with a result, a worker is the agent that does it, a worktree is the copy of the repository in which it works, a gate is a point where the goal waits for the person, and the daemon is the program in the background that starts the workers.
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
- **The terminal in which the workers run.** If none is set yet, ask `doctor` about each one: `PEFLEET_BACKEND=herdr pefleet doctor`, and the same with `rex`, `tmux` and `orca`, each in a call of its own and not in a loop, which Claude Code may refuse. Propose one that is there, first the one that the person is using. It goes into `STATE/pefleet.conf` as `PEFLEET_BACKEND`.
- **If there is none,** say that the workers need one, so that the person can watch them and answer them. If they have no preference, suggest tmux: the package manager has it, and pefleet can then be started from any terminal. Give the command. "Requirements" in the documentation has the versions, and the others. Install it only after a yes. The rest of the setup does not have to wait for it.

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

- **The pipeline:** the steps that a goal goes through. Here it is only about where work ends: the ones with `-pr` end in a pull request, those with `-trunk` on the local branch. Whether a goal begins with a design (`full-`) or with the code (`quick-`) is decided for each one. "Shipped pipelines and checks" in the documentation has the steps and what they need. If the person wants a warning about large pull requests, suggest `split/size` with `on_fail` set to `warn` if their version documents it. See "How much there is to review" for `PEFLEET_PR_LINES`, `PEFLEET_PR_DELETED` and `PEFLEET_PR_IGNORE`. Check their version’s treatment of target merges before suggesting exclusions for imported lines.
  - If a shipped one fits, name it and write nothing. If the repository does not show which way is meant, offer one line for its instructions for agents, such as "Goals for pefleet end in a pull request (`quick-pr`, `full-pr`)". `add-goals` looks there.
  - Pull requests without CI: with `-pr`, nobody would run all tests. Propose `STATE/pipelines/quick-pr.json` with the step `suite` of `quick-trunk` before `pr`. If the documentation of their version has "On top of a shipped pipeline", write only that difference: `quick-pr` as the `base`, and the step under `insert`, after `impl`. Then later releases still reach it. Otherwise propose a copy of `quick-pr` with the step added, and say that it keeps what it has. "Updating" in the documentation says where the originals are.
  - Whenever the person wants a shipped pipeline with something more, such as one check, propose the same: a pipeline on top of it, with only what differs. Only a copy can take something away. After writing one, show it with `pefleet preview --pipeline NAME`, which says where each step comes from.
  - If there are no tests, say that the person at the gate is then the only check.
  - If the person wants to check commits for private text and their version documents `PEFLEET_PRIVATE_HISTORY_FILE`, see “Check history for private text” in EXTENSIONS.md. Let them prepare the file privately. Never read it. Place `changes/private-history` before the step that pushes, or before `trunk/land`. Later commits need another check.
- **Who has the next move:** if work ends in pull requests on GitHub, and `PEFLEET_FOLLOW` is among the settings in the documentation of their version, propose `PEFLEET_FOLLOW='follow/github'`. pefleet then asks GitHub regularly who has the next move at each gate, and tells the person when it is theirs. It only reads, and needs the GitHub CLI. If they also want gates to open by themselves after the merge, that is `PEFLEET_FOLLOW_APPROVES`, if it is among those settings too. Do not propose that one by yourself.
- **Reviews before a yes:** only if the person says that they approve nothing without having looked at the diff in their review tool. If `PEFLEET_NEEDS_REVIEW` is among the settings in the documentation of their version, propose `PEFLEET_NEEDS_REVIEW=1`, together with `PEFLEET_REVIEW_TOOL`. "Settings" in the documentation leads to what it does.
- **The setup command:** what prepares a fresh clone, such as an installation from the lock file. Prefer a script that is there. Say that it runs as the person, outside of the permissions of the agent. "Running a setup command" in the documentation.
- **Files to copy** (`PEFLEET_WORKTREE_COPY`): only small local settings without which the build or the tests fail. Packages and caches are for the setup command. Say that the worker can read each of them, and point out those that look like secrets. "Copying untracked files" in the documentation.
- **Rules,** first [compare local rules](../operate/update.md#compare-local-rules) using safe summaries from setup. Propose only what the worker would otherwise get wrong here. Compare the same step before and after approved edits. "Prompt files and rules" in the documentation.
- **Limits:** only for a reason that you have found, such as an installation that takes longer than a setup may, a machine that is too small for several test runs at once (`PEFLEET_MAX_PARALLEL`), or a disk that always has so little space that no goal would start (`PEFLEET_MIN_FREE_GB`, if it is among the settings in the documentation of their version). "Settings" in the documentation. If two goals must not use the same port or database at once, that is no limit. Each goal names it as a resource.
- **A policy for new goals:** only if the person has a direction that every goal has to fit, such as a part that is about to be replaced or work that comes first, and only if `pefleet help` lists `--fits`. Offer a few lines for `STATE/policy.md`, without secrets, and say that `add` and `adopt` then refuse a goal without a reason why it fits, and print the file. Write it only after a yes to the exact words. "A policy for new goals" in the documentation.
- **The queue,** with `pefleet init`, and the line `.pefleet/` in `.gitignore`. If the person does not want to change the repository, the line can go into `.git/info/exclude` of this clone (`git rev-parse --git-path info/exclude` has the path, also in a worktree). Your agent may ask before it changes a file in `.git`. If that is refused, give them the line to add themselves, and go on when it is there.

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

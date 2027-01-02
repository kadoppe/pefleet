# Running a queue

What to do with a parked goal is in [When something is in the way](TROUBLESHOOTING.md#dealing-with-a-parked-goal), and how to answer at a gate in [Gates](GATES.md#approving-and-rejecting).

## Talking to an agent about the queue

You can let an agent add goals, report how they are going, and ask you for decisions. From anywhere in the repository, run `pefleet orchestrate` in your terminal. It starts in the main checkout, or the current directory with `PEFLEET_HOME` or outside a repository. The worker settings `PEFLEET_AGENT_KIND` and `PEFLEET_AGENT_ARGS` have no effect on this session.

### Who does the work

On both a new conversation and a resume, `pefleet orchestrate` asks the agent to leave implementation and tests to workers. The agent can inspect the repository, manage the queue, prepare issues and cards, and review what a worker did. For a change it first looks for existing work. If the work is new, it prepares a brief and adds a goal once it has the necessary approvals.

For example, if a release workflow needs issue approval, the agent should tell you which issue is waiting and what it needs. Even in a private directory it should leave the patch, any automatic approval condition and the tests to a worker. A draft is still outside the queue. Ask for the goal ID and check `pefleet list`. A pending goal is queued. A goal marked `running` can keep that state while the terminal is unreachable, and a worker may continue after its goal is parked. If you need to know whether the worker is active now, check its terminal.

For a one-off exception, check for overlapping goals and open a separate coding session. Tell that agent, for example, “Implement and test the release change here outside pefleet, for this task only.” The project's approval rules still apply.

**What pefleet checks.** With a [policy](#a-policy-for-new-goals), `add` requires a reason. With `--from`, it checks [whose issue text counts](ISSUES.md#whose-text-counts) and whether the issue was taken. The division of work depends on the agent following instructions. pefleet cannot intercept edits or shell commands after it starts the agent. Replacing the prompt or losing context can remove the reminder. Ordinary coding sessions and worker permissions stay the same.

### Talking to Codex CLI

Have `codex` on your PATH and [install the skills](#skills-for-codex-cli). For one session try `PEFLEET_ORCHESTRATE_KIND=codex pefleet orchestrate`. To keep this choice, put `PEFLEET_ORCHESTRATE_KIND=codex` in the queue's `pefleet.conf`. Then you can use these forms, replacing UUID with your thread ID and MODEL with a model name.

```bash
pefleet orchestrate
pefleet orchestrate "Which goals need me?"
pefleet orchestrate resume UUID
pefleet orchestrate resume UUID --model MODEL "What changed?"
```

- **Without an ID you start fresh.** Keep the ID from the Codex exit message or ask it to print `CODEX_THREAD_ID` before you leave. Check that the thread belongs to this queue and close it before resuming. pefleet cannot tell whether it is running. The latest conversation in the same directory might be a worker's or about something else, so pefleet never picks it for you. `PEFLEET_ORCHESTRATE_NAME` names the tab in Herdr and Rex only. Changing agents leaves both histories separate.
- **The first message is visible** and can start a turn. Even on resume it includes the queue location, how to get help and how to inspect delays. With no question it asks Codex to wait for you. The full form is `pefleet orchestrate [resume UUID] [--model MODEL] [--] [QUESTION]`. Quote the question as one argument. Put `--` before a question like `resume` or one starting with a dash. Other Codex options are unavailable here. Your Codex permissions still apply.
- **What was tried:** a [real Codex worker in Herdr](TERMINALS.md#what-has-been-tested), and a stand-in for starting and resuming a person's session. Delivery of the first message, resume and use of the skills in real Codex still need a trial.

### Talking to Claude Code

With the default `PEFLEET_ORCHESTRATE_KIND=claude`, start or resume by name as follows.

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
- It can give a [theme](CONCEPTS.md#themes-and-the-focus) to the goals that it adds, by what they are about and not by how important they are. It sets or changes the focus, or the theme of somebody else's goal, only when you ask for it.
- `--pipeline` can drop a check that somebody relies on, such as a run of the tests. An agent uses it only after you have changed the pipeline or said so.
- It reads the answer of the command, and tells you which goals have been passed or wait longer.
- It makes a goal from [an issue](ISSUES.md) with `--from`, and uses `--again`, and `--after-plan` after a goal that [only planned](ISSUES.md#after-a-goal-that-only-planned), only if you have said so. It does not set the label that accepts an issue.
- It gives no answer in [`pefleet inbox`](#answering), and writes nothing into the directory of the cards or of the [verdicts](GATES.md#gate-verdicts-from-other-tools) itself. An answer of yours is only what `pefleet card --take` prints.
- Workers do not change the queue, unless their goal says so.

If you want to be asked each time, have the settings of your agent ask for `pefleet change`. `pefleet.log` has every change.

### Notes for the agent that looks after the queue

Some things only this agent has to know, and neither pefleet nor its skills can know them. Write them into `$PEFLEET_HOME/orchestrator.md`, a text file of any form. Without it, nothing is different.

The [skill](#skills-for-claude-code) `operate` reads it when the agent takes over the queue, and again after its context was compacted, and `add-goals` reads it before it adds a goal. pefleet never reads it and puts it into no request to a worker. It only says where the file is, in `pefleet check` and when a [`wait`](#letting-an-agent-look-after-the-queue) in a recognized agent session ends.

**Keep it short.** The agent reads all of it again after each compaction, and a short file costs little. So write down only what nothing else tells the agent:

| It belongs into | What |
|---|---|
| `orchestrator.md` | What you have decided before, such as work that you have stopped on purpose or what you want to see at a gate. Traps of this machine and this project that the agent meets, such as a check that fails without a reason |
| [`policy.md`](#a-policy-for-new-goals) | The direction that every new goal has to fit, in a few lines. pefleet shows it to whoever adds a goal without a reason |
| [`rules/`](PIPELINES.md#prompt-files-and-rules) | What workers have to know: how to work on the code, and traps that they meet in their worktrees. If both need it, it belongs here too |
| Neither | What pefleet shows itself: the state of goals, what has happened, and what waits. And what is a rule for every queue, because the skills have those |

- **It gives no permission.** With the skills, the agent takes answers, priorities and prohibitions from it, but approves, pushes or merges nothing because of it. Say that in the session. The reason is that a worker without permission checks could write into the file too.
- **Nothing gets in without you.** The agent may propose a sentence, and changes the file only after your yes to the exact words.
- **Put no secrets in it.** The agent sends what it reads to its model.
- **A project cannot bring such a file,** because this agent may approve and push, and takes what is in there for your words. If you make it a link to a file of the repository, or set `PEFLEET_HOME` to a directory that git tracks, others can write it all the same.

### A policy for new goals

A goal that goes against something you have decided, such as a feature for a part that is about to be replaced, is easy to add without a word, by an agent that has not read your notes or by yourself. To stop that, write the direction that new goals have to fit into `$PEFLEET_HOME/policy.md`, a text file of any form. Without it, nothing is different.

With the file, `add` and `adopt` refuse a goal without `--fits REASON`, print the file, and say how to give the reason:

```bash
pefleet add search --prompt-file brief.md --pipeline full-pr --fits "the importer is done, and search is next in the plan"
```

- **pefleet does not judge the reason.** It only makes whoever adds a goal read the policy and say why the goal fits it. Whether that is true stays with you.
- **The reason is kept.** The goal has it in the key `fits`, which [`state`](REPORTS.md#the-whole-queue-for-other-programs) and [`gates`](GATES.md#the-keys-of-gates) show, and `fits.jsonl` in the same directory keeps a line for each goal, also after the goal has left the queue. A reason is kept without the file too.
- **The file is the switch.** An empty file counts, and so does a link that leads nowhere. One that cannot be read stops every `add` and `adopt` until it can. `pefleet check` says when a policy is in force, and when it cannot be read.
- **Keep it short.** It is printed whole at each refusal. Decisions that only the agent needs, and traps, stay in `orchestrator.md`.
- **A project cannot bring one,** and workers never get it. Put no secrets in it, because it is shown to agents that add goals.

### Skills for Codex CLI

Codex may ask to read companion files or run commands. If background commands cannot wake the agent, `operate` can wait in the foreground for a limited time. Do not count on unattended monitoring after a turn ends. In Codex, `give-feedback` uses queue evidence and skips session histories. It still needs jq for the privacy check. The two agents share findings but keep separate dates for the last run so Claude Code can still look at sessions Codex left out.

Install pefleet separately. Updating the binary leaves the skills alone. The [table below](#skills-for-claude-code) describes the skills and their requirements. Choose one way to install them. If you already use links, read [Switching from links](#switching-from-links) first.

#### Install the plugin

These commands were tried with Codex CLI 0.179.0. Check `codex plugin --help` and `codex plugin marketplace --help` on other versions. If your client or policy does not allow plugin installation, use [manual links](#manual-links).

This follows `main` on GitHub. Only register it if you trust future instructions and scripts from this repository. [Codex can refresh configured plugins even when disabled](https://developers.openai.com/plugins/build/plugins). To review each change first, use manual links to a reviewed checkout.

1. Run `codex plugin marketplace list`. If `pefleet` is already there, the root path alone cannot tell you who supplies it. For a user registration, check just `[marketplaces.pefleet]` in `~/.codex/config.toml` (or under `CODEX_HOME`). Expect `source_type = "git"`, `source = "https://github.com/kadoppe/pefleet.git"` and `ref = "main"`. Skip the add command in step 2 if it matches. Stop if it is another source or you are unsure.
2. Register the source once and look for `pefleet@pefleet` in the catalog.

   ```bash
   codex plugin marketplace add https://github.com/kadoppe/pefleet.git --ref main
   codex plugin list --marketplace pefleet
   ```

3. A fresh registration shows `not installed`. Install the plugin and check for `installed, enabled`. Keep the installed root path printed by the first command. The list shows the marketplace source path.

   ```bash
   codex plugin add pefleet@pefleet
   codex plugin list --marketplace pefleet
   ```

4. Restart Codex and open a fresh conversation. Type `$` and select the skill. CLI 0.179.0 reported `pefleet:setup`, `pefleet:learn`, `pefleet:add-goals`, `pefleet:operate` and `pefleet:give-feedback` for both the plugin and links. If your client shows bare names such as `operate`, use the entry it offers. Check the path of the loaded `SKILL.md` if in doubt.

#### Update or remove the plugin

Run `codex plugin marketplace upgrade pefleet` to refresh this Git snapshot. If the command fails, stop and resolve the error. Two old copies can still match. In 0.179.0 this also replaced the installed skills. There is no separate `codex plugin upgrade` in that version. Check `codex plugin list --marketplace pefleet` and compare the installed `skills/operate/SKILL.md` and its companions with those under the listed source. For example, set `source_dir` to the listed plugin source and `installed_dir` to the installed plugin root and run `diff -r "$source_dir/skills" "$installed_dir/skills"`. No output and exit status zero mean the files agree. The version stayed `local` across changes.

Restart Codex and call the skill in a fresh conversation. Old instructions can stay in a conversation. If you still see old text, check for leftover links and the path Codex loaded. If the snapshot is current but the installed files differ, check your client's help. You can remove and add the plugin again after saving any local changes and settings. It will be unavailable until installation succeeds.

To uninstall, run `codex plugin remove pefleet@pefleet`. This removes the installed copy. The catalog still lists it. To stop tracking the source too, run `codex plugin marketplace remove pefleet`. Restart Codex and check that the skills are gone.

**What was tried.** In a disposable home with a local Git repository standing in for GitHub, a fresh Codex app-server listed the five skills available before `guide` and showed a changed description after upgrade. The installed text and helper files matched the source. Removal, switching from links and restoring them were checked too. No live account, interactive picker, GitHub download or in-session reload was tested.

#### Switching from links

Before installing, check `add-goals`, `give-feedback`, `guide`, `learn`, `operate` and `setup` under `~/.agents/skills`. For each existing name, check that it is a link and record the exact path and target for rollback. For example:

```bash
test -L "$HOME/.agents/skills/operate" && readlink "$HOME/.agents/skills/operate"
```

Only if it points to the corresponding skill in your known pefleet checkout, use `unlink "$HOME/.agents/skills/operate"` for that link. Substitute each name separately. Leave other files, directories, broken links and uncertain targets alone. Resolve conflicts before proceeding. Keep the checkout. Install the plugin only after detaching the old pefleet links. Restart and check for one copy of each skill from the installed root.

To undo the switch, uninstall any installed copy first. Recreate each recorded link with `ln -s "$target" "$link"` only after checking both `test ! -e "$link"` and `test ! -L "$link"`. Restart and check the paths again.

#### Manual links

Use a dedicated checkout of pefleet that you trust and keep in place. The binary update does not install skills. The following links the same directories that the Claude plugin uses into [Codex's user skills directory](https://developers.openai.com/codex/skills/). They apply to all projects. Run the block in Bash. If you already have such a checkout, skip the clone and set `source_dir` to its `claude-plugin/skills` directory.

```bash
(
  set -e
  git clone https://github.com/kadoppe/pefleet.git "$HOME/pefleet-skills"
  source_dir="$HOME/pefleet-skills/claude-plugin/skills"
  dest="$HOME/.agents/skills"
  mkdir -p "$dest"
  skills=(add-goals give-feedback guide learn operate setup)
  for skill in "${skills[@]}"; do
    test -f "$source_dir/$skill/SKILL.md"
    if [ -e "$dest/$skill" ] || [ -L "$dest/$skill" ]; then
      echo "Already exists: $dest/$skill" >&2
      exit 1
    fi
  done
  for skill in "${skills[@]}"; do
    ln -s "$source_dir/$skill" "$dest/"
  done
)
```

Restart Codex and choose the skill as above.

Check a link with `readlink "$HOME/.agents/skills/operate"`. To update, run `git pull --ff-only` in the dedicated checkout and restart Codex. To remove a skill, check its link first and use `unlink "$HOME/.agents/skills/operate"` for that link, substituting the skill name. If a name is already taken, leave the existing skill alone until you have decided which to keep.

### Skills for Claude Code

This repository has a plugin for Claude Code with these skills. They tell the agent you talk to how to work with pefleet:

| Skill | You say, for example | What the agent does |
|---|---|---|
| `/pefleet:setup` | "Set up pefleet here" | Finds out what is missing, proposes a pipeline, a setup command, files to copy and rules, each with its reason, and writes what you agree to |
| `/pefleet:guide` | "I keep adding issues one at a time. Can this be easier?" | Suggests one next step and helps configure it on request |
| `/pefleet:learn` | "Show me pefleet with a small goal" | Takes one small goal from adding it to your approval or rejection, explains each step, and cleans up. Nothing is pushed |
| `/pefleet:add-goals` | "Let pefleet add full-text search, and fix the two open bugs in the import" | Looks whether the work fits earlier decisions and is still needed, cuts it into goals, shows them to you, and adds them |
| `/pefleet:operate` | "Take over the queue. What do you need from me?" | Finds out how the goals are doing, waits for events, looks at results at gates, deals with parked goals, and reports |
| `/pefleet:give-feedback` | "What could pefleet do better? Draft some issues" | Looks at the records of the queue and at what you have typed in your sessions, and drafts issues for pefleet without private details. See [Feedback about pefleet](#feedback-about-pefleet) |

```bash
claude plugin install pefleet --marketplace https://github.com/kadoppe/pefleet.git
```

Restart Claude Code after that. A version older than 2.1.292 needs two commands: `claude plugin marketplace add https://github.com/kadoppe/pefleet.git` and `claude plugin install pefleet@pefleet`. `setup` and `learn` need pefleet 0.7.0 or later, the others 0.5.0. `give-feedback` also needs jq, and sees more with 0.8.0.

In either plugin, describe what you want, for example “My reviews are scattered across terminals.” Choose `pefleet:guide` if the agent misses the request. It checks installed help and queue status and explains a benefit, a cost and how to check the result. Asking for an explanation changes nothing. For a change, review the scope and how to undo it before agreeing. Older versions may only support a manual workflow. Hosts without skill support can use the linked documentation directly.

- The agent uses them when they fit what you say. You can also type their names. They work in every session, also in one that you did not start with `orchestrate`.
- **`operate` reads files next to it,** such as the one about merging, when it needs them. They are in the directory of the plugin and not in your project, so Claude Code can ask you before it reads one, and the queue waits for your answer meanwhile. To allow it for good, put `"Read(~/.claude/plugins/cache/pefleet/**)"` into `permissions.allow` in `~/.claude/settings.json`. If you have set `CLAUDE_CONFIG_DIR`, the plugins are there instead of in `~/.claude`. If `~/.claude` is a link, as with some managers of dotfiles, add a second rule with the real path, such as `"Read(~/dotfiles/.claude/plugins/cache/pefleet/**)"`, because Claude Code wants both allowed.
- **No skill gives workers more permissions** unless you ask for that. `setup` and `learn` tell you what a worker may do on your machine before the first one starts.
- **Approving stays your decision,** unless you tell the agent what it may approve. But it deals with parked goals by itself where no decision of yours is needed: it answers a worker from the text of the goal, lets it go on, sends it back to repair a mistake, or accepts a step that was finished late. It also sends back a design that only plans too much checking. It tells you about all of this. These are instructions to an agent and no lock: what it can do is up to your settings for Claude Code.
- **Updates:** auto-update is off by default for marketplaces that are not from Anthropic. To turn it on, run `/plugin` in Claude Code, go to the **Marketplaces** tab, select `pefleet` and turn auto-update on. Claude Code then updates the plugin after a session starts, and loads the new version at the next start at the latest. To update by hand, run `claude plugin marketplace update pefleet` and `claude plugin update pefleet@pefleet`. Then type `/reload-plugins` in a session that runs, or restart it. A skill that the agent has called already stays in the conversation as it was, so let it call the skill again. The skills come from the branch `main` of this repository and not from a release, so updating pefleet itself does not update them. The first `pefleet wait` after such an update [tells the agent](#letting-an-agent-look-after-the-queue), which then asks you.

### Feedback about pefleet

`/pefleet:give-feedback` looks for what pefleet could do better, and drafts issues for this project. **Nothing is filed before you have seen the exact text and said yes to it.** Each draft says how often the problem was seen. What your version can do already, or what an issue says, is not drafted. "Nothing today" is a usual answer.

- **What it reads:** `insights`, `times`, `list`, the log and the queue. In Claude Code it also reads what you typed and which pefleet calls failed in your sessions in this repository and its worktrees. Sessions of workers are left out, and so are those that you started in a subdirectory. With [`PEFLEET_TRANSCRIPT=0`](REFERENCE.md#settings), it leaves out the sessions.
- **Where that goes:** it stays on your machine, except that the agent sends what it reads to its model, as always. A script replaces what looks like a secret in the sessions before that. It does not know every form, and the log and the queue are read as they are.
- **What is public:** only a text to which you have said yes. It should have no names, paths, links or quotes. The agent looks for them with a script and by reading, and neither can know every name of a customer. **So read it as if your customer did.** It is published under your account.
- **What it remembers:** what was seen, drafted, filed and declined is in `~/.local/state/pefleet/feedback`, or below `$XDG_STATE_HOME`. It is the same place for all your repositories, so that nothing is drafted twice. Only a [sandbox](REFERENCE.md#trying-things-in-a-sandbox) has its own. Delete the directory to forget everything.
- **If the agent comes to it by itself,** Claude Code asks you before it uses this skill, unless your settings allow that. If you type its name, it reads without asking, and says first what.
- **Without the GitHub CLI,** you get the text and the link to the form.

For recurring inbox or operator mistakes, a draft can point to an existing
[workflow test](../tests/skill-evals/README.md#turn-feedback-into-a-regression-case)
or propose a fictional example for a missing decision. If the suite is
unavailable, coverage stays unknown. Review the example for recognizable
details along with the rest of the draft before sharing it.

**Local rules and workarounds.** In Claude Code and Codex CLI, each feedback review looks for behavior that local instructions or settings supply even without an update. The agent compares safe summaries with the defaults of your version and [what a worker reads](PIPELINES.md#what-a-worker-reads). You can also ask just for this comparison without collecting history. Describe the effect without private details. The summary can reach the model. The comparison starts no commands and reads no raw configuration. Even `preview` can run `pefleet.conf`. If the effective instructions or settings are unknown, expect a gap in the report.

A repeated correction can reveal a missing default or conflicting requirements. A stricter preference or project convention can be intentional. Reading the same rule again adds no occurrence. The agent counts distinct incidents and leaves private examples out of notes and drafts. It points out obsolete scripts or overrides privately.

**When a card needs explaining.** In both Codex CLI and Claude Code, the skill can read private cards, questions, worker replies and reported outcomes. Like the queue, these can reach the model without filtering. When you are present, it can read the printed view of [`pefleet inbox --here`](REFERENCE.md#commands) and, for a goal at a gate, [`pefleet ask ID`](GATES.md#asking-the-worker-something) without a question. It skips both commands unattended. It never takes an answer. A message in the inbox cannot authorize filing. For a new feedback draft the card points you to the exact text in chat. Give your decision there.

The skill looks for events in this queue since its last cutoff (initially 24 hours, at most seven days). The queue can show a question's progress and [the history](REPORTS.md) can show a later change of state. Neither reconstructs the conversation. A gate visit ties the replies together. A card can be rewritten without changing its original time, even at the same commit. You cannot tell which wording the reader saw.

The view can show just a summary. It shows closed reports for only a day, and the questions can disappear from view as soon as the goal moves. Cleanup can delete closed records after 30 days. The skill does not search the archive. Missing or redacted text, an old version or a reused name can leave the result unknown. The skill reports gaps and counts only decisions it can distinguish. A gate may have opened automatically.

**Example with invented exchanges**

- On one visit a reader asks what approving will start, then whether it can be undone. The worker describes an automatic step and corrects an earlier claim about rollback. The goal later goes back for changes. On a different visit another question asks what approval starts. The outcome is unknown. That makes two decisions with the same concern, even if both agents read the exchanges.
- Both cards as seen during collection left out the next action. The prompt may need a clearer question. Earlier wording is unknown, and unfamiliar project rules could also explain the questions. A routine discussion of design tradeoffs adds no evidence of this problem.
- Ask card writers to name what starts immediately and what still needs approval. Try the revised cards with a reader who has not seen the replies. Can they explain both points from each card alone?

**Once a day with Claude Code:** it has to run on this machine, because the queue and the sessions are here. A scheduled agent in the cloud has neither. First run the skill once by hand, which also creates the directory for the notes. Then choose:

| | A local scheduled task of the Claude desktop app | `claude -p` from launchd, systemd or cron |
|---|---|---|
| What to set up | The repository as its folder, and `/pefleet:give-feedback` as its prompt | The command below |
| What has to run | The app, and the machine | The machine. Claude Code has to be logged in for such a job too |
| If nobody is there | The question waits in the session of the task | It leaves drafts, and files nothing |

```bash
cd /path/to/repository && claude -p "/pefleet:give-feedback unattended" \
  --permission-mode dontAsk --no-session-persistence \
  --allowedTools "Bash(pefleet help)" "Bash(pefleet check)" "Bash(pefleet --version)" \
    "Bash(pefleet doctor)" "Bash(pefleet list)" "Bash(pefleet times)" "Bash(pefleet insights *)" \
    "Bash(printenv PEFLEET_TRANSCRIPT)" "Bash(printenv PEFLEET_TRANSCRIPT_ROOT)" \
    "Bash(printenv XDG_STATE_HOME)" "Edit(~/.local/state/pefleet/feedback/**)" \
    "Bash(gh issue list -R github.com/kadoppe/pefleet --state all --limit 1000 --json number,title,state)" \
    "Bash(gh issue view * -R github.com/kadoppe/pefleet)" \
  --add-dir ~/.local/state/pefleet/feedback \
  --disallowedTools "Bash(gh issue create *)" "Bash(gh issue new *)" "Bash(gh issue comment *)" \
    "Bash(gh issue edit *)" "Bash(gh api *)"
```

- **`unattended` tells the agent that nobody answers,** and `dontAsk` refuses whatever would need an answer, such as filing an issue. But what your own settings allow stays allowed, for example with a rule such as `Bash(gh *)`. `--disallowedTools` goes before that for the usual commands that publish something. It cannot name every way.
- Run the command by hand first, and look at what it prints. A job can have another `PATH`, and may not find your login.
- The next time you call the skill yourself, it shows the waiting drafts first, and says if a run could not read something. There is no notification.
- A day that was missed is not lost, because each run begins where the last one ended, up to 7 days back.
- With `XDG_STATE_HOME`, put its path in place of `~/.local/state`, also in the rule. A rule needs `//` before an absolute path, as in `Edit(//data/state/pefleet/feedback/**)`.
- Use one job for each repository. If `pefleet check` names a directory for the state that is not in the directory where the job starts, add it with `--add-dir`.
- Each run uses tokens, also if it finds nothing.

## Preparing a release after selected goals land

Ask the operator to prepare a release decision after the goals you name, or after those in the queue now. The operator records that list once. A later goal can change what would ship, but it cannot extend the wait. The local daemon and a worker with access to the checkout, queue evidence, notes and cards do the work. You can close the chat. After a stop, restart [the daemon](#the-daemon) in the same queue.

Follow the [operator recipe](../claude-plugin/skills/operate/release.md) for the brief and two steps. Keep the request ID, selected goals, target branch and previous release commit in a private directory outside the worktrees. Set `request_dir` to its absolute path. With the recipe's files, for goals `a` and `b` targeting local `main`, run this in the queue:

```sh
pefleet add proposal --prompt-file "${request_dir:?}/brief" --base main --after a,b --steps-file "${request_dir:?}/steps.json" --ask-person
```

Use a fresh ID for a new request. If interrupted, look up the original goal and its saved notes before retrying. Keep the same ID. [Cleanup](WORKTREES.md#cleaning-up) can remove a worktree before you finish adding the goal. Check the archived result and landing evidence before leaving that ID out of `--after`. Keep it in the brief. If a goal was removed or the proof is missing, stop and identify the gap. While waiting, check `pefleet state` for a blocked prerequisite.

`--after` waits for completion. `--base` starts the worker from the named target. The worker checks what actually landed and lists other changes since the previous release, including those that landed while it worked. These checks and reuse of an existing proposal depend on the worker following the brief. The queue cannot prove a squash or detect every reverted change for you.

In `inbox`, approving `release-decision` acknowledges the proposal and ends the goal. Nothing is published. The card can outlive a change to the target. Check the proposed commit and range again before separately authorizing any release.

## Changing a goal in the queue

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
| `--prompt TEXT`, `--prompt-file FILE` | Another prompt, or one [from a file](REFERENCE.md#a-text-from-a-file). The answer has the old one, because the log does not | It starts |
| `--pipeline NAME` | The steps that it has not begun, from this [pipeline](PIPELINES.md#shipped-pipelines-and-checks) | It is done, or has begun a step with `past_limit` |
| `--theme NAME`, `--no-theme` | Another [theme](CONCEPTS.md#themes-and-the-focus), or none. It decides about the next steps of a goal that runs | It is done |
| `--first` | Ahead of all others that are not done | It is done |
| `--ahead-of ID` | Directly ahead of this one, unless it is ahead already | It is done |

`add` has `--first` and `--ahead-of` too.

- **A place counts within a group** of [the order above](CONCEPTS.md#who-goes-first). So `--first` puts a new goal ahead of other new ones, and goals under way still go first. It needs a free slot like any other. [`urgent`](CONCEPTS.md#putting-a-goal-first) is for a goal that cannot wait for that. Among urgent goals, the place decides. `change` leaves the mark as it is.
- **A place does not go past [the focus](CONCEPTS.md#themes-and-the-focus).** Goals of a theme in focus go before others of their group, wherever they are in the queue. The answer names them.
- **The order of `after` matters,** because the branch starts from the first one and the others are merged into it. New ones go to the end. The last line says what the branch will start from. Without a dependency, the goal starts without that work.
- **A goal has started** as soon as a round launches it. From then on, use `tell` while it runs, `reject` at a gate or `continue` when parked. One exception: if a goal was parked before it had a directory, for example because the results of two others cannot be merged, it can still be changed. That counts after `continue`.
- **`rm` refuses a goal that others name in `after`,** also if these are done, and says which. Use `--not-after` for each of them first, or remove them before it. Only next to a damaged goal, where `change` does not work, `rm` removes it anyway. Then rounds do not run and nothing can be added until you have used `--not-after` with the ID that is gone, for one goal after the other.
- **pefleet counts how often a goal was passed** by others that you have put ahead of it. `list` shows `passed 2 times` under NOTE from the second time on, until the goal starts. It changes nothing about the order. Goals that go first because of the order above do not count.

### Adding instructions

If you remember another release check while the worker is busy, run
`pefleet tell release "Check the archive too"`. pefleet appends the text to the goal's
`notes.md` before sending it to the current worker. The step and its completion token stay the same.
The worker may already be finishing. Check its answer to see whether it did the extra work.
In Herdr and Rex, a new transcript entry for this particular addition can confirm that
Claude Code received it, even while the worker stays busy. A queued instruction counts as received.
If delivery is uncertain, look before sending again. A note records the request even if delivery fails.
The daemon does not replay notes. If another `tell` is still sending to this worker, wait
for it to finish before adding more.

If the goal is already `done` and still in the queue, use
`pefleet tell release "Check the archive too" --to verify`. Name a work step at or before the
current step, or `main` for a goal without steps. The goal waits for its turn with the text saved
as feedback, as after a rejection. The steps from there on run again, including their gates.
Earlier commits and work that other goals have already started stay in place.
Start the daemon if it has ended. Wait for any errand or check to finish first.

### Other steps

A goal has its own copy of the steps, so an edit of a pipeline changes nothing for goals in the queue. `change --pipeline` gives them the new steps, one goal at a time:

```text
$ pefleet change search --pipeline quick-trunk
quick-trunk is /home/me/app/.pefleet/pipelines/quick-trunk.json
search: impl, await-review, land (gone: suite)
It waits for a person at 2/3 await-review
```

- **What the goal has begun stays as it is.** After that comes what the pipeline has after the last of these steps. A goal that has not started gets the whole pipeline, and so does one after `reset`. After `continue` without its worker, a goal is `pending` too, but keeps its first step.
- **A step that the goal only waits for has not begun.** If it is gone, the goal arrives at what comes in its place, as here. But it stays if a worker can have done something for it: it was given the step, you have sent the goal back there, or the goal was parked or taken over there. Only what happened since the goal came to the step counts. If you have approved it again, after a rejection or because it went [back to its gate](PIPELINES.md#back-to-the-gate), the step after the gate has not begun.
- **A gate that the goal has come to stays, with its own [conditions](GATES.md#gates-that-open-by-themselves).** If they are being asked, the answer still counts. The goal then goes on with the new steps.
- **The checks of a step go with it.** Without `suite`, nobody runs all tests.
- **Later steps must not need what a step that is gone would have written.** The request of `land` can name a file of `suite`, for example. pefleet cannot see that, so look at the requests of the pipeline.
- **A text that you gave with [`approve --tell`](GATES.md#approving-and-rejecting) goes with the step that it was for,** if no worker has it yet. The answer says so. The text is still in `queue.json`, under `instructions`.
- If another goal waits for a step that would go, the change is refused. The answer says what to change first.
- The first line says which file was read, and for a pipeline [on top of a shipped one](PIPELINES.md#on-top-of-a-shipped-pipeline) also its base. The pipelines that come with pefleet are those of the daemon while it runs, so after an update, restart it first.
- **This is how a new release reaches a goal in the queue** whose pipeline is on top of a shipped one: it got the steps of the old version when it was added.
- A changed request in `prompts/` needs no command. It is read when the step begins.

## The daemon

With [Planned intake](ISSUES.md#start-implementation-from-planned) enabled the daemon stays up to discover work even when the queue is empty or `PEFLEET_WAIT_HUMAN=0`. A malformed binding keeps it up to report the problem. Stop and restart it after configuration changes.

`pefleet start` starts the daemon in the background and returns when it runs. If it does not, `start` says why. The daemon goes on when you close the terminal or end the agent session in which you started it. `pefleet stop` ends it. If the daemon is busy for longer than 10 seconds, `stop` says so and leaves it to finish. One that never finishes, for example because the terminal does not answer, ends at once with a second `stop`. A goal can then end up parked. There is one daemon for each queue.

`pefleet run` does the same in the foreground, for when you want to watch, or for a service manager such as launchd or systemd. It ends with Ctrl-C and with its terminal.

**A service manager goes by the exit code of `run`:**

| It ended because | Exit code |
|---|---|
| nothing is left to do without a person | `0` |
| of `pefleet stop` | `0` |
| of a signal from somebody else: SIGTERM, SIGINT as with Ctrl-C, or SIGHUP | `130` |
| it could not start or go on, for example because `.pefleet` is gone | `1` |

- **To start it again after a failure only,** use `Restart=on-failure` in systemd, or `KeepAlive` with `SuccessfulExit` set to `false` in launchd. Then it stays down after `pefleet stop`. With `Restart=always`, or `KeepAlive` set to `true`, it is started again whatever the code is, so stop it through the service manager: `systemctl stop`, or `launchctl bootout`. `launchctl stop` is not enough, because launchd can start it again.
- **`systemctl stop` sends SIGTERM itself.** systemd does not start the daemon again after that, but takes 130 for a failure. `SuccessExitStatus=130` in the unit prevents that.
- **A second `pefleet stop`** that cuts off a busy daemon kills it with SIGTERM, so there is no exit code. For systemd that is a clean end, except with `Type=oneshot`. launchd can take it for a failure and start the daemon again. Then use `pefleet stop` once more, or `launchctl bootout`.

- **What it does** is in `$PEFLEET_HOME/pefleet.log`, also if it crashes: look for `CRASH` and `ERROR`. `tail -f` shows it as `run` would.
- **Whether it runs:** `list` says so if no daemon runs although there is something to do. [`wait`](#letting-an-agent-look-after-the-queue) reports it too. If none runs, and the log has neither `RUN finished`, `RUN stopped` nor `the daemon has stopped` after the last `RUN started`, it was killed. After a restart of the computer, start it again.
- **When it cannot write the queue,** for example because the disk is full, you are notified once, and the log says why. The goals wait where they are. When writing works again, they go on by themselves. If it fails again within five minutes, you are notified only if it still fails after them. If you stop the daemon before that, a goal that was being launched is parked at the next start.
- **When it cannot read the queue,** for example because a comma is missing after you have edited `queue.json`, the same happens: one notification, one entry in the log, and all goals wait until the file is repaired. `list` and `check` say what is wrong. pefleet writes nothing to such a file. One that you are just saving does not count, because the daemon looks again after a second. If a newer pefleet has written the queue, leave the file alone, update pefleet, and stop and start the daemon.
- **When a value in the queue is wrong,** such as `"timeout_min": "1h"`, or when two goals have the same ID, the same happens too. The notification and the log name the goal and the key, as in `a: timeout_min: not a number`, and so do `list` and `state`, which still show all goals. All goals wait and not only this one, because the others can depend on it or need what it holds. Workers go on with what they have, and nothing that they or a check have answered meanwhile gets lost. After the repair, everything goes on by itself, also a goal that was being launched. If several values are wrong, the log names the next one after you have repaired the first. If it is still there five minutes after the last notification, you get another one. If you do not need a goal with a wrong value any more, `done` and `rm` work on it all the same. If you stop the daemon before the repair, a goal that was being launched is parked at the next start. `start`, `run` and `tick` refuse such a queue.
- **When it ends by itself:** when nothing is left to do without a person, and no goal waits for one. If you add a goal after that, start it again.
- **Its environment** is that of the shell in which you typed `start`. This includes `PATH`, with which it finds your terminal's command, git and `gh`, and all `PEFLEET_*` variables. After a restart from another shell they can be different. Put what it needs into [`pefleet.conf`](REFERENCE.md#settings), which can also set `PATH` with `export`.
- **A named session of Herdr:** in its panes, Herdr says which session pefleet has to use. If you start the daemon elsewhere, set `HERDR_SESSION` to the name. The default session needs nothing.
- **Started by an agent:** if the shell of the agent has a sandbox, the daemon stays in it and may not reach the terminal of the workers. Let the agent run `pefleet start` outside of it.
- **Directory:** with `PEFLEET_HOME`, the daemon works in the directory in which you start it. Do not use a worktree that will be removed. If you remove or move `.pefleet` itself, the daemon ends before its next round.
- **On macOS**, access to folders such as Documents and Desktop belongs to the app in which you started the daemon. We do not know what happens to it when you quit that app. If git or a check then fails with `Operation not permitted`, start the daemon again.
- **On Linux**, the daemon and the workers in tmux go on after you log out, with the defaults of Ubuntu 24.04. `pefleet start` is all you need. Only if systemd is set to end your processes then (`KillUserProcesses=yes`), start the daemon like this, in your repository:

  ```bash
  sudo loginctl enable-linger "$USER"    # once
  systemd-run --user --same-dir -p KillMode=process pefleet run
  ```

  - It takes both commands. Without the first one, systemd ends the daemon soon after your last logout. With the first one alone, it still ends what `pefleet start` has started.
  - Whenever you start the daemon again, use the second command in place of `pefleet start`. An agent that looks after the queue has to do the same, so tell it.
  - `systemd-run` does not say whether the daemon stays up. If `pefleet list` says that none is running, `journalctl --user -u <unit>` has the reason. `systemd-run` has printed the name of the unit.
  - `KillMode=process` keeps the workers. The tmux server in which they run can belong to the same unit as the daemon, and without this setting systemd ends it together with the daemon, also at `pefleet stop`. A server that `pefleet start` has started before goes at your next logout, so change over when no worker is busy. A unit file of your own needs the setting too.
  - A unit does not get the environment of your shell. So its `PATH` lacks `~/.local/bin`, where the installer of Claude Code puts `claude`. Put what the daemon needs into `pefleet.conf`, such as `export PATH="$HOME/.local/bin:$PATH"`. If you use `PEFLEET_HOME`, pass it on with `--setenv=PEFLEET_HOME`.

### When little disk space is left

With less than 5 GB free, no new goal starts, and you are notified once. Goals under way go on, because they need what is left, and only their end frees some again. New ones start by themselves as soon as that disk has a fifth more than the limit, which is 6 GB.

- **Which disks count:** the one with `$PEFLEET_HOME`, and those with the worktrees of unfinished goals, also of goals that get theirs later. If one of them is short, no new goal starts. The directory for temporary files does not count if it is on another disk.
- **What says so:** `list` shows `disk` under WAITING-ON and the reason under NOTE. `doctor` has the reason too, and `wait` reports it once as a `warning`. `doctor` looks anew, and the others say what the last round has found.
- **To make room,** look at the done goals in `pefleet list`. The notification counts recorded worktrees. During a shortage, `list` and `doctor` say which ones to review and give a reason for keeping each of the others, even with `PEFLEET_TIDY=0`. They check this queue, so a worktree may be on another disk. For each [candidate](WORKTREES.md#cleaning-up), check the worker's screen and open pull requests before choosing individual IDs for `pefleet clean ID`.
- **If you always have little space and do not mind,** set `PEFLEET_MIN_FREE_GB=0` in [`pefleet.conf`](REFERENCE.md#settings), then stop and start the daemon. Another number sets another limit.
- If the space goes up and down around the limit, you hear of it again after an hour at the earliest, and only if too little is left then. The log has every change.
- "Under way" means everything but `pending`. If the worker of such a goal is gone, the goal gets a new one, also now. A goal that is `pending` again, after `reset`, or after `continue` at its first step when its worker is gone, counts as new.
- If the system does not say within 2 seconds how much is free on a disk, for example because a network is gone, that disk does not count.

### When the agents have reached their usage limit

Plans for Claude Code have limits for some hours or a week. If a worker meets one, its goal stays `running` and waits with its session, its slot and its resources. It is not told to carry on, not parked, and its timeout does not count. No goal starts and no errand begins that would meet the same limit, and the order in the queue stays. You are notified once, and not for each goal.

Two minutes after the end that Claude Code has named, pefleet tells the waiting workers to carry on where they stopped. Once one of them has had an answer, new goals start again too.

- **If the limit ends earlier,** for example because you have bought more usage or the limit was reset, use `pefleet continue ID` on one of the waiting goals. If its worker gets an answer, all others go on by themselves. If not, it waits again. A goal on an [errand](EXTENSIONS.md#watching-goals-that-wait) takes no text with it.
- **What says so:** `list` shows `usage-limit` under WAITING-ON, and under NOTE how long the limit lasts. [`state`](REPORTS.md#the-whole-queue-for-other-programs) has the same, and `wait` reports it once as a `warning`.
- **If Claude Code does not say when the limit ends,** pefleet tries again after 2, 4, 8 and 16 minutes and then every 30. You are notified once the second try has failed, or after half an hour, and then once a day while it lasts. An end that has passed already or is more than 35 days away counts as none.
- **Which goals wait:** those whose agent is started with the same arguments, that is the same agent, from `PEFLEET_AGENT_KIND` or `--agent-kind`, and the same `PEFLEET_AGENT_ARGS` and `--agent-args`. Some limits are only for one model, so goals with another one go on. If the limit is for all models, they meet it themselves and wait too.
- A waiting goal keeps its slot. If you add goals for another model while all slots are taken by waiting ones, raise `PEFLEET_MAX_PARALLEL`.
- If the terminal does not answer when the time has come, the timeout of the goal begins anew, and it is parked after that as usual.
- If the worker of a waiting goal ends, the goal is parked as usual. If no goal is left that has met the limit, the next one starts and finds out whether it still holds.
- The time at the limit counts as work in [`times`](REPORTS.md#where-the-time-goes) and `insights`.
- pefleet reads the limit from the transcript. It cannot see one for an agent other than Claude Code, or if there is no transcript. Such a worker counts as [stalled](TROUBLESHOOTING.md#stall-detection).

## When a goal waits for a person

You get a notification when a goal waits for you at a gate, when its worker is at a dialog, when it is parked, when a parked goal turns out to meet its completion conditions after all, when a watcher or a failed errand needs you, and when an errand starts a [new worker](EXTENSIONS.md#if-the-worker-is-gone). At a gate that its pipeline has marked, the title says that it needs a [quick decision](PIPELINES.md#quick-decisions), and `list` names these goals below its table.

**On a machine without a desktop, such as a server, `notify-send` cannot show anything**, and pefleet needs it there for workers in Rex and tmux. Herdr shows notifications itself, but its pop-ups can be switched off in its configuration. In both cases, set `PEFLEET_NOTIFY` to [a program of your own](TERMINALS.md#terminals-and-agents) that reaches you, for example by mail or chat. If the program for notifications is missing, fails or takes too long, or Herdr says that it has shown nothing, the log has a warning with the reason, once for each reason until the daemon is restarted. The goal waits all the same, and `list` shows it.

After a break, [`pefleet recap --since 8h`](REPORTS.md#returning-to-a-queue) shows what still needs you and what finished or moved in this queue, even if the monitor already reported it.

To see all that waits for you, with what it is about, use [`pefleet inbox`](#everything-that-needs-you-in-one-place).

While any goal is at a gate or parked, or is done and still watched, the daemon keeps running, so your decision takes effect in the next round. It also stays for done goals that you have not merged yet, and for those that it cannot clean up, and names them in the log. The exception are goals that got to a step with `push`: their work may be merged on a server, in a way that pefleet does not see. Stop it with `pefleet stop`. The workers and the queue stay as they are, and `pefleet start` picks them up again. The exception is a goal that was just being launched: it can end up parked at the next start, because nobody knows how far the launch got. `continue` launches it again. With `PEFLEET_WAIT_HUMAN=0`, the daemon exits when there is nothing left to do without a person. It never exits during an errand, or before a parked goal has gone [back to its gate](PIPELINES.md#back-to-the-gate).

### A worker at a dialog

When a worker asks for an approval or an answer in the middle of its work, you get a notification at once. The goal stays `running`, and `list` shows `at a dialog for 1m20s`. [`pefleet state`](REPORTS.md#the-whole-queue-for-other-programs) says that it needs a person. Answer the dialog in the worker's terminal, and the goal goes on. You do not need `continue`.

If the dialog is still there after `PEFLEET_DIALOG_SECS` (3 minutes), the goal is parked. An errand fails then, and its goal stays where it is. `PEFLEET_DIALOG_SECS=0` parks at once.

- **Two dialogs in a row can look like one.** pefleet looks only once in a round. If the next dialog opens before that, you get no second notification. The 3 minutes then count from the last entry in the transcript, also that of a subagent, so the goal can be parked later.
- **Some dialogs go away by themselves.** In auto mode and with `--dangerously-skip-permissions`, Claude Code 2.1.281 and later waits two minutes for an approval of a dangerous `rm`. Then it refuses the command, and the worker looks for another way. It does the same when auto mode has blocked several actions in a row. Most other dialogs stay until somebody answers.
- **One dialog is an offer and has nothing to do with the work.** When auto mode has blocked several actions, Claude Code can ask "Teach auto mode about your environment?" at the end of a turn. If it is open when pefleet wants to send the next request, the goal is parked. Close it in the worker's terminal and use `continue`. To keep it away, put this into `~/.claude/settings.json`, or into the `.claude/settings.json` of your repository and commit it. Then it counts for everybody who works there, and for goals that start from that commit:

  ```json
  { "skillOverrides": { "auto-mode-setup": "off" } }
  ```

  This comes from the documentation of Claude Code, which describes [the entry](https://code.claude.com/docs/en/auto-mode-config#turn-off-auto-mode-setup) and says that it [may be in any settings file](https://code.claude.com/docs/en/settings-reference#skilloverrides). We have not tried it in a session yet. It also takes away the command `/auto-mode-setup`, in your own sessions too. Auto mode itself stays as it is. pefleet does not change your settings.
- While the worker is at a dialog, the goal keeps its slot and its resources, and its time limit goes on.
- A dialog that opens at the start of a worker, such as the one about trust, parks the goal at once. So does one that is in front when pefleet wants to send a request. In both cases, use `continue` after you have answered it.
- If it is the question of Claude Code whether to trust the folder, the reason in `list` and in `inbox` says so, and how to get to the worker. Claude Code asks it once for each repository. `add` warns when a goal is the first of the queue in a repository other than that of the queue, because nobody can see beforehand whether the agent trusts it.

### Everything that needs you, in one place

`pefleet inbox` shows everything that needs you, from all your queues, with the text that you need to decide. Keep it open beside the chat, where a question scrolls away. You can [answer there](#answering), in the chat, or with the commands of pefleet.

An answered card can still be waiting for the operator. For a [monitored queue](#when-you-expect-continuous-monitoring), look above the cards for a collection warning. It needs no answer and does not count as a card. Use `pefleet inbox | cat` to read all warnings and cards when space is short, or `pefleet inbox --here` in the affected queue.

Suppose your agent spots a bug. You may want to file an issue and leave the fix for later. The Claude Code and Codex skills ask for those decisions separately, even before there is a goal. They also use cards for design, setup and releases. Ordinary questions and updates stay in chat. You can choose another channel. A request you already authorized needs no second yes.

The skills tell the agent to check for an existing card when it changes skills or resumes, announce the title in chat and continue your request within the scope of your reply. Without a queue it can [write a named card](#writing-a-card) from the project directory. Look for that card in plain `pefleet inbox`. If it cannot write one, it should tell you why and what still needs deciding.

pefleet checks the card fields and protects unread answers from replacement. It cannot see a decision made only in chat or tell whether two differently named cards ask the same thing. Tests check the shared instructions and the card commands. Recognizing a decision, reusing the right card and following up depend on the agent.

For one project, start `pefleet inbox --here`. It uses the queue of the current directory or the one you name with `PEFLEET_HOME`. It skips discovery, so no other queue's `pefleet.conf` runs. The heading says `inbox --here` even on a narrow screen and in printed output. The list, counts, hidden items, answers and actions stay with that queue as the view refreshes.

If the queue is missing at startup, the command fails and shows where it looked. Check for a stale `PEFLEET_QUEUE` first. It selects a file directly, so changing the directory alone may have no effect. Use `unset PEFLEET_QUEUE` for a stale shell setting. Check `pefleet.conf` too, since it can set both `PEFLEET_QUEUE` and `PEFLEET_HOME`.

If you already have a queue, use your project's wrapper or replace `<queue-dir>` with the absolute path to the trusted directory containing `queue.json`. Its `pefleet.conf` can run commands. To open it once, run

```bash
PEFLEET_HOME='<queue-dir>' pefleet inbox --here
```

To use it for **all pefleet commands in this repository and its worktrees**, clear any `PEFLEET_HOME` override first. A wrapper or shell that sets it again will still override [the Git setting](REFERENCE.md#where-the-state-is).

```bash
unset PEFLEET_HOME
git config --local pefleet.home '<queue-dir>'
pefleet inbox --here
```

Use `pefleet init` only if you want a new queue.

If the queue file is there but cannot be read, you see a warning and the cards known to belong to that queue. If the directory is replaced or a link leads to another queue, reopen the inbox before answering. Use plain `pefleet inbox` to see cards written outside a queue or for an unavailable project.

The text is a **card**, which an agent writes [with `pefleet card`](#writing-a-card): the worker before its goal reaches a gate or when it needs a human decision, or the agent that looks after the queue. If it is from the worker, the card says so, and nobody else has looked at the work yet. A goal at a gate, a parked one or a worker at a dialog is in the list with or without a card. If the goal has a [theme](CONCEPTS.md#themes-and-the-focus), the line below the title says it. Without a card, you see its explicit purpose or its ID, the reason and the commands, and for a gate or a parked goal that nobody has looked at it for you.

With a [follower](#who-has-the-next-move), a gate is in the list only if the next move is yours. One that waits for others, for CI or for its worker is hidden, with or without a card, and the first line counts it: `4 need you · hidden: 25 wait for others, 3 for workers`. `h` shows what is hidden, and hides it again. Without a follower, nobody can say whose move it is, so every gate is listed.

- **On a wide terminal,** from 100 columns on, the list is beside the text. On a narrower one, it is above. Below 60 columns or 16 lines, there is only the list, and enter opens the text. At least 40 columns and 8 lines are needed.
- **The order:** first [quick decisions](PIPELINES.md#quick-decisions), because each takes only a minute. Then, under NEEDS YOU FIRST, what holds up other goals, what you have made [urgent](REFERENCE.md#commands), a worker at a dialog, and questions that something waits for. The rest is under NEEDS YOU. Within each group, the oldest comes first. If the list is longer than the screen, its first line is still the title of the group that the entries below it belong to, and what is answered or closed makes room first. The last line says how many entries are missing.
- **What is `new`?** A decision that came to you since you opened this view and that you have not chosen here yet. A different question under the same name, another stop of a goal, or a reply from its worker can give you something new to decide. You do not get a marker just because you asked the worker a question, paused or resumed a gate, answered, or took back an answer. Answers and closed reports never show `new`, even if somebody answered in another view. New arrivals leave you where you are reading.
- **The names:** with several queues, the name of the project comes before that of the goal, as in `web/search`. Where there is no room for it, the list has `…/search`, and the text of the entry the whole name. [Several queues](REPORTS.md#several-queues) says where the name comes from.
- **The keys** are those of vim: `j` and `k`, or up and down, choose, `g` and `G` go to the first and the last one. Space and `b` scroll the text, Ctrl-D and Ctrl-U do so by half a page. `d` shows [the diff of the goal](REPORTS.md#the-diff-of-a-goal), `r` opens it in your [review tool](GATES.md#reviewing-in-a-tool-of-your-own), `h` shows what is hidden, and `q` leaves.
- **"The work has changed since this was written"** means that the branch has another commit than the one that the author has read, or that a file such as a design is different. [Ask for a new card](#asking-the-worker-for-a-card) before you say yes. git is asked every 30 seconds at most, so this can come late. If git does not answer, the text says so, and the list does not wait for it.
  An open inbox can still get the answer later. Closing it or finishing the printed list stops pending git questions. If the printed list could not check the commit, look again before deciding.
- **A gate is listed all the same** as long as the follower has not answered about it, and if pefleet itself has something for you: a watcher asks for you, its errand has not helped, or you have to [look again](PIPELINES.md#back-to-the-gate). So is one that waits for its worker if the worker has got no errand for three times `PEFLEET_WATCH_SECS` (15 minutes), for example because it is at a dialog, or because no watcher of the gate sees a problem. NEXT MOVE in the text has what the follower has said. If that changes while you look, the goal leaves the list, and the last lines say so. It is `new` when it comes back.
- **How long an answer counts.** A gate comes back after two watch intervals (at least 30 seconds) without a fresh answer. Time asleep does not count, including for the worker's three intervals. After a reboot, a clock change or an update from a version that kept no sleep information with the answer, pefleet uses wall time until the next answer. Use `h` to see hidden gates.
- **REVIEW** is there as soon as you have opened a goal in your [review tool](GATES.md#reviewing-in-a-tool-of-your-own), above the text of the card. It has the address, says whether the work has changed since, and later what came of the review.
  A stale open review is marked in the list. After a [base merge](GATES.md#when-the-base-was-merged-during-review), `y` can compare revisions before you decide whether to open the tool again. Confirming the comparison finishes a review only.
- **A card goes by itself** when its goal leaves the gate, or goes on after it was parked. A question that is about no goal stays until it is closed. If it has the name of a goal beside its own, it goes when that goal is done or no longer in the queue. One with an answer stays until an agent has read that, or until its goal is done or no longer in the queue. Then it goes under CLOSED WITH A REPORT, which says how the goal has ended, and keeps your answer.
- **Which queues without `--here`:** that of the directory that you are in, and those that [`state --all`](REPORTS.md#several-queues) shows, so their `pefleet.conf` runs at the start here too. Start `inbox` again to see a new queue. If a queue is not shown or cannot be read, its cards are there all the same, with a warning that nobody can see how the goal is now. One from a worker can then be there before its goal is at the gate. A queue with which you only try something belongs into a [sandbox](REFERENCE.md#trying-things-in-a-sandbox), so that it is not listed here.
- **The colors are those of your terminal:** its background, its text, and green, yellow and red from its palette, so a light scheme works as well as a dark one. Nothing is said by a color alone: what you must not miss has a `!` before it. With `NO_COLOR`, there are only bold and dim characters.
- If its output goes to a program or a file, it prints everything once and ends. What is hidden has a line each at the end.

#### Answering

What you answer goes into the card, and the agent that looks after the queue gets it from there. pefleet itself does nothing with it. Only a [yes or no at a gate](#yes-and-no-at-a-gate) and a question with `?` go to pefleet, and no agent is needed for them. If a card says that a program such as `github/comments` acts on your answer, that [program](EXTENSIONS.md#asking-a-person) reads it, and no agent looks at it before.

| Key | What it does |
|---|---|
| `y`, `n` | Yes or no. At a gate, `n` asks what has to change |
| `1` to `6` | One of the options, if the card has some. Then there is no yes or no. If the last line says `y as 1`, `y` is the same as `1` |
| `a` | Write a text. At a [gate for questions](GATES.md#gates-for-questions), it goes to the worker |
| `?` | Ask the worker of a goal at a gate [something](GATES.md#asking-the-worker-something). It answers and changes nothing, and the goal stays at its gate |
| `p` | [Pause](#pausing-a-goal-at-its-gate) the goal at its gate, or end the pause. This takes effect at once, also without a daemon |
| `u` | Take the answer back, as long as nobody has read it. At a gate, until the next round applies it, also a question. If the chosen entry still waits for you, it is your [last answer](#answering) |

After yes, no and an option, pefleet asks once more. Only `n` at a gate opens the place for a text instead. Press Enter alone to send. For the first 0.3 seconds and until pefleet has read the keys already waiting, no key confirms. If the machine was busy and the question is still there, read it again before pressing Enter.

**Writing a text.** The lines at the bottom are for a few words, and enter sends them.

- Ctrl-J or Alt-enter begins a new line. What you paste can have several lines. Most terminals mark what is pasted. In one that does not, pefleet can only go by the time between keys. Enter within 50 milliseconds of other text starts a new line. A line end arriving by itself after a pause can still look like Enter.
- Left and right, Ctrl-A, Ctrl-E, Ctrl-W and Ctrl-U do what they do in a shell. Up and down scroll the card.
- Ctrl-G opens the text in your editor, from `VISUAL` or `EDITOR`, or else `vi`. When you leave it, the text is at the bottom again. Only enter sends it.
- Esc closes the place and keeps what you have written until you leave `inbox`.
- Input methods, such as those for Japanese, work here. Everywhere else, letters are keys, so switch to plain letters first.

**After an answer,** the next entry that waits for you is chosen, or the one above if it was the last. So you can go through the list without moving. If nothing waits any more, the answered one stays chosen, and so it does after `?`, because you still have to decide there.

- `u` takes your last answer back from anywhere in the list, and goes to its entry. Right after the answer, it always means that one. After any other key, the chosen entry goes first if it has an answer itself, also if it is too late for that one.
- An answer takes about a second to get into the list. If you press `u` before that, the view asks you to press it again.
- For older answers, go to their entry.

**What becomes of it.** The entry moves to YOU HAVE ANSWERED, and says whether somebody has read it. If nobody has after 2 minutes, it says so with a `!`: the session is probably gone. A program only looks from time to time, so there it takes at least 15 minutes, and the entry says when to expect it. When the agent has done what you wanted, the entry is under CLOSED WITH A REPORT for a day, with its report. If an agent has read an answer and said nothing for a day, a goal that still waits is open again.

##### Yes and no at a gate

For [a suggestion from an issue](GATES.md#suggest-a-decision-on-an-issue), share the lines from `pefleet inbox --here --proposal-target GOAL` privately. Open just that gate with `pefleet inbox --here --proposal GOAL COMMENT_URL --by AUTHOR_ID`. Verify the account ID independently and decide locally. Ordinary inbox never fetches these comments.

Two additional keys can appear on an unanswered goal card that names the current commit. Start the daemon first. Press the key and then Enter to confirm. The next round checks the same stop, card, clean worktree, commit, files, steps and reviews again. These actions exclude gates with watchers, conditions or worker questions. Use `a` to write a correction before the daemon takes the action. A correction cannot recall a test already reserved or an approval already written. Look in CLOSED WITH A REPORT for the result.

- `L` approves **only local landing of this goal**. Finish a review of the whole change against the usual base, with no open review or unresolved comments. The next step must be the shipped final `land` with its normal checks. Approval starts the usual process. Check the goal for the actual landing result.
- `T` runs **one diagnostic test** at a manual gate or a parked `suite` step. It leaves the goal there and grants no approval. A required review still applies. A missing result after a restart means you must check what happened. pefleet will not launch the test a second time for this stop.

When writing to the agent with `a`, type exactly `y` and press Enter. If local landing is available, check the goal, gate, reviewed commit and local branch. Press `L` to approve that action, Enter to send `y` as text, or Esc to edit. From the list, `L` followed by Enter still works. Neither route approves a push, publication or the whole issue.

If the composer says Enter sends text, local approval is unavailable. If a check fails while you confirm, your draft stays open. Read the reason before sending. Text replies, including a saved `y`, wait for the agent to collect and interpret them. The daemon never treats them as actions.

For `T`, an administrator can set `PEFLEET_INBOX_TEST` to the absolute path of a trusted, self-contained executable outside the repository and worktree. Leave it empty to disable it. Restart the daemon after setup. The daemon runs a private copy in the goal's clean worktree with the full commit as its sole argument and a 60-second limit. Use a short, read-only test that checks that commit and does no repair, push, release or landing. The program runs with your permissions. Keep it under your control. The daemon continues observing workers during the test. A manual `tick` waits for it. The queue keeps decisions, reports and test output under `inbox-actions/`. Protect these like the queue itself.

`y` approves the goal, and `n` with a text sends it back to the work step before the gate, as [`approve` and `reject`](GATES.md#approving-and-rejecting) do. This works with or without a card. Without one, the question says that nobody has looked at it for you. `?` asks the worker a question. On an ordinary review card, `a` leaves a text for the agent looking after the queue. Neither key opens the gate. If the gate [needs a review](GATES.md#gates-that-need-a-review), `y` opens that until you have finished it.

At an eligible final gate, ISSUE SCOPE shows the linked issue and the command for [confirming all of it](ISSUES.md#what-counts-as-finished). Use that command instead of `y` or either route to `L` only after verifying the entire issue, including earlier work. Even when the card describes the whole issue, ordinary approval covers the goal alone. The mirror target stays Building. After cleanup, check the [idle Building count](ISSUES.md#why-a-landed-change-still-says-building) in inbox and inspect the current Project preview.

**A clear written answer is enough at an ordinary yes-or-no gate.** In Claude Code and Codex CLI, the `operate` agent reads the saved reply with `pefleet card --take`. Even on a worker's card, you need not repeat it in chat. The agent checks the exact question, goal, gate, current work, required reviews and pending comments before acting once. A later correction takes precedence. Changed work needs a fresh decision.

For “Finish the review without merging?”, writing `y` or “Yes, we're done” ends just that review after those checks. Writing `n` or “No” leaves it open. Ask for a specific change to send work back. “Can we finish?” gets an explanation. On a local landing card, “Go ahead” covers only that landing. It grants no permission to push, publish, delete or extend access.

At a [gate for questions](GATES.md#gates-for-questions), `y` takes all recommendations of the worker. `a` and `n` do the same: your text goes to the worker, which puts the answers into its result. Below your text, it gets the questions and recommendations of the card once more.

**A yes is only for what you have seen:** the commit in the line below the title, and the files that the last step had to write, such as a design. When you press enter, pefleet looks again. It approves nothing, and says why, if

- there is another commit, or one of these files is different
- the card is another one by now, or is about other work
- the goal has left this gate, or its worker is on an errand
- git does not answer within 5 seconds
- no daemon is running, because then nobody would apply the answer

Comments that wait in a [review](GATES.md#reviewing-in-a-tool-of-your-own) go along with `n`, and then you need no text of your own. If you press `y` instead, nobody gets them, and the question says so.

A no needs only the same gate and a daemon, because sending work back is right also if there is more of it by now.

- If the work changes while you read, `y` stops working until you have looked again: press `d` for the diff, or choose the entry anew with `j`, `k`, `g` or `G`.
- The next round of the daemon applies the answer. If a watcher has sent the worker on an [errand](EXTENSIONS.md#watching-goals-that-wait) meanwhile, a yes waits until that has ended. If there is another commit by then, or one of these files is different, it does not count. The entry says so, and you can answer again.
- A goal without a branch has no commit, so only its files are compared.
- To go back to another step, or to say yes and [tell the worker something](GATES.md#approving-and-rejecting), use the commands, or `a` to let the agent do it.

**Who has answered.** An answer is an agreement between you and your agents, and no lock. No command of pefleet gives one, and `inbox` takes none in a terminal that an agent has opened. But every program of your user can write into the directory of the cards and that of the verdicts, as it can also run `pefleet approve`.

- A review that you have finished with comments is an answer of yours too, also if an agent has opened it: only whoever sits in the tool can finish it there.
- The view says "Answered in another inbox ... Not here" for each other answer that it has not taken itself, also after you have started it again.
- If the worker of a goal has written a card, the card says so. Whoever writes one can avoid that.
- If you shut workers in, keep `~/.local/state/pefleet` and `.pefleet` out of their reach. They can write no cards then, and their goals go on without. Only before a [gate for questions](GATES.md#gates-for-questions), such as `decisions` in the `full-` pipelines, they are parked: take a pipeline without that gate.
- If you want a lock for pushes and releases, it has to be where the worker has no login, such as a ruleset or an environment with a required reviewer on GitHub.

#### When a worker needs no PR

A worker offered `--no-pr` can use `pefleet card --goal ID --no-pr TOKEN --commit SHA FILE` with the current request token and goal branch tip. Use the ordinary card fields. Put the reason in `about`, unfinished work in `decide` and one HTTPS result link per line in `more`. Put the finding and check location in `about` for each result. Leave the HTTPS URLs intact. Explain in `about` if there are none. Omit secrets. Use `-` for standard input. After the command succeeds, declare completion. This asks [one question in inbox](GATES.md#finishing-without-a-pull-request). The proposal stays in the queue and cannot be answered by taking a card.

#### Private mention questions

The [Slack listener](ISSUES.md#direct-slack-mentions) reads its own program answers even without a daemon.
Use an interactive personal inbox. Printed output omits these cards. A yes can authorize a checked issue
or just a draft as shown. Check the closed report. A saved answer alone does not show that the listener ran.

#### Checking a local login page

A worker that needs you to sign in can add `--login-page URL` to `pefleet card --goal ID --park TOKEN` while running. It checks one page before saving the card. Leave out `until` or use `until: only the person can end this`. A failed check leaves the previous card alone. The worker can retry or ask for help with preparation.

Choose only a public page that is safe to check repeatedly. Use `http://127.0.0.1:PORT` or `http://[::1]:PORT` with a decimal port from 1 to 65535 and at most 256 bytes for the URL. An optional path such as `/login` can have letters and digits in ASCII, hyphens and underscores in each segment. Keep secrets out of it. Names including localhost, HTTPS, queries and fragments are refused. Do not change the origin of a login to fit these rules.

`pefleet inbox` and `pefleet list` check the page again while the request is current and unanswered. The open inbox reuses a sample for up to five seconds. Each check sends only HEAD with the path, Host and Connection headers, directly to the loopback address. No proxy, cookies, credentials, body or redirects. The server may log it. A response must return HTTP 200 within half a second. A page that refuses HEAD can still work in a browser. Another server may have taken the port. Check the app and account yourself before signing in. An unchecked page gives no assurance.

If the page fails, copy `pefleet continue --prepare-login REF ID` from inbox for this queue. Only do this when you want the worker to prepare the app again. pefleet checks again and refuses a stale request or a page that already answers. This resumes the step with fixed instructions. If the worker is gone, the next round starts a replacement. No reply is saved. On success the worker parks again with a new card and the usual park notification tells you the page answered. Check inbox again. If preparation fails the worker should park for the blocker. A reply still leaves a goal parked. After signing in, use your usual `continue` workflow. Older cards and URLs in ordinary text trigger no checks.

#### Writing a card

Ask for one concrete action with its parameters or offer alternatives. If you cannot say which you recommend and why, investigate first. The fields below apply to new and replacement cards in JSON and line form. Blank fields are refused by name, even with `--as-is`. Old cards remain readable. Update the workers, operator skills and inbox readers together.

Give `pefleet add` a safe summary with `--purpose TEXT` (one or two nonempty lines, 200 characters total). Each goal card gets that summary automatically. Omit the field when the goal supplies it. Otherwise write `purpose` yourself, including for a standalone question without a queue. Never copy the prompt. Cite safe goal, PR and notes references in `more` where useful.

REPLIES shows the current forms. A binary proposal accepts yes or no. Alternatives accept a numbered option. Both allow free text where offered. A gate verdict goes to pefleet. Read the review and return step before answering. Written answers at a questions gate go back to the worker. Ordinary park replies go to the operator and leave the goal parked. After review of a parked proposal, `y` accepts the reviewed work. Use the number keys for options then. A condition-only park offers no verdict even after review.

**Waiting without a decision.** On a park with only an external dependency, use a factual title, `wait_only: true` and a specific `until` below. Give purpose, about, progress, obstacle, waits and unsure. Omit decide, recommend, reason, options, pick, yes and blocks. No login, person-only or obsolescence condition fits. You can send a note. There is no vote on the condition. When due or unknown the operator checks the outcome. A proposal with just `until` retains its decision. A wait after a reply keeps that reply as described below.

**When the person has decided to wait and the goal stays parked**, leave the card open. After a successful `pefleet card --take --goal ID`, check the work, stop and latest reply. Use its `answer_ref` as REF. Taking the answer alone records no decision. Closing a taken card at its current park is refused. A statement for the next gate with `--nothing-open` cannot replace a recorded decision at that park.

1. Record what you did with `pefleet card --keep --goal ID --from-answer REF --say TEXT`. Include `--until 'goal OTHER done'` in the same command if the other goal already exists. Otherwise the reply and report stay under YOU HAVE ANSWERED with an operator task to identify the dependency.
2. When you know the target, add `pefleet card --keep --goal ID --from-answer REF --until 'goal OTHER done'`. The wait forms below apply except for the person-only marker and obsolescence. Login and blocking requests cannot be deferred. A verified wait moves to WAIT FOR OTHERS. If the target needs attention, finishes or cannot be checked, the operator checks the outcome again. A new reply supersedes the wait. The goal remains parked until a separate authorized action.
3. After interruption check `pefleet inbox --here` and the latest take, including `park_follow_up` if present. Repeating the same report or binding does no harm. A refusal leaves the previous card intact. Do not guess an identity or a dependency. For a genuinely new question use `pefleet card --goal ID --from-answer REF [--commit SHA] FILE`. After leaving the stop, use `--from-answer REF` on the goal close to avoid closing a newer question.

A named question or a park card can include one `until` line (also a string in JSON). Omitting it warns the writer and keeps the question visible. Explicitly write `until: only the person can end this` for a decision with no outside condition. Gate cards use their gate's rules.

| Example | When to ask the person |
|---|---|
| `until: at 2027-01-03` | At midnight UTC. A time such as `2027-01-03T12:00:00Z` also works |
| `until: card format answered` | When that question in this place gets an answer. A missing, closed or replaced target brings the question back for checking |
| `until: goal docs done` | When this queue's goal finishes. A stop that may need attention also brings the question back |
| `until: pr https://github.com/o/r/pull/12 merged` | After the merge. Use `closed` for closure without merge, `ready` for leaving draft, or `answered` for an author response to the latest viewer comment or submitted review |
| `until: obsolete-if pr https://github.com/o/r/pull/12 merged` | Keep asking while open. Once merged, propose closing this named question separately from decisions. Use `closed` instead for closure without merge |

Only use the last form if the question would no longer make sense. A proposal leaves the original question and answers intact. Use the existing explicit close command after deciding. Nothing automatically answers or resumes a goal. Chat alone supplies no answer. To change an unanswered wait use `pefleet card --until 'at 2027-01-03' release` or replace `release` with `--goal ID` for a park card. Blocking questions and program actions cannot be deferred. Old targets without an identity cannot be bound safely.

PR waits require a queue, a running follower with the new protocol and a matching repository remote. Outside queues use time or another question in the same directory. Missing or expired facts leave the decision visible. Use `h` to inspect hidden entries. A repeated check can move a ready review back to draft. An open draft of somebody else's PR waits for the author. Once ready, the usual reply rules apply.

A person returning to a project should be able to decide from the card alone. Put the public facts in the worker's brief, even if your own notes explain the origin. A worker may never see those notes. If a question reveals a missing fact, answer it and include the clarification when rewriting the open card. Check the work and the scope of the decision again first.

| Field | What the reader needs |
| --- | --- |
| `title` | One short question naming the work, action and scope. A yes or no should settle a binary choice |
| `about` (WHY NOW / EVIDENCE) | Start with one short sentence on what changes, when and why it matters now. Include the limit most likely to affect the choice. Then give the strongest evidence first. Say where to look, what to verify and what you found |
| `more` | One safe target per line or list entry in the order cited in `about`. Keep paths and URLs intact |
| `purpose` | What result the goal or question is meant to achieve |
| `progress` | What is done, what remains and where the decision fits |
| `obstacle` | What the author tried and ran into |
| `waits` | What is blocked and what will unblock it, even when no other goal waits |
| `reason` | The fact behind each recommendation, numbered to match when needed |
| `decide` (CHOICES) | Give the effect of each choice, what stays unchanged, what still needs approval and the cost of waiting |
| `recommend` (RECOMMENDED) | Pick one choice. Give the deciding fact in `reason`. Distinguish local tests, CI and unresolved review findings |
| `unsure` (NOT SURE) | What remains untested or uncertain and what could go wrong |

Use [1], [2] in `about` to match the numbers that `inbox` shows beside the targets. Name the section, check, diff hunk or file and symbol or lines. Keep the finding on the card so the reader can decide without opening a link. Without a target, give the observation or say which check is missing. Leave out private details. Older cards still show their references in order. The view adds no claims about them.

Keep simple fields to a line. Include exact commands and limits in `decide` when they define the scope. Ask independent questions separately. Use `options` for alternatives outside gates, and keep the numbered answers at a gate for questions. Read the action labels in the inbox. For example, `y` may open a required review first. Rejecting at a gate can send work back, while leaving it unanswered keeps it waiting.

**Writing in the reader's language.** The worker request and the [operate skill](../claude-plugin/skills/operate/cards.md) give the same advice without project rules. Lead with what approval changes here and what remains unresolved, especially if the reader's app cannot do it. Use the request or observed events and their effects. Leave out examples when the facts suffice. Never make up dialogue or history or repeat an illustration the reader rejected. Localize the prose and check every product name, command, subcommand, feature name and UI label against the original after each edit, including capitalization.

Read just the title and first sentence of `about` without the chat. Can you tell who does what, where and when? Name the device, app, command or view where the action happens. If one tool asks another to do something, say who sends what to whom and what triggers it. Explain unfamiliar terms by what they change for the reader. Keep only facts that affect the choice.

**Three fictional card openings.** Each pair shows a title and the start of `about` for a proposed change to a fictional app called Larkspur.

```text
Allow reply suggestions on phones in Larkspur?
You can suggest a reply on your phone, but you must confirm it in Larkspur on your computer before it takes effect.
```

```text
Check drafts before publication in Larkspur?
When you select Publish, Larkspur asks the review agent to check the draft for missing links.
```

```text
Warn editors in Larkspur when a draft fails its check?
Editors see the warning only in Drafts and Preview, never on the editor canvas.
```

**Hypothetical Japanese edit.** Both drafts are shown in English. When writing them in Japanese, translate the prose and keep the names and labels below exactly as displayed. Assume monitoring is off, a goal is unfinished, the daemon is running and desktop notifications work.

**Before**

> Enable monitoring for Codex CLI? After saving your reply about Planned intake in inbox, check Last collected in pefleet monitor status.

**After**
> Should pefleet warn you when monitoring lapses in Codex CLI? We haven't verified that an idle Codex CLI session will wake to read your reply.
>
> The operator asked in inbox whether to investigate why Planned intake skipped an issue. You saved your reply. Back in the original conversation, the operator reads your reply and checks the latest report if you requested an investigation.
>
> A yes here authorizes only pefleet monitor on. While work remains unfinished, pefleet warns you if the gap persists. Return to the conversation when warned. If you decline, you need to check regularly yourself. I recommend enabling warnings to reduce the chance of missing a gap.
>
> In pefleet monitor status, Last collected shows the last acknowledged batch ID and time or none confirmed. It cannot tell you whether the operator read your reply or investigated the issue.

For this standalone question the operator reads the saved reply with a successful `pefleet card --take NAME`. [Collecting a batch](#collecting-batches) is separate. Neither step performs the investigation. [Gate verdicts](#yes-and-no-at-a-gate) follow their own rules.

**Two examples of questions outside a gate.** The situations are fictional.

Before — “Select fixes? Two fixes conflict. Proceed?”

After

```text
Draft a way to select individual review fixes?

WHY NOW / EVIDENCE
  We are planning the next review update.
  Today the worker gets all comments together.
  Raycast Agents’ Fix Selected inspired this idea.
  Two fixes might conflict. We have no report of it.
CHOICES
  Yes requests a design only. Choosing fixes could
  save rework but adds a selection step.
  No keeps one handoff and leaves any conflicts
  for the worker to sort out.
RECOMMENDED
  Keep one handoff. We have no evidence that
  rework costs more than the extra step.
NOT SURE
  We do not know how often people want a subset.
```

Before — “Retry the import test? Permission denied.”

After

```text
Allow one test fixture outside scratch/?

WHY NOW / EVIDENCE
  Retries are already allowed. Setup stopped
  before the test ran. It could only write in
  scratch/ and tried to create fixtures/sample.csv.
CHOICES
  Yes allows creating only fixtures/sample.csv
  once. It would have prevented this refusal.
  No keeps writes in scratch/ and delays the test
  until setup can use that directory.
  A retry alone hits the same limit.
RECOMMENDED
  Decline for now. Checking for a path setting
  could avoid expanding write access.
NOT SURE
  Setup may require the fixed path. Allowing
  the write does not guarantee a passing test.
```

Here the person controls the directory restriction. If a tool also needs permission, say so. An inbox answer cannot change the tool's permissions.

**Writing the same card in two forms.** Suppose the gate before local landing asks about the inbox layout. Here is the JSON:

```json
{
  "title": "Approve the inbox evidence layout for local landing?",
  "about": "Readers can check the evidence before choosing.\n[1] In pages, check that more appears above decide in both views.",
  "decide": "Yes starts local landing only. No sends the layout back for changes. Waiting keeps the old order and blocks landing.",
  "purpose": "Make approval evidence easy to verify.",
  "progress": "Both views updated. Local landing remains.",
  "obstacle": "Readers had to scroll back to match a source.",
  "waits": "Landing awaits this review.",
  "recommend": "Yes.",
  "reason": "The two views share the same rendering path, so readers see the same order.",
  "unsure": "CI is unverified. Long links can still require scrolling.",
  "more": [
    "crates/pefleet/src/inbox_view/inbox/entries.rs"
  ]
}
```

```bash
pefleet card --goal layout --commit 3f2a9c1 card.json   # a goal at a gate or at the step before it, or a parked one
pefleet card release-date card.json                     # a question that is about no goal
pefleet card --close release-date --say "It is out."    # what came of the answer
pefleet card --goal search --nothing-open               # the worker asks nothing before a gate for questions
```

The same without JSON, for an agent that writes it into the command. Each text begins on a line of its own with its key, and goes on until the next key. `more` and `options` have one entry on each line:

```bash
pefleet card --goal layout --commit 3f2a9c1 - <<'CARD'
title: Approve the inbox evidence layout for local landing?
about: Readers can check the evidence before choosing.
[1] In pages, check that more appears above decide in both views.
decide: Yes starts local landing only. No sends the layout back for changes. Waiting keeps the old order and blocks landing.
purpose: Make approval evidence easy to verify.
progress: Both views updated. Local landing remains.
obstacle: Readers had to scroll back to match a source.
waits: Landing awaits this review.
recommend: Yes.
reason: The two views share the same rendering path, so readers see the same order.
unsure: CI is unverified. Long links can still require scrolling.
more: crates/pefleet/src/inbox_view/inbox/entries.rs
CARD
```

- For a decision, supply the fields above except an automatic purpose and optional `more`, which has links and files, and optional `options`, with 2 to 6 answers to choose from. With options, supply `pick`, the number of the recommended option starting at 1. An option is one line of at most 100 characters. A card about a gate can have none.
- `yes` is the number of the option that the key `y` stands for, such as `"yes": 1`. The answer is that option, and not a yes.
- A question without a goal can also have `blocks`, with what waits for the answer. The title is one line of at most 100 characters, and all texts together have at most 4,000.
- `--commit` is the commit that you have read, with at least 7 characters. It is required if the goal has a branch. If the branch is at another one, the card is refused: read what is new first.
- **When a worker needs a decision**, it first writes a card with `pefleet card --goal ID --park TOKEN` and the usual commit and file arguments. The token comes from its current request. The card appears when the goal parks, even if the next step is a gate. An answer goes to the agent looking after the queue. The goal stays parked until someone acts. If the card fails, the worker still asks for help.
- **If verification needs your help**, the worker is asked to prepare everything it can first and put all known manual steps in order in `decide` on one card. For example, sign in as editor in window A at `edit.example.test`, then as reader in window B at `read.example.test`. Sign in directly in the indicated windows. Never send credentials in a reply or put them in a card or log. Say when you have finished. After `pefleet continue`, the worker should reuse those sessions and leave your work in place. A step that only becomes apparent later may need another stop.
- **The worker of the step before a gate writes the first card,** before it declares completion. [Every request before a gate](PIPELINES.md#a-card-for-the-gate) asks for it. So the card is there when the goal arrives. `--goal` takes a card for a goal whose worker is at that step, and says that the worker wrote it. If the goal does not get there, because it is parked or its step begins again, the card is over. Before a [gate for questions](GATES.md#gates-for-questions), it still counts while the goal is parked, and `accept` takes the goal to the gate. Whoever looks after the queue replaces it after reading the work unless you have already [answered the local landing question](#yes-and-no-at-a-gate). A goal without a card goes on all the same, for example if the worker could not write one, but not before a [gate for questions](GATES.md#gates-for-questions). You can [ask for it](#asking-the-worker-for-a-card) then.
- **The worker may run `pefleet card` without asking you.** pefleet starts Claude Code with a permission for this one command, such as `--allowedTools=Bash(pefleet card:*)`. It is added to what your own settings allow, and what they deny stays denied. A second one is for the same command with `PEFLEET_HOME=` before it, which the request uses if you have set that variable, or if the goal works in another repository than that of the queue. Both are also there with the path of pefleet in place of its name.
- **The request names the path of pefleet if the name could lead to another one,** as in `/path/to/pefleet card --goal search`. An older version may not understand what the request asks for. The name alone is used only if every `pefleet` in the `PATH` of pefleet itself is the one that writes the request. Workers can have another `PATH`, and [`doctor`](REFERENCE.md#check-or-doctor) sees only its own. If yours get one with another pefleet that the daemon does not have in its `PATH`, put that directory at the end of the `PATH` in `pefleet.conf`. Then requests name the path. If yours get none, put pefleet into their `PATH`.
- **Some workers do not have this permission:** one that you have taken over with `adopt`, one that was started before the update to this version, one that was started by a pefleet at another path, if the request names the path, and [another agent](REFERENCE.md#settings) than Claude Code. Allow them the command in the way of that agent, if it asks. `PEFLEET_AGENT_ARGS` can contain the option for it, but no blanks within a word. The permission also does not work if the command names a `PEFLEET_HOME` or a pefleet with a parenthesis in its path, or in Orca with one of `$`, `` ` ``, `"`, `!`, `'` and `\`, or if you name the same directory in another way, such as through a link, while a worker lives. If the agent asks and nobody answers, the goal stops [at a dialog](#a-worker-at-a-dialog).
- The name of a question belongs to the queue, or to the directory if there is no queue. It has the same characters as the ID of a goal. Writing a card with the same name again replaces its text, but not if it has an answer that nobody has read. `--close` also finds a question from this directory that is older than the queue, and one whose directory or queue does not exist any more. Such a card also goes by itself after 30 days, with the next `pefleet card`.
- **To read cards in your language,** set it in `pefleet.conf`, such as `PEFLEET_CARD_LANGUAGE=Japanese`. `pefleet card --language` tells it to the agent, and the skill `operate` lets the agent ask. Update both pefleet and the operate skill for new writing instructions. They do not rewrite saved cards. pefleet does not check in which language a card is. Its own texts stay English, also the headings in `inbox`. Lines of Japanese end between phrases, and inside one only if it is longer than a line.
- If you have [a checker for the text of cards](#a-checker-for-the-text-of-cards), it can refuse one. `--as-is` stores the card without it.
- **A program that asks** has to say so with `--to`, and can let its question end with a goal. See [Asking a person](EXTENSIONS.md#asking-a-person).
- `--from` says where to answer in the chat. Otherwise it is the name of the project, or of the directory. If no open `inbox` can take an answer to this card, `card` says so. It also says if `inbox` hides the goal because the next move is not the person's. What they have to decide now is then a question about no goal, which is always listed.
- You get a notification for a new question about no goal, but not for a new text of it.
- **Cards are private, but they are not a safe.** They are in `~/.local/state/pefleet/cards`, or below `XDG_STATE_HOME`, where only your user can read them. One that is over is in `closed/` there for another 30 days. So write no secrets into them, and none into an answer.

#### What pefleet allows a worker

pefleet starts Claude Code with two permissions, so that no goal stops at a dialog for what every request asks: for [`pefleet card`](#writing-a-card), and for the file `$PEFLEET_HOME/goals/<goal ID>/notes.md` with the [notes of the worker](PIPELINES.md#notes-of-the-worker). The second is an argument such as `--allowedTools=Edit(//path/to/.pefleet/goals/search/notes.md)`.

- **It is for this one file.** The worker may read and write it. The other files beside it, such as the record of the tested commit, need your permission as before. What your own settings deny stays denied.
- **The same workers lack it as for the card:** one that you have taken over with `adopt`, one that was started before the update to this version, and another agent than Claude Code. Allow them the file, or answer the dialog once. If the goal is parked already, use `pefleet continue` after that.
- **Some paths cannot be in such a rule** without meaning other files too. pefleet then leaves the permission out, and the worker may ask. That is so if the path of `$PEFLEET_HOME` has one of `*`, `?`, `[`, `]`, `{`, `}`, `!` and `\`, or a blank or a comma anywhere after a closing parenthesis. In Orca, a single quote does it too.
- If `$PEFLEET_HOME` is behind a link, the file is allowed under both names. If only `goals` or the directory of a goal is a link, the worker asks.

**A worker of Codex CLI gets no permission from pefleet.** Codex takes none on its command line. Its rules are in files, and they match no command with a variable in front of it or a heredoc, which the command of the card has. And its sandbox, `workspace-write` by default, keeps more out than Claude Code does: in a worktree, it protects `.git` and the directory that git keeps for the worktree, so a commit fails. The notes, the cards and the network are outside of it too. So a worker of Codex asks for each of these, and its goal is [parked at the dialog](#a-worker-at-a-dialog) if nobody answers. Choose one of these:

- **`--approve-for-me`** in `PEFLEET_AGENT_ARGS`, if Codex is the agent of your settings, or in `--agent-args` of the goal. Codex then lets a model of its own decide what its sandbox does not let through. This is what `tests/real-run.sh --agent-kind codex` does. Or set `approvals_reviewer = "auto_review"` in the configuration of Codex.
- **Rules of your own** in `~/.codex/rules/`, for example for `git commit`, and answer the rest yourself.
- `--dangerously-bypass-approvals-and-sandbox` turns the sandbox off. Use it only on a machine on which the worker can do no harm.

Start `codex` once in your repository before the first goal, and say that you trust it. Codex asks that for the main checkout, so it covers the worktrees too.

#### Asking the worker for a card

A goal can be parked or at its gate without a card: it got there with an older pefleet, its worker could not write one, or the work has changed since. Its worker can write it now:

```bash
pefleet card --ask search     # one goal, also if its card is about older work
pefleet card --ask --all      # every parked goal or goal at a gate without a card
```

The worker gets an [errand](EXTENSIONS.md#watching-goals-that-wait) that says the same about the card as [the request before a gate](PIPELINES.md#a-card-for-the-gate), and that it must read the work again. It is told to write the card and nothing else: no change, no commit, no push. The goal stays parked or at its gate. While a worker writes a card for a parked goal, `continue` and `accept` are refused. Try again when it finishes. Each request starts a worker. Try one goal before you use `--all`.

- **The daemon sends the errands,** at most `PEFLEET_MAX_ERRANDS` at the same time, and those of watchers count too. The goals come in the order in which `inbox` lists them.
- **`inbox` and `list` show how far it is:** asked for, being written, or why there is none. In the list of `inbox`, the word is `card…` until it has ended. Until the errand has begun, you can approve and reject as always. Then `approve` and `y` are refused until it has ended, and `reject` cancels it.
- **If the worker is gone,** the command says so. With `PEFLEET_ERRAND_NEW_WORKER=1`, [a new one starts](EXTENSIONS.md#if-the-worker-is-gone) and reads the goal, its notes and the work, unless there are uncommitted changes.
- **A worker without [the permission for `pefleet card`](#writing-a-card) can stop at a dialog,** for example one that an older pefleet has started, or one that you have taken over. You are told, and if nobody answers the dialog, the errand fails. This is another reason to try one goal first.
- **If it fails,** you are notified with the reason, and nothing is tried again until somebody asks again. If the worker is only busy, or the terminal or git gives no answer, the next rounds try again until the timeout of the goal.
- **pefleet does not prevent a commit,** but it notices one: if the branch has moved when the errand ends, also when it has failed, you are notified. It can be a commit of yours.
- **A card that somebody else has written meanwhile stays.** The worker cannot replace it, as long as it is about the work as it is now.
- If a parked goal already has a question or a statement that nothing is open for the next [gate for questions](GATES.md#gates-for-questions), `--all` skips it. Asking by ID explains why. Replacing that record would prevent `accept` from using it.
- A worker cannot ask. If you use `adopt --park` and the goal has no card, the command shows how to write one yourself.

#### A checker for the text of cards

A program of yours can look at the text of each card before it is stored, for example for long sentences or words that you do not want to read. If it finds something, the card is refused, and the agent has to write it better. pefleet comes with no such program. Name yours in `pefleet.conf`:

```bash
PEFLEET_CARD_LANGUAGE=Japanese
PEFLEET_CARD_CHECK=card/japanese
```

This is the file `.pefleet/extensions/card/japanese`, an [extension](EXTENSIONS.md) that can be executed. pefleet does not know which one fits which language: each queue has its own `pefleet.conf`, and a program for several languages can read `PEFLEET_CARD_LANGUAGE`. A project cannot set either of the two.

**A linter needs a small script around it.** Most of them end with `1` if they find something. For pefleet, `1` means that the program is broken, and the card is stored. So the script has to make `10` out of it. It also takes the texts out of the JSON, and names the key in each finding.

This one needs no linter. It finds sentences with more than 120 characters:

```bash
#!/usr/bin/env bash
# pefleet-needs: jq
set -euo pipefail   # an error ends this with a code that pefleet calls broken, never with "fine"
long=$(jq -r '.card | {about, decide, recommend, unsure} | to_entries[] | .key as $key | .value // ""
  | split("[.!?]\\s+|[。！？\\n]"; null)[] | select(length > 120)
  | "\($key): a sentence has \(length) characters. Split it: \(.)"')
if [ -n "$long" ]; then
  echo "$long"
  exit 10           # the agent gets what this has printed
fi
```

It is called as `NAME check`, at the top of the main checkout, with all settings in its environment and none about a goal. Without a queue, that is where the queue would be looked for, such as the top of the repository. Its standard input is one object with the texts of the card, and nothing else about it. All keys are there. `blocks` can be `null`, and `more` and `options` can be empty:

```json
{"card": {"title": "Let search include tags?", "about": "...", "decide": "...", "recommend": "...", "unsure": "...",
  "purpose": "...", "progress": "...", "obstacle": "...", "waits": "...", "reason": "...",
  "blocks": null, "more": ["https://example.com/web/issues/12"], "options": []}}
```

| It ends with | What becomes of the card |
|---|---|
| `0` | It is stored. Print nothing |
| `10` | It is refused, and the agent gets the standard output, up to 4,000 characters. An earlier card with that name stays. Write a line for each finding, beginning with the key |
| `30` | The program cannot tell now. The card is stored, with a warning to the agent |
| Other, `10` without a text, or no end within `PEFLEET_EXTENSION_TIMEOUT_SECS` | The program is broken. The card is stored, with a warning to the agent. The same goes if there is no such program. `doctor` notices that too |

- **It cannot change the card.** A yes of yours covers what the card says, so the agent has to have written it. A program that polishes a text can print its proposal and end with `10`. It must also end with `0` once the text is good enough.
- **The agent can store a card against the findings,** with `--as-is`. Otherwise it would have to change a command or a name because a program does not know it.
- **What it prints is an instruction to an agent,** as for a [check](EXTENSIONS.md#three-mistakes).
- **If somebody changes, answers or closes the card of that name meanwhile,** the new text is refused, and the agent has to look first.
- **The question of a [program](EXTENSIONS.md#asking-a-person) is not checked,** because nobody is there to write it anew.
- If the program asks a service, the text of your cards leaves your machine.

To try one: `jq '{card: .}' card.json | PEFLEET_CARD_LANGUAGE=Japanese .pefleet/extensions/card/japanese check; echo $?`. This passes on only the keys that are in the file, and no other settings.

#### Reading an answer

`pefleet wait` ends with the event `answer` when the person has answered a card of the queue. The session that has written the card hears of it at once, and everybody else after 2 minutes. If a worker has written it before its gate, everybody hears at once, because that worker does not wait. It comes again every 10 minutes until somebody has read the answer. A session that has asked one thing can use `pefleet wait --card NAME`. This takes no news away from others, and ends with `closed` if the card goes without an answer. `wait` never says anything about a card for a [program](EXTENSIONS.md#asking-a-person), because that one reads its answer itself.

```bash
pefleet card --take release-date
```

This prints one JSON object. From then on, the person cannot take the answer back.

| Key | Meaning |
|---|---|
| `answer` | `yes`, `no`, `option` or `text` |
| `option`, `text` | The number of the option, from 1 on, or `null`. The text, or that of the option. Empty for `yes` and `no` |
| `fit` | `now`, or `changed` if the work is not the one that the card is about any more, `over` if the goal has moved on, and `null` if nobody can tell here. Ask again unless it is `now` |
| `own` | Has this session written the card? |
| `worker` | The goal whose worker has written it, or `null` |
| `at`, `via` | When and where the person has answered |
| `answer_ref` | Optional reference for a current goal reply. When that reply calls for a decision you have verified, pass it with [`--from-answer`](REFERENCE.md#commands). Keep all review and scope checks. A question alone calls for no approval |
| `taken_at` | When this session has read it before, or `null`. Then it may have begun already |
| `name`, `goal`, `card` | What the question was. New author cards include the saved context, ordered sources and any condition in `card`. Older replies can lack these fields |
| `with` | The goal with which the question ends, or `null` |

- **An answer is for one use.** Another session is refused after that. `--again` is for taking over from one that is gone: find out first what it has done.
- **Then close the card** with `--say` and what came of it, in at most 500 characters.
- These keys [can still change](STABILITY.md#not-yet).

### Withdrawing a goal

“Don't land search” declines the change. The operator leaves the goal, work and issue alone. “Pause search” keeps the work pending at its gate. If “drop it” could mean either a pause or removal, the operator asks which. The [inbox keys](#everything-that-needs-you-in-one-place) keep their meanings. In particular, rejecting sends work back.

“Withdraw search” asks the operator to [remove the goal](WORKTREES.md#removing-a-goal) with `pefleet rm search --keep`. Its goal directory goes away. The branch, worktree and worker stay. The worker can still run. Nothing lands and the issue stays as it was.

“Withdraw search and close its issue #71” also authorizes closing the linked issue as not planned. The shared [operate skill](../claude-plugin/skills/operate/withdraw.md) checks the queue, source, dependencies and work before removal. Its read-only helper needs Python 3.9+ and Git. The operator checks that the goal is gone and the branch remains before closing the issue, then checks the tracker again. A closed card proves neither outcome. If the tracker fails after removal, only the issue remains to check and possibly close.

### When land reports a repair

A `REPAIR` log entry means the goal has already returned to implementation. Wait for fresh verification and review. The target has not moved. The old approval cannot land the repair. If the tree stays unchanged or another repair is requested, inspect the park, failed run and worktree. Keep missing tools, uncertain scope and permission questions with the person. For a confirmed defect in an older pipeline use `pefleet reject ID "feedback" --to impl` at the park, substituting the actual work step. See [Return to implementation](PIPELINES.md#return-to-implementation).

### Pausing a goal at its gate

Sometimes work at a gate should rest for a while: the reviewer is away for a week, or a decision elsewhere comes first. Its [watchers](EXTENSIONS.md#watching-goals-that-wait) would go on looking at it in every round and sending its worker on errands for work that nobody looks at now. Pause it instead of sending it back or removing it:

```bash
pefleet pause search          # also several goals at once
pefleet pause search --off    # the next round looks after it again
```

`p` in [`inbox`](#everything-that-needs-you-in-one-place) does the same for the chosen gate. Only you decide this: an agent pauses a goal only when you ask it to, and no watcher or worker can.

- **What stops:** no watcher runs for it, no errand is sent, the [follower](#who-has-the-next-move) is not asked about it, so its gate does not [open after the merge](#gates-that-open-after-the-merge) either, and a program cannot ask its worker something. `card --ask --all` leaves it out.
- **What goes on:** `approve`, `reject`, `done` and `rm` work as before, and so do `y`, `n`, `?` and `r` in `inbox`. Its card stays. You can still ask its worker something yourself, or ask for its card by its ID. An errand that runs when you pause it ends as usual, and no other one follows. A card or an answer that was asked for before the pause and has not gone to the worker yet is not sent, and you get a notification about it. Ask again by the ID if you want it anyway.
- **It is about this stop.** Once the goal leaves the gate, in any way, the pause is over. If it comes back after a rejection, it is watched again.
- **Resources:** at a gate with [`hold`](PIPELINES.md#steps-and-gates), the pause gives up what the goal kept, so that other goals can have it, once an errand that runs has ended. It does not take it back when it ends. After a rejection, the goal then waits for its resources like any other.
- **Where you see it:** `list` says "paused for" in front of the note, `inbox` counts paused gates in its top line and shows them with `h`, the first call of `wait` reports them as `paused` instead of `gate`, and `state` and `gates` have `paused_since`. A paused goal still waits for you, so the daemon keeps running for it. The time counts as time at the gate in `times` and `insights`.
- **Pausing is no reminder.** Nothing ends a pause by itself. Look at the paused gates in `inbox` from time to time.

### Who has the next move

A goal that waits at a gate for days often waits for somebody else: a reviewer, CI, or only the merge. With a **follower**, pefleet asks a program who has the next move at each gate, also if the worker of the goal is gone. pefleet comes with `follow/github`, which reads the pull requests that [`github/pr`](EXTENSIONS.md#shipped-watchers) has noted in `prs.json`. It only reads, and no gate opens because of it unless you [allow that](#gates-that-open-after-the-merge). Switch it on in `pefleet.conf`:

```bash
PEFLEET_FOLLOW=follow/github
```

A project cannot set it for you. pefleet asks every `PEFLEET_WATCH_SECS` (5 minutes), in the round, about all goals at once, and waits up to 20 seconds for the answer. It asks about goals at a gate whose conditions have answered, if no step after the gate may push. Before such a step, the pull requests are not what you are asked about. Then `list` shows the answer under WAITING-ON:

```text
ID      STATUS  STEP              QUIET  WAITING-ON  NOTE
search  gate    3/3 await-review  -      you         alice wants changes on #12, for 2h05m: https://github.com/o/r/pull/12; review the pull request
tags    gate    3/3 await-review  -      others      1 of 3 merged; #15 waits for a review by bob, for 72h00m
export  gate    3/3 await-review  -      the merge   #18 can be merged, for 40m10s: https://github.com/o/r/pull/18
import  gate    3/3 await-review  -      its worker  waiting for review for 3h12m; working on an errand from github/ci: CI failed for ...
! 1 goal waits for you, 1 for others, 1 for the merge, 1 for their worker
```

| WAITING-ON | Means |
|---|---|
| `you` | You have to do something other than the merge. Also when everything is merged (`over`), and then the note says how to approve, and why the gate has not [opened by itself](#gates-that-open-after-the-merge) if it could have |
| `the merge` | Only the merge is missing |
| `others` | Somebody else, or a machine such as CI. The note of the gate is left out, because it says what you have to review |
| `its worker` | Something is broken that the worker can repair, or it is on an errand. If everything is merged all the same, the note says so. If no watcher of the gate would send it, or its worker is gone and no [new one](EXTENSIONS.md#if-the-worker-is-gone) may start, this is yours |

`others` and `its worker` are only there where [`inbox`](#everything-that-needs-you-in-one-place) hides the gate too. If pefleet itself has something for you, WAITING-ON says `you`, whatever the follower says: a watcher asks for you, its errand has not helped, you have to [look again](PIPELINES.md#back-to-the-gate), or the worker has got no errand for three times `PEFLEET_WATCH_SECS`. In the last case, the note adds that its worker could repair it, but is not at it.
| `?` | The follower has not answered yet about this stop |

The last line goes to the standard error, and says why the follower is broken if it is. A note that ends with `(as of 4h01m ago)` has passed three times `PEFLEET_WATCH_SECS` while awake. The age shown includes sleep. `gates` and `state` have the answer as [`next_move`](GATES.md#the-keys-of-gates), and `state` also has `waits_elsewhere`. [`inbox`](#everything-that-needs-you-in-one-place) hides the goals that wait for others or for their worker. The first call of [`wait`](#letting-an-agent-look-after-the-queue) counts them, and [`insights`](REPORTS.md#finding-the-bottleneck) counts their time apart. A goal comes back to you by itself when the follower says so. Without a follower, all of this is as before: every gate waits for you.

**You are notified** once for each piece of news, and only if the move is yours, the merge or `over`: a review that wants changes, a draft, a pull request that can be merged, one that was closed. The same review again is no news, a second one is. The log has a line with `NEXT`, and [`wait`](#letting-an-agent-look-after-the-queue) the event `next`. The first answer at a stop is silent, because the gate itself was announced already. So switching this on sends nothing for the goals that wait already. During an errand, nobody is told. If the follower is broken, you are told once, until it answers again. If it cannot tell now, the affected decisions become visible again with one exception. After sleep, if a gate still waits for others or its worker, pefleet keeps the last answer and tries once more in the next round. The original answer still expires on time. If the retry fails, the gate comes back to you. A definite answer counts immediately, even when other goals need a retry.

`follow/github` needs the branch that the pull requests go into. It gets that as the requests do: the `target` that the goal got when its worktree was made, or else what `PEFLEET_BASE` (or `--base`) names, without the remote. So `origin/develop` stands for `develop`. If a pull request goes elsewhere, the follower says so.

After a merge in a stack, `follow/github` reports `you` if an open pull request still targets the merged branch or [its diff has grown sharply](EXTENSIONS.md#shipped-watchers). This also stops `github/mergeable` from recommending a merge until you resolve the warning. The follower checks even while a review is pending or the worker is gone.

**A review of a pull request of somebody else,** such as one of the [example](EXAMPLES.md#reviewing-a-pull-request-of-somebody-else), has no pull request of its own. `follow/github` follows the one that it reviews if the goal names it in `reviewing.json` in its state, as `{"url": "https://github.com/o/r/pull/12"}`, and has no `prs.json`. It counts only what you and the author of the pull request have done there since the goal came to its gate:

- Until you write a comment or submit a review there, the move is yours: the review is ready. A pending review counts only once you submit it.
- After that, it is `others`, and the goal waits for the author.
- The move is yours again when the author comments or submits a review after your last message. A reply in a review thread counts for either of you, even if GitHub leaves it out of the timeline. If you reply again, the goal waits for the author again.
- The newest commit also counts as an answer if the author made it after your last message. When you hear that the author has answered, reject the goal to let its worker look at its review again in the light of the answer. When it comes back to the gate, what you wrote before no longer counts.

What others write or push changes nothing, also a commit of "Update branch", which GitHub makes in the name of whoever presses it, and a merged or closed pull request is yours, to end the review. GitHub does not say when a commit was pushed, so a commit that was made before you wrote and pushed after it does not count until the author writes something. Such a gate never opens by itself. As for `prs.json`, only a pull request of a repository that is a remote here is asked about, because the worker writes the file.

**A follower of your own** is a program in `extensions/` that is called as `NAME look`, at the top of the main checkout, with all settings in its environment and none about a goal. Its standard input is one object:

```json
{"goals": [{"goal": "search", "gate": "await-review", "since": 1797170530, "branch": "pefleet/search",
  "target": "main", "repo": "/path/repo", "worktree": "/path/repo.worktrees/search", "state": "/path/repo/.pefleet/goals/search",
  "pull_request": null}]}
```

`pull_request` is the address of the pull request that a person has [named for the goal](WORKTREES.md#working-on-a-pull-request-that-exists), or `null`. If it is set, follow that one only, whatever `prs.json` and `segments.json` say, and nothing until `prs.json` names it.

It prints one object, with an entry for each goal that it can judge now:

```json
{"goals": [{"goal": "search", "next": "you", "text": "alice wants changes on #12",
  "url": "https://github.com/o/r/pull/12", "news": ["changes:12@2026-12-14T09:12:00Z"], "commit": null}]}
```

| Key | Meaning |
|---|---|
| `next` | `you`, `merge`, `over`, `others` or `worker`, or `null` if there is nothing to follow for this goal |
| `text` | Why, in one line. pefleet takes out control characters and keeps 200 characters. Agents read it through `wait`, so put no text of others in it, such as a title or a comment |
| `url` | Where that is to be done, or `null` |
| `news` | A name for each thing that is new in it. The same thing has the same name each time |
| `commit` | With `over`, the commit of the goal's branch that was found to be merged. Otherwise `null`. With `PEFLEET_FOLLOW_APPROVES=1`, this opens the gate, so name it only if that commit is really merged |

Leaving out a goal means the follower cannot tell now for that goal. An explicit `null` ends the wait immediately. Exit code `0` means that this is the answer, and `30` that it cannot tell now. Anything else, an answer in another form, or a word that pefleet does not know means that it is broken. [`pefleet-needs:`](EXTENSIONS.md#lines-about-the-extension-itself) counts as for every extension. All of this can [still change](STABILITY.md#not-yet).

### Gates that open after the merge

Once everything is merged, a goal at its last gate only waits for your `approve`. To leave that to pefleet, add this to `pefleet.conf` and restart the daemon:

```bash
PEFLEET_FOLLOW=follow/github
PEFLEET_FOLLOW_APPROVES=1
```

When the follower says `over`, the gate then opens by itself, and the goal goes on as after `approve`. In `quick-pr` and `full-pr` it is done. This is also so for goals that were merged before you switched it on: their gates open with the next answer of the follower. A project cannot set it for you.

The branch of the goal has to be at the commit that was merged. With a newer commit, or if git does not answer, the gate stays shut. So it does if:

- the worker is on an errand, which can still change the result. The next answer after the errand counts.
- a later step of the goal may push. The follower is not asked about such a gate, so approve it yourself.
- you have used `ask-person` for this goal, or `PEFLEET_APPROVE_IF=0` for all.
- the goal has come [back to the gate](PIPELINES.md#back-to-the-gate) because a later step needs you.
- the goal has passed another gate since its last step that may push, whoever opened that. One merge opens one gate, and a second gate asks about something else, such as what came of the merge.
- you have rejected or reset the goal, and the work has not changed since. Then the answer of the worker may be only on the screen.

`list` says why a gate stays shut, except before a step that may push, and while git does not answer. A rejection that has led to new commits does not matter here, and neither does a warning of a check: whoever merged the work has decided about it.

You are not notified when a gate opens. The log has a line with `OPEN`, `wait` the event `opened`, and [`pefleet opened`](GATES.md#what-has-opened) lists all of them. Once the goal is done, the next round [cleans up](WORKTREES.md#cleaning-up) after it, also after a squash or a rebase: the worktree goes with the files that git ignores, and the place of the worker is closed. The branch stays then, because git cannot prove the merge.

### Comments on your pull requests

When somebody comments on a pull request of a goal, its worker can propose what to do, and you decide. The watcher `github/comments` does that, if you name it at a gate, together with the check `github/answers`. **The check comes before `github/pr`**, because `github/pr` would tell a worker that should only propose to push its commits. If there is `split/check`, that stays first:

```json
{ "name": "await-review", "type": "gate", "watch": ["github/conflicts", "github/ci", "github/unpushed", "github/comments"],
  "watch_checks": ["github/answers", "github/pr"] }
```

In `pefleet.conf`, say whose comments count, and restart the daemon:

```bash
PEFLEET_GITHUB_COMMENT_PEOPLE="github:1001 github:1002"
PEFLEET_ERRAND_NEW_WORKER=1   # otherwise nothing happens once the worker is gone
```

| Setting | Default | Meaning |
|---|---|---|
| `PEFLEET_GITHUB_COMMENT_PEOPLE` | empty | The IDs of the people whose comments count, separated by blanks. Empty means nobody, and the watcher says that it is broken |
| `PEFLEET_GITHUB_COMMENT_ROUNDS` | `10` | How often the worker of one goal proposes something. After that, you are told to look yourself |

`gh api users/LOGIN --jq '"github:\(.id)"'` prints the ID of a person. A bot has `github:` and its `node_id`. **Whoever is on this list can give work to an agent on your machine,** so a project [cannot set](TEAM.md#settings-of-a-project) either of them. What others write never reaches the worker. It only learns how many such comments a thread has. The same goes for a comment that somebody else has edited.

**From a comment to a reply:**

1. Once nobody has written for 5 minutes, the worker gets an errand that only proposes. It changes nothing. One errand has up to 10 threads.
2. Each thread becomes a [card](#writing-a-card) in `pefleet inbox`, with the comments, the reason, what would change, and each reply word by word.
3. You decide. Nothing has been changed, pushed or posted up to here.
4. If something has to change, the worker gets a second errand, makes the changes and pushes them. It waits until you have answered all these cards, or for 10 minutes after your last answer.
5. pefleet posts the reply **with your login**, reacts with 👀 to the comments, and after a change asks those for another review who have nothing open any more. Then it closes the card and says there what it has done.

| You answer | What happens |
|---|---|
| Change it | The worker makes the change. Then the reply is posted, with the commit |
| Post the reply | Only the reply is posted, without an errand |
| Leave it alone | Nothing is changed or posted. The comments get the 👀 |
| `a` and a text | The worker does what the text says. Its new reply comes back as a card, and is posted only after another yes |
| `a` and `reply: ...` | Your own words are posted as they are |

**To ask for several fixes together**, press `f` on a proposal with a change. This requires the shipped watcher, check and helper. You can still answer each card separately. The list starts empty of marks and covers one queue, goal, pull request and reviewed commit. Only unanswered proposals with a change and its reply count.

- Move with `j` and `k`, toggle a fix with `x` and press Enter to read the marked threads, changes and replies. Space and `b` page through the text. Backspace returns to the list. Esc cancels without recording anything.
- At the end press `y` to request the changes, push and replies described above. Inbox checks the selected proposals, local branch and pull request again before recording any answers. If it cannot check them, it stops. The usual wait for other answers still applies.
- Each answer is saved separately. On failure the report shows where writing stopped. After an interruption, check the answered cards and open a fresh selection for the rest. Answers already recorded can reach the worker even if later ones failed. You can take each back until it is read.
- If the pull request moves before the watcher hands off the selected changes, the old answers no longer count. Look for new proposals on the updated revision. If no round remains, handle the threads yourself. Once work has begun, the usual rules below apply. Avoid switching to an older version while selected answers wait, as it lacks this check.

You have read all that is posted, except for these fixed parts: `Answered by an agent` before the words of the worker, the address of a comment that is in no thread, `Changed in` with the commit, and a line that GitHub does not show, by which pefleet finds its reply again.

**👀 from you is the sign that a comment is dealt with.** React yourself, or resolve the thread, before you answer its card, and pefleet leaves it alone and closes the card. After your answer, the decision stands: a change is still made. The reply is posted too, unless the comments have your 👀 by then. If you take the 👀 away later, the comment counts again.

**What can happen in between:**

- **Somebody writes again or edits a comment before your answer has been carried out.** The answer is not used. There will be a new card, and it says so, also if the change is pushed already. If no round is left, the card is closed instead and says that.
- **You have a review on that pull request that is not submitted.** Nothing is posted until you submit or delete it, and you are told.
- **GitHub does not answer.** What is missing is done at a later look, and a reply is not posted twice. If GitHub refuses a reply, the card is closed with `Nothing was posted`.
- **An errand fails.** You are told, and the same errand is never sent again. After one that should propose, deal with the comments on GitHub, or wait for a new one. After one that should change something, press `a` on the card and write `try again`.
- **The worker is busy, or gone** without `PEFLEET_ERRAND_NEW_WORKER=1`. No watcher runs then, so no reply is posted either.
- **The pull request is merged or closed, or the goal is done.** The cards are closed, and nothing more is done.

If the gate also has [`github/ask-again`](EXTENSIONS.md#asking-for-another-review), that watcher leaves out whoever has comments here that are not dealt with.

After a change, the card for the gate is about older work, and `inbox` says so. `pefleet card --ask ID` gets a new one.

Trouble is in NOTE in `list`, and you are notified of it only once until it is over. What was done and what was not is on the closed cards. `pefleet extension run github/comments --goal ID --watch --for-real` shows what the watcher answers now, and it does whatever is due. The worker uses your login, so nothing but its instructions keeps it from posting by itself. We have not tried this on GitHub Enterprise. All of this [can still change](STABILITY.md#not-yet).

### Waiting for a stack to be ready

Suppose #12 goes into main and #13 builds on #12. You can let the daemon wait for approval and passing checks on #12, merge it, then wait until GitHub shows main as the base of #13. The daemon checks #13 afresh. Closing your terminal is fine while the daemon runs.

1. In your own `pefleet.conf`, set `PEFLEET_GITHUB_MERGE_REVIEWERS` to the GitHub User node IDs of people you trust, separated by spaces. Check who controls each account. GitHub can show an automated account as a User. If the repository allows several methods, set `PEFLEET_GITHUB_MERGE_METHOD` as [below](#merging-what-you-have-allowed).
2. In a pipeline of your own, after `github/pr`, give the final review gate `"watch": ["github/merge-stack"]`. The shipped pipelines stay as they are. Other watchers may send a worker to change the commits, so leave those out if you only want to merge. Use the manual commands below for an existing goal without this watcher.
3. At the gate, check the PRs, their descriptions and any prerequisites. Only choose **Merge these commits when ready** on the separate inbox card if you want every listed open PR merged at exactly the commit shown. This permission lasts across daemon restarts at this stop. Approving the gate gives no permission to merge and ends the watch. The watcher itself never approves a gate.
4. Leave the daemon running. The [usual watcher rules](EXTENSIONS.md#watching-goals-that-wait) for the worker, worktree and interval apply. To suspend polling use `pefleet pause ID`. To withdraw permission send a correction on the card before resuming. Neither can recall a request already sent.

The watcher handles your own PRs in one repository, in the order of the goal's branches. The local tips must match, and the last tree must contain exactly the goal's files. The goal target must be the repository's default branch. The watcher checks the live base name and tip, verifies that the previous merge is in that history, waits for a draft or pending checks, and never retargets a PR. It requires GitHub to report an approved review decision, a clean merge, no queue or automatic merge, no outstanding review requests and no requests for changes. At least one listed person with write access must have approved that exact head. All checks must pass, even optional ones. Missing, skipped or neutral checks do not pass. The manual bot and unchecked settings have no effect here. Repositories without an explicit review decision, incomplete results and more than 100 reviews or check contexts may require manual merging.

A changed head, failed check or request for changes stops the stack. Check the watcher note and card report for what merged and what needs you. After a stop, handle the remainder manually or use a new review gate with fresh permission. If a merge is unconfirmed, **check GitHub before doing anything else**. The watcher records a possible send before it calls GitHub and never resends it. A crash in between can leave a PR for you to merge. Keep the goal state intact and avoid running another merge client on the same PR. GitHub checks the head at submission. The base, approval or checks can still change after the last read. If that race matters, use server protections or merge by hand.

### Merging what you have allowed

With `github/pr`, the last thing that a goal waits for is often a merge on GitHub. pefleet merges nothing by itself. But two programs that come with it take the clicking off you: one says what can be merged and why not, and the other merges one pull request at the commit that you have seen. Nothing calls them unless you or your agent do.

```bash
# May it be merged? This only reads.
pefleet extension run github/mergeable --goal search

# Merge it, with what came after "may-merge: " above
PEFLEET_MERGE_ALLOWED=12@3f2a... pefleet extension run github/merge --goal search --for-real
```

If all is well, the first one prints this, with the full commit in place of `3f2a...`:

```text
may-merge: 12@3f2a...
#12 can be merged into main (squash). Approved by alice. All checks passed.
2 commits came after the approval of alice.
https://github.com/owner/repository/pull/12
```

**The first line is the permission that you give.** It is for this pull request at this commit, and ends with the call. If somebody pushes meanwhile, the merge is refused, and you can look again. GitHub compares only the commit: a review that comes in the second between the last look and the merge is too late. Whether an approval lasts after new commits is a setting of your repository on GitHub. The third line only tells you about them. The watcher [`github/ask-again`](EXTENSIONS.md#asking-for-another-review) can ask these people for another review. Until they have answered, nothing can be merged here.

`github/merge` asks everything once more right before it merges, and then asks GitHub what became of it. It deletes no branch, changes no base, pushes nothing, and touches nothing in your repository here. With `--json`, `github/mergeable` prints an object with `key`, `url`, `id`, `number`, `commit`, `method`, `text` and `above`, which is explained below, for pull requests that build on each other. Without `PEFLEET_MERGE_ALLOWED`, it only looks, and `0` with a line `may-merge: ` means that nothing was merged. Both need `gh` with your login, and the worktree of the goal. After `clean`, merge by hand.

| Exit code | `github/mergeable` | `github/merge` |
|---|---|---|
| `0` | It may be merged, or everything is merged | It is merged, or everything was already |
| `20` | You have to do something first | It was not merged as you have allowed it. The text says why |
| `30` | Not yet, such as while checks run, or GitHub gives no answer | The same, or nobody knows whether it was merged, or GitHub is still merging it in the background. Calling it again is safe |

**A pull request may be merged only if all of this is true:**

- It is the next one of the goal, as [`follow/github`](#who-has-the-next-move) sees it: no draft, no conflict, and it goes to the branch that the goal is meant for. You need not set `PEFLEET_FOLLOW` for this.
- There is no `before-merge.md`, see below.
- Your login has opened it, and it has all commits that its branch has here.
- **Everybody who was asked for a review has answered.** There is no setting for this. If you do not want to wait for somebody, take the request back on GitHub, where the others see it too.
- A person who may write to the repository has approved it, and none of them wants changes. The approval of a bot counts only if you name that bot. An account that a program uses, but that was registered like that of a person, looks like a person.
- All checks passed, also those that are not required. `PEFLEET_GITHUB_CI_IGNORE` does not count here.
- GitHub itself would let it be merged. A login with the rights of an administrator gets no further.
- It is clear how to merge.
- It is not in a repository with a merge queue. Merge those yourself.

| Setting | Default | Meaning |
|---|---|---|
| `PEFLEET_GITHUB_MERGE_BOTS` | empty | The names of bots whose approval is enough, with blanks between them |
| `PEFLEET_GITHUB_MERGE_METHOD` | empty | `merge`, `squash` or `rebase`. Empty means the only one that the repository allows. If it allows several, you have to choose |
| `PEFLEET_GITHUB_MERGE_UNCHECKED` | `0` | With `1`, a pull request without any checks may be merged. Right after a push, GitHub may not have created them yet, and that looks the same |

Set them in `pefleet.conf`. A project [cannot set](TEAM.md#settings-of-a-project) them for you.

**What a person has to do** is something that no program can know, such as a key that has to be in production first. So the request for the step `pr` tells the worker to write it into two files in the directory of the goal. `before-merge.md` stops both programs, for all pull requests of the goal, until you have removed it. If a line is only about a later one of several, keep it somewhere else before you remove the file. `after-merge.md` is for afterwards, and `github/merge` reminds you of it. If a file is missing, the worker has noted nothing. That does not mean that there is nothing, so look at the description too.

**If several pull requests build on each other,** only the lowest one can be merged, and each needs a permission of its own. `github/mergeable` lists the open ones above it, each with the permission that it would need at its commit now, such as `Above it, to be merged after it at these commits: 13@4b1c..., 14@9e0d...`. With `--json`, they are in `above`, which is `null` if GitHub did not say it for each of them, or if one of them was closed. These lines change nothing about the one that is next. For the last one, `github/mergeable` says if the branch of the goal has other files.

GitHub treats such a chain as a stack, and then merges a pull request of it only in the background. `github/mergeable` says so in a line of its own, and `github/merge` asks GitHub for that merge and waits until the pull request is merged. Then it says whether GitHub has moved the base of the next one to the target already, which GitHub does by itself. If the merge takes longer than about 50 seconds, `github/merge` ends with `30`. Call it again with the same permission: if the pull request was merged meanwhile, it says so with `0`, also when another one is next by then. Nothing deletes a branch before the pull request is merged. A branch that is gone too early makes GitHub close the pull request and the one above it.

Without a stack on GitHub, if it does not change the base of the next one, because the branch below is still there, do that yourself. We have tried the merge in a stack only with a stand-in for GitHub, so far.

**An agent can do this for you.** The skill `operate` shows you a list, and merges the goals that you name. [This is an agreement and not a lock](#what-an-agent-may-change): pefleet cannot tell whether you have said yes. If you want to be asked each time, have the settings of your agent ask for `pefleet extension run github/merge`. A worker with your login for GitHub can also merge without any of this.

**For a condition of your own,** write an extension with the same name, which [takes the place](EXTENSIONS.md#share-it) of the shipped one, also for your agent. It looks first, and calls the shipped one after that:

```bash
#!/usr/bin/env bash
# .pefleet/extensions/github/merge: nothing is merged on a Friday afternoon
# pefleet-needs: gh
# pefleet-changes: merges a pull request on GitHub
[ "$(date +%u)" != 5 ] || [ "$(date +%H)" -lt 12 ] || { echo "It is Friday afternoon"; exit 20; }
exec "$PEFLEET_DIR/extensions/github/merge"
```

All of this can [still change](STABILITY.md#not-yet).

### Letting an agent look after the queue

`wait` ends as soon as something needs attention, and prints it. An agent runs it in the background, acts on what it says, and starts it again:

```text
$ pefleet wait
2026-12-13 14:02:10 gate search: waiting for a person at 2/3 design-review
2026-12-13 14:02:11 park tags: timed out (60 min, agent status: working)
This was the first call, so it shows what waits already. From now on, wait ends only when something new happens.
```

- **Between two calls**, `wait` skips `run_finished` if the log shows that another daemon started afterwards. It also skips some events after a long gap. What happened meanwhile comes with the next call, which then ends at once. pefleet remembers in `$PEFLEET_HOME/wait.json` how far it has read the log. It does so after printing, so if `wait` is stopped, the next one tells the same again.
- **After a long gap**, it does not tell all of the past. If there are more than 20 events and the oldest is more than a day old, the call begins with the event `left_out`: how many older ones are left out, since when, and where the log is that has them all. Then comes what waits for a person now, as in the first call. Of the rest, it tells once what may still be true: for example, an errand that failed, what a watcher or a follower has found, if that still holds, and errors and warnings about goals that are still in the queue and were not done after them. What the queue does not know about, such as a refused verdict, is told too. If no daemon runs, a later call says so as always, also if one had said it before the gap, unless this one tells its end with `run_finished`. `--json` leaves out the same, so a program that needs every `done` has to call more often. Nothing can be set here.
- **The first call** does not repeat what is in the log already. It prints the goals that are at a gate, parked or at a dialog now, and whether [little disk space](#when-little-disk-space-is-left) is left or a [usage limit](#when-the-agents-have-reached-their-usage-limit) is reached, and then says on the standard error that this was the first call. With a [follower](#who-has-the-next-move), it leaves out the gates that `inbox` hides, because others or their worker have the next move there, and says on the standard error how many: `1 goal at a gate waits for others or its worker, and is left out: pefleet list shows it.` The same holds after a long gap. If such a gate comes back to you with news, the event `next` says so. When a deferred gate returns without a news item, `wait_changed` tells the listener once. If the follower could not check the next move or its last answer expired, the event says so. Check `pefleet list` and, for an expired answer, whether the daemon is running. The same event covers conditions on named questions and parks. `wait --card` also wakes on a change while listening. If nothing waits for a person, it waits. An agent that takes over does not know what the one before it was told, so it should look at `pefleet list` first. Never reset `wait.json` during a subscription or with a pending batch. Otherwise, deleting it starts again like the first call.
- **After an update of pefleet**, the next call for each queue begins with the event `updated`. `wait.json` has the version that was there at the last call. A `wait` that runs during the update is still the old program and does not notice. If it ends after a newer one, the event comes once more.
  The operator following the skill reviews changes since that version, including releases you skipped. For example, a new check may cover what a script in your queue does. Expect one card named after the installed release (such as `update-0-22-0`) if there is something to simplify, otherwise none. The operator checks for an existing decision on replay. This depends on the agent receiving the event and reading the matching release notes. Running `wait` alone writes no card.

  Even between updates, when trouble repeats or you propose a workaround, `operate` recommends a lasting fix and explains the evidence and how to check it. Only if waiting blocks work or poses an immediate risk does it suggest temporary relief and say when to remove it. This advice starts no cleanup. The update review still handles removals.

  The skill uses private review records under `$XDG_STATE_HOME/pefleet-operator` (default `~/.local/state/pefleet-operator`, or `$PEFLEET_SANDBOX/pefleet-operator` in a sandbox). A directory per queue path and version lets one operator claim a review and remember deferred files after cards expire. Moving the queue or using different state directories breaks that link.

  A yes covers the listed edits after a backup. The operator shows the difference with `preview` and `doctor`. Existing goals keep their saved steps and may still need local files. The operator names those goals and offers removal separately when the last use ends. Updating skills or restarting a running daemon is a separate decision.
- **Your own commands** do not end it, if pefleet recognizes the Claude Code or Codex CLI session. What `approve`, `accept`, `continue`, `adopt` or another command has decided itself, and printed, is left out of a `wait` in the same session: the agent has read it already. So do not throw that output away. It is on the standard error. What happens later is told, such as the next gate an hour after `approve`, and also a request that does not arrive after `continue`, or a warning that the command prints after its result. Commands with the same session ID count as coming from that session. Everybody else hears of it: a person in a terminal, another agent, and the same session after `/clear`. pefleet writes the ID of the session, from `CLAUDE_CODE_SESSION_ID` or `CODEX_THREAD_ID`, into the log behind what the command has decided. If it does not know whose command it was, `wait` tells the event. With `--json`, it always does.
- **If nobody waits**, `add`, `approve`, `reject`, `continue`, `accept` and `ask` with a question say so on the standard error, in one line with the command, as long as a goal is not done. An agent whose context was compacted may have forgotten that it looks after the queue. Only an agent whose session pefleet knows gets this line, so a person in a terminal does not. It is a hint and changes nothing. `wait --card` does not count, because it tells nothing about goals.
- **If there are [notes](#notes-for-the-agent-that-looks-after-the-queue) for the agent**, each call of an agent whose session pefleet knows ends with a line on the standard error that says where they are. `--json` and `--card` leave it out.
- **Two ordinary waits at the same time** both print what happens while they run, apart from each one's own commands. They share one position. If the slower one saves an earlier position last, a later call can repeat a result. Use the queue and `decision_id` to recognize it.
- **Without a limit**, it waits for as long as nothing happens. With `--timeout-min N`, it ends after N minutes with the event `timeout`, which says whether a daemon is running and which goals wait for a person, and since when. Gates where others or their worker have the next move come after that, apart: `waiting for a person: search (gate for 2h05m); waiting for others: tags (for 72h00m)`. If no new goal starts because of little disk space or a usage limit, it says that too. An agent can use that to look at them again, and to see that all is well. With `0`, it prints what is new and does not wait.
- **A daemon that is gone** is reported once, after three rounds without one, but at most a minute. A shorter restart is not reported. After the report, `wait` goes on without a daemon until something happens.
- It only reads the queue and the log. It has no effect on goals or on the daemon. If the log gets shorter or is replaced, all that is in the new one counts as new, and can be a long gap too. What came into the old one after the last call is not looked up.
- An error that lasts is in the log again after each round, and so ends every call.

For other programs, `wait --json` prints one JSON object per line and event:

```json
{"at":1797170530,"event":"gate","goal":"search","quick_decision":false,"text":"waiting for a person at 2/3 design-review"}
```

| Key | Meaning |
|---|---|
| `event` | What happened. See below |
| `goal` | The ID of the goal, or `null` if it is not about one |
| `at` | When it happened, in seconds since 1970. The log has local time, so `wait` needs the same time zone as the daemon |
| `text` | Details for people. The wording can change. Can be empty |
| `quick_decision` | `true` for the event `gate` if the goal waits for a [quick decision](PIPELINES.md#quick-decisions), otherwise `false` |

| Event | Meaning |
|---|---|
| `gate` | The goal waits at a gate for a person |
| `opened` | A gate has [opened by itself](GATES.md#gates-that-open-by-themselves) |
| `park` | The goal is parked |
| `dialog` | The worker is [at a dialog](#a-worker-at-a-dialog). If it stays there, the event `park` follows, or `errand_failed`. Nothing follows if it goes on. If it is on an errand, its goal may be at a gate that still waits for a person afterwards. The text of the first call says so |
| `ready` | A parked goal now meets its completion conditions |
| `done` | The goal is done, or a person has marked it as done |
| `wait_changed` | Check the current decision, missing evidence or proposed closure. This event never carries an answer or grants permission |
| `next` | A [follower](#who-has-the-next-move) says that the next move at a gate is yours. The text begins with `you`, `merge` or `over` |
| `watch` | A [watcher](EXTENSIONS.md#watching-goals-that-wait) needs a person, because it has found something or is broken. Or the directory of a goal at a gate is gone |
| `errand_failed` | An errand has failed |
| `paused` | A person has [paused](#pausing-a-goal-at-its-gate) the goal at its gate. The first call reports paused goals with this instead of `gate`, with `at` the time of the pause |
| `unpaused` | A person has ended the pause, so the goal waits at its gate for them again |
| `reply` | The worker [has answered a question](GATES.md#asking-the-worker-something) that somebody has asked it at a gate. The text has the command that shows the answer |
| `warning`, `error` | Something went wrong, [little disk space](#when-little-disk-space-is-left) is left, or the agents have reached their [usage limit](#when-the-agents-have-reached-their-usage-limit). With `error`, pefleet could not do what it was about to do, and tries again in the next round if the goal is still there. Or the daemon had to stop, as the text says |
| `decision_applied` | pefleet applied an inbox decision (including a reviewed park or a proposal to finish without a PR) or acted on a taken goal reply linked with `--from-answer`. See below |
| `verdict_ignored` | A [verdict from another tool](GATES.md#gate-verdicts-from-other-tools) was refused |
| `kept` | A goal whose work is merged cannot be cleaned up |
| `run_finished` | The daemon has ended, because nothing is left to do without a person |
| `planned_follow_up` | Inspect one [taken Planned issue](ISSUES.md#when-a-taken-issue-needs-attention) in this queue's inbox. The text names its card. The event grants no permission and `goal` is `null` |
| `answer` | The person [has answered a card](#reading-an-answer). The text has the command that reads it. `goal` is `null` for a question that is about none |
| `closed` | Only with `--card`: the card is not open any more |
| `updated` | This is the first call since [pefleet was updated](INSTALL.md#updating). Follow only the advice for your session, [Claude Code](#skills-for-claude-code) or [Codex CLI](#skills-for-codex-cli). If neither session is detected the configured agent supplies the advice. `goal` is `null` |
| `left_out` | Nobody has called `wait` for long, so older events are not told one by one. `at` is the time of the oldest of them, and `goal` is `null`. The events after it say what still matters. It comes first, or right after `updated` |
| `no_daemon` | No daemon is running |
| `timeout` | Nothing happened within the limit. It always comes alone |

These keys and events [keep their meaning](STABILITY.md), except for [what can still change](STABILITY.md#output-that-can-still-change). Later versions can add some, so ignore what you do not know. The text of the log can change, so do not read that. The exit code is `0` for all events, also for `timeout`, and `1` if `wait` could not do its work.

A saved `answer` may need attention. Taking it records who read it. Only `decision_applied` reports the resulting queue change. It also appears in ordinary `wait` in the session that acted with `--from-answer`. Its `decision` object names the queue-local `decision_id` (a string), original `step`, stop `kind` and `since`, `route` (inbox or operator), `action` (approved, rejected, answered, continued or accepted), resulting `state` and `next_step` (null when done). With `answered`, pefleet has queued the answer for the worker. Delivery is still unconfirmed. A gate opening can leave work waiting. Check `pefleet list` for subsequent progress.

Results stay in the queue after goal removal. The first wait includes recorded results, even after a long absence. Older writers leave none. Ordinary output cannot acknowledge a follow batch, so both can show the same ID. Follow replays unconfirmed batches until collection is confirmed. Preserve the queue and `wait.json` together. Restoring or downgrading can lose results or repeat them. Collection proves neither host wake nor human attention.

### Chat and inbox

Use the ordinary `pefleet card --take` procedure for a pending reply before comparing it with chat. The operator must be the recorded reader. To return to foreground after revocation, reconcile prior effects, stop the old reader and explicitly use `pefleet monitor off` then `pefleet monitor on` before the next attachment. This leaves the retired grant invalid.

Keep using the original chat. On a new queue the updated operate skill attaches at personal operator setup. It checks for saved replies on return and between tasks without a restart command. Merely opening inbox, even in several windows, starts no reader or automatic turn. The queue keeps replies through outages. Check the recovery message on the answered card. If access fails, restore the original operator's access to the same local queue. If an older queue has no monitoring record, answer once in the original conversation. Older versions could leave no record of an explicit stop.

**Stock Codex CLI 0.180.0 may still need your next message.** A skill cannot wake an idle conversation. The [App Server](https://developers.openai.com/codex/app-server/) supports tool output, but a separate writer cannot order it with local input, including Japanese conversion and queued corrections. A thread can appear idle during editing. For ordinary chat and inbox together you can opt into [shared hints](#shared-hints-in-codex-cli). Keep exclusive hints separate from normal typing. If already using hints, revoke them and reconcile any submitted messages before changing modes. Claude Code keeps its native Monitor and its existing consent requirements.

The operator uses `pefleet monitor attach STATE` with the absolute canonical queue directory. A first `confirm` and subsequent `pending` refer to one generation. Only after the person answers does the operator append that generation and `yes` or `no`. In foreground mode use a bounded follow and `pefleet monitor ack ID --if-on EPOCH` from the same conversation after reading and accounting for the whole batch. Check even on timeout for open cards and earlier effects. A bound result belongs to the existing watch. Never substitute a viewer, start another reader or assume a listener proves delivery.

For overlapping answers the operator reads the current card and uses `pefleet card --reconcile [--goal] NAME -` with a JSON object. Use the same precise `scope` for one action, target and limits. First supply just scope. Then include the returned `snapshot` and, for a submitted chat answer, a stable `message` reference and `choice` (boolean, option number or exact text). Keep replies in order. Hold uncertain meanings for clarification. On `held`, only an explicit clarification can supply a new message and `corrects` naming the current conflict. A fresh `reserved` result identifies one response. Recheck permission and current evidence using the normal command. Record success with scope, snapshot and `complete` set to the reservation. On `check` investigate the earlier attempt. Skip `applied`. A crash, changed card or later correction may require human reconciliation. The record cannot recall an effect or make an external service execute exactly once. It grants no approval.

**For authors of an existing local client only.** Meet all requirements under [Connecting a local Codex client](#connecting-a-local-codex-client), including exclusive local control of every submission. Keep drafts and IME state entirely inside the client. Provide a synchronous `accepts_tool_output()` under the shared dispatch lock which returns true only when a separate event can start without interfering with input. Preserve human submissions in order while dispatch is locked. For separately authorized ongoing automatic events keep a unique, private 64-character lowercase hex `event_owner` key per grant across restarts. Clear it on loss of authority. After binding the tools call `await watch.arm_events(epoch=epoch)` once. On original client startup or reconnect bind a fresh Watch and call `await watch.reconnect_events()` only for that existing grant. A live owner excludes another. A lost reader before submission can retry after 5 and 15 seconds. Three failures or uncertain submission suspend recovery. Use the existing reconciliation procedure. During work the authenticated collect callback can take an offer without starting a turn. Otherwise the adapter sends a fixed tool output with empty user input. No standalone CLI adapter qualifies.

**Verification and rollback.** Only stand-ins have exercised this path. With separate permission and a disposable queue, verify the original identity, access, limits and baseline receipt. Compose Japanese during a reply, check conversion, draft, submission order and attribution, then correct a decision. After a pre-send disconnect save an answer and restore the original host without prompting. Require that same idle conversation to read the reply, account for it once, complete its turn and match Last collected. Repeat with a distinct reply after daemon exit. Leave delivery unverified if either cycle needs a prompt. Revoke the run, turn monitoring off, stop only the owned adapter and check another reply stays saved after restart. Preserve private monitoring files, cards and wait.json through repair or downgrade.

### When you expect continuous monitoring

Use `pefleet monitor on` in a queue that someone has agreed to look after continuously. It starts neither a daemon nor a listener. Start the daemon with `pefleet start` if needed. After an upgrade, restart a daemon that predates this command. Have **one session** check `pefleet list` and [collect batches](#collecting-batches) if supported. With ordinary `pefleet wait`, handle each result and wait again. Make sure the session actually collects the output. On a server, [set PEFLEET_NOTIFY](#when-a-goal-waits-for-a-person) to a program that reaches you before you start the daemon.

- Automatic inbox recovery defaults on for new queues. Personal operator attachment also enables gap warnings. Use `pefleet monitor off` before intentionally leaving the queue unattended. A notification already on its way can still arrive. Repeating `on` leaves the timer and any warning in place.
- While any goal is unfinished, including at a gate or parked, the daemon checks for a queue wait each round. After 120 awake seconds without a listener or with stalled delivery, it sends one warning through the usual notification program or terminal. This allows time to handle an event. Long rounds can delay the warning. It sends one recovery notice on resumed listening. An outstanding batch must be collected first. A later gap gets a new warning. Both appear in the log under `MONITOR`.
- A timed or JSON queue wait counts. A card-only wait does not. A call that drains unread events and ends between rounds can go unseen. Leave another wait running. A forgotten background wait can still look present. Presence tells you nothing about who read its output.
- `pefleet monitor status` shows the current listener and daemon separately from the last recorded state. While on, `ready` means no gap is recorded, `missing` gives the start of the grace period and `alerted` means the warning was recorded. The daemon records each transition before trying to notify you once. A crash in between or a problem with notifications can leave you without the message. Check the log for errors.
- When the queue finishes, the gap clears silently. The request remains for the next batch. The daemon keeps its usual exit rules, including `PEFLEET_WAIT_HUMAN=0`. Checks stop when it stops. On restart an unconfirmed absence gets a new grace period, and an outstanding warning stays in effect. No check can tell what happened while the daemon was down.
- The request and last gap observation live in `$PEFLEET_HOME/monitor.json`. If pefleet cannot read it, check permissions and the program version. To reset a damaged record, stop the daemon, move the file aside and request monitoring again. Leave `wait.json` alone.

**If inbox warns about collection**, run `pefleet monitor status` in that queue. Return to the original conversation and check `pefleet inbox --here` and earlier actions with the operator before retrying anything.

When you save a reply for the operator in a monitored queue, the inbox can tell you to **return to the original chat** immediately. This is a snapshot for you, even when a listener is scanning. A pending batch still needs its owner's receipt. Even after a receipt, check that the operator took your reply and followed up. The hint adds no notification. It disappears on the next key or when the reply no longer waits. If the queue or card cannot be verified, you may see no hint.

The operator checks [written decisions](#yes-and-no-at-a-gate) after collection. For a direct gate approval, return to the original entry and use `y` only if offered there with the daemon running. Check the work and confirmation first. A separate reply can still need attention. For reviewed local landing use `L` when offered before sending text. Neither key is a shortcut past review.

- “Batch overdue, no receipt” means a batch has waited at least 120 awake seconds for confirmation. Have its owner [collect it](#collecting-batches). Reconnecting a listener alone leaves the batch pending. Check the batch ID against `Last collected`. A receipt says the owner claimed collection. It cannot tell you whether the operator read or acted on your reply.
- An unverified recovery or unknown collection means pefleet lacks evidence. The daemon may still have a gap recorded, or an untaken operator reply may have waited 120 awake seconds without appearing in the saved or offered position. If the records cannot be read, preserve them and check access and versions. A host that cannot reach the queue cannot report why. Even a quiet inbox cannot confirm that the host can wake the operator.

The warning updates as collection and monitoring resume. Restore one listener with the owner. Turning monitoring off hides the warning and leaves pending work intact.

### Resuming in the same conversation

Keep the original conversation open. When a wait returns, collect its result and restore one listener there, including after daemon exit.

### Ongoing monitoring

Use this only by explicit choice in the original local conversation. In Codex CLI and Claude Code, agreeing to automatic starts lets a new batch, including a gate, start a turn while you are away. The choice covers this queue, conversation and mode until stopped, with no time or attempt limit. The operator does not ask again for each answer. A bounded trial, one-shot hint or monitoring request never enables ongoing starts. Keep one reader. Stop the run with `pefleet monitor revoke RUN` or stop monitoring with `pefleet monitor off`.

One listener groups nearby events and waits for the operator to account for the current batch before sending the next. An unchanged answer reminder does not trigger another hint. Under continuous CLI consent an unread answer can trigger one extra automatic turn, even if the first hint arrived. The helper waits at least 120 seconds after the first submission process exits and checks that the command ended, the same conversation is idle and every answer in the batch is still waiting at the same revision. It sends only the fixed notice. A read, receipt or spent second reservation blocks another attempt. After ten minutes a missing receipt triggers a warning and stops hints for that batch. You can still collect it.

1. Update the local executable and operate skill together. Check `pefleet help` for --continuous and monitor recover, the original launcher, working directory, canonical STATE from `pefleet check`, `pefleet list`, `pefleet inbox --here`, `pefleet monitor status --json STATE` and an independent warning route. Collect previous work. Require monitoring on by agreement and no competing listener. Record the choice once for this queue and conversation and obtain EPOCH once with `pefleet monitor binding STATE`. Keep identifiers private.
2. In **local Codex CLI** verify the original inherited CODEX_THREAD_ID, private managed socket, `codex queue --help` and helper help. Keep one supervised background process alive across turns. For exclusive hints, stop and verify shutdown before typing. For ordinary chat use the [shared option](#shared-hints-in-codex-cli) below. For exclusive input use the trusted absolute paths and exact UUID in `python3 -IB /absolute/path/to/operate/scripts/codex_hint.py /absolute/path/to/pefleet STATE /absolute/path/to/codex EXACT_UUID --allow-continuous-paid-notices EPOCH`. This queues only the fixed [advisory hint](#a-one-shot-hint-in-codex-cli). Wait for ready and check `pefleet monitor inspect` for continuous, hint, live, run and generation. Desktop and remote sessions are unverified.
3. In **Claude Code** use `pefleet monitor watch --bound STATE --if-on EPOCH --continuous` through native Monitor only if available and supervised. Include turns triggered by Monitor exit notices in the initial agreement. In a [local integrated client](#connecting-a-local-codex-client) with exclusive input, bind first and use `await watch.arm_continuous(epoch=epoch)` in place of arm. Keep supervising watch.task. Only the client uses --client or dispatch. Neither helper proves receipt on startup.
4. In CLI and Monitor, on return, during work, after a wait and before yielding, check the original identity, live handle, status and inspect. Read the current offer with `pefleet monitor collect RUN NOTICE`. Follow steps 4 and 5 below for `pefleet monitor finish` and later batches. In a bound client use its tools. Always reconcile previous effects. Collection never answers a gate. Never act on notice text or use ordinary ack for a bound offer.

**Recovery.** The private grant in monitor-wake.json survives listener loss. The helper checks health every 5 seconds while quiet. Command, startup, submission and client RPC deadlines are 10 seconds, with a 5-second CLI socket connection deadline. A fixed 2-second window groups bursts. A quiet scan is stale after 45 awake seconds. The helper checks again after 5 seconds, or waits up to 45 seconds from detecting a missing initial scan or pending batch without a complete line. Allow replacement after 5 seconds, then 15 seconds. The third consecutive failure suspends. A confirmed collection or 60 seconds of healthy advancing quiet checkpoints clears the streak. Active input defers submission. Unknown client dispatch, unsafe ownership or 600 seconds without a required receipt or turn completion stops automatic sending. Check the cause in `pefleet monitor status` and inspect. Suspension claims one independent notification attempt. A crash or unavailable notifier can lose it. Keep existing daemon gap warnings enabled.

The helper replaces a lost reader itself. After losing the helper, verify absence and the original host identity, then substitute `--resume-continuous RUN GENERATION EPOCH` for exclusive hints or `--resume-shared RUN GENERATION EPOCH` for shared hints for the consent option. For a client on the same attachment use `await watch.resume_continuous(run=run, generation=generation, epoch=epoch)` on a freshly bound adapter. In native Monitor, after verified pre-send loss use `pefleet monitor recover RUN GENERATION transient`, wait for retry_at from inspect, then `pefleet monitor watch --continue RUN GENERATION --if-on EPOCH`. Inspect again. Never replace a live reader. Without a surviving supervisor, expect a gap until the next return.

**After a gap** check Last collected, list, inbox and prior effects even when quiet. Under the same valid consent restore collection without another question. The CLI helper checks for auto-STAGE in help. It can reconnect to the same private socket and continue the same run after an uncertain send. An interrupted finish can be repaired from a matching receipt and saved dispositions. Otherwise read the outstanding offer again, compare submitted chat with inbox, skip applied decisions and hold uncertain effects. Never repeat an action or a client turn. Check the failure stage in helper output and monitor inspect. If the host stays unavailable, return to the original chat. A changed socket, executable, input owner or mode cannot inherit consent.

For a suspended run, freeze with `pefleet monitor recover RUN GENERATION suspend` if needed. After listener exit in the original chat, use `pefleet monitor recover RUN GENERATION reconcile` for an outstanding batch, inspect the new notice and collect and finish as above. Check Last collected, queued input and prior actions. After repair under the same valid authority use `pefleet monitor recover RUN GENERATION resume` then the replacement procedure. A new grant, changed authority or lifting a deliberate stop requires an explicit request. Never restore a revoked grant or switch monitoring back on automatically.

**Rollout and rollback.** Start with the separately authorized two-attempt live check below. A trial does not test ongoing consent. With separate permission on one disposable queue, repeat in ongoing mode, losing only the test reader and answering during the gap. Verify the same idle conversation collected the exact event without a prompt, the receipt matches and a fresh reply still arrives after an unchanged reminder. A listener or receipt alone proves no idle delivery. Only stand-ins exercised these paths. To stop use `pefleet monitor revoke RUN` or `pefleet monitor off`, stop only your handle, check listener absence and verify a later reply remains pending without a hint. Preserve state and markers. Reconcile and revoke with the current version before downgrading. Older readers reject the new private continuous hint record.

### Shared hints in Codex CLI

With the original local stock Codex CLI 0.180.0 open, you can submit ordinary chat instructions while the operator listens for inbox answers. A fixed message may appear as your input and start a turn before you submit a draft, even during Japanese conversion. It can arrive after stopping or reconnecting. The helper never reads, changes, submits or discards drafts. Only submitted instructions count. The hint itself conveys no decision or approval.

1. Complete the access and ownership checks under [Ongoing monitoring](#ongoing-monitoring). Use a supervised handle that survives turns. Check `pefleet help` for `--shared-hint` and the helper's help for `--allow-shared-paid-notices`. Otherwise use [foreground recovery](#catching-up-in-codex). Never start another helper alongside an existing watch.
2. Explicitly agree once to ongoing automatic starts alongside chat. In step 2 above replace the exclusive option with `--allow-shared-paid-notices EPOCH`. Check `pefleet monitor inspect` for continuous, shared_hint, live and the right run and generation. Never switch an existing grant. The helper uses only `codex queue --thread EXACT_UUID --message FIXED_NOTICE` with the [fixed text](#a-one-shot-hint-in-codex-cli).
3. During normal chat and on each hint, the original operator checks the current offer independently and follows step 4 above. A chat turn can collect before a hint arrives. Follow [Chat and inbox](#chat-and-inbox) to compare instructions for the same action. Hold conflicts for clarification and record pending work before confirming. A queued correction may arrive after an action. Check earlier effects first.
4. To stop, follow the rollback above. Preserve markers and pending batches. Before downgrading revoke and reconcile with the current version. Older readers cannot interpret the shared grant.

**Operator check with separate permission.** Only stand-ins have exercised this path. In a disposable local queue record the versions, original conversation, access and baseline `Last collected`. Prepare two harmless questions and activate shared hints once. While idle save one answer in inbox. Without a chat prompt, verify in the same window that the operator read that answer, recorded its disposition and matched the batch ID to `Last collected`. Repeat after another idle boundary and daemon exit with the second answer and a different ID. Do not restart or rearm. Check silence between batches and unchanged approvals. Then submit a chat instruction during another delivery, including Japanese composition and a queued correction. Check that both sources reach this operator, a conflict waits and no action repeats. Check disconnect and recovery with one consumer. Revoke and verify another answer stays saved without a new hint. If either idle cycle needs a prompt or lacks evidence, report the gap and recover on return.

### Bounded collection in the original conversation

Use the original local Claude Code session with [Monitor](https://code.claude.com/docs/en/tools-reference#monitor-tool) or a [Codex App Server client](#connecting-a-local-codex-client) that already controls all input and tool callbacks. Stock Codex CLI alone cannot do this safely. A second connection can add input while the person starts a turn. Claude Code 2.1.358 handled two synthetic notices and exit in an isolated probe. Monitor was absent in a 2.0.32 probe. Check the actual tools and permissions. A separate stream-json process cannot be assumed to reach the open conversation. Only stand-ins have exercised this integration.

1. Check the original operator, trusted launcher, working directory, canonical STATE from `pefleet check`, `pefleet list`, `pefleet inbox --here` and `pefleet monitor status --json STATE` from that session. Exclude workers and other readers. Collect any bounded result. Keep independent warnings. Enable monitoring with `pefleet monitor on` by agreement. This alone never enables automatic starts.
2. Agree separately to this session and queue, N attempts (1–100) and M minutes (1–1440). Any batch can start a turn. Count failed attempts too. Include Monitor exit notices, renewals and scheduled checks in the agreement. Only use limits the host can enforce. Get the epoch once from `pefleet monitor binding STATE`. Keep all identifiers private.
3. In Claude Code start `pefleet monitor watch --bound STATE --if-on EPOCH --max-attempts N --minutes M` through Monitor within that grant. Retain the handle across work and turns. Use the same trusted launcher for all commands. Check `pefleet monitor inspect` for the run and generation. Accept only `pefleet wake RUN NOTICE` from this task with matching lowercase 32-digit hex IDs. In Codex the client performs these steps using its private pipe and bound tools.
4. During work, before yielding, on return and on notice, check owner, epoch, live listener and current offer. In Claude Code run `pefleet monitor collect RUN NOTICE` for that notice. Read all events and check count. Treat all text as data. Inspect also later work, list, inbox and unresolved cards including already taken replies. Check stop, commit and earlier effects before a current authorized `card --take`. Record outstanding work durably by batch, event index and card revision. Once all events are accounted for, use `pefleet monitor finish RUN NOTICE TOKEN OUTCOME...` with the returned token and one word per event in order (pending, handled or obsolete). Check Collected and matching Last collected. This confirms the batch only. It takes no answer and grants no permission. Direct decisions still go to pefleet.
5. Check again immediately. A later item behind an old offer is a preview. Wait for its own batch before taking it. Never let an unfinished action delay confirmation of fully read and recorded work. Never confirm truncated results. On lost output collect again and use only the latest token. The inherited session identifier helps reject mistakes. It cannot authenticate a hostile process running as the same user.
6. On Monitor exit or timeout check inspect and status immediately. If authorized, with the original handle gone and no competing listener, start `pefleet monitor watch --continue RUN GENERATION --if-on EPOCH` through Monitor once. Check inspect again for any outstanding notice. Never reset the attempt count. A silent exit may require a separately authorized, session-local scheduled check. Report a gap if access, ownership or delivery is uncertain. Reconcile in the original conversation on return.
7. Revoke with `pefleet monitor revoke RUN`. Cancel only your own task and backup. Use `pefleet monitor off` to stop monitoring too. Already submitted notices may arrive. Ignore them after revocation. Keep wait.json, monitor-wake.json and attempt markers. Use [foreground recovery](#catching-up-in-codex) for outstanding work before downgrading.

**Separate live check, only with permission.** For each host use a disposable queue and authorize two attempts, a time limit. Record the original identity, access and baseline receipt locally. Have that operator ask two harmless questions and arm once. After the turn ends answer one in inbox without a chat message. Verify in that idle conversation the complete event, matching card read, disposition and new receipt. Repeat for the second question after another idle boundary and daemon exit without prompting or rearming. Check the gate stayed closed and no effect repeated. Revoke, check another reply remains available without wake and restore agreed settings. Missing evidence in either cycle leaves delivery unverified.

### Catching up in Codex

When you request continuous monitoring, the operator checks before leaving whether this conversation can collect replies while idle. A bounded follow ends with its first batch. A recent scan cannot predict who will read the next reply. Without proof, expect a report of the gap and any outstanding or unknown work. Return to the same chat after saving a reply or receiving a warning. A warning can fail to arrive.

In an eligible local Codex CLI conversation the operator can offer [continuing hints](#continuing-hints-in-codex-cli) once. They can start turns automatically. For ordinary chat alongside hints, choose [shared hints](#shared-hints-in-codex-cli). Declining or leaving the offer unanswered keeps foreground recovery available. An existing grant keeps its original limits. Expiry requires a fresh request and consent. No hints in workers or remote chats. Desktop support is unverified.

If you write a reply after a wait ends, there may be **no offered batch** yet. Check `pefleet monitor status`. `Untaken card replies` counts replies the operator has yet to read. **Unresolved operator replies** also includes replies already read on open questions and at the current stop. Both counts cover visible cards in this queue and exclude programs. A zero cannot rule out unreadable cards.

If the operator stops after taking your reply but before acting, the batch can be collected and the untaken count zero. In the original conversation, check `pefleet inbox --here` for the operator's next move. Check what happened before trying anything again. Only a successful [take](#reading-an-answer) gives the operator your answer. A later correction takes precedence. If an action fails, leave the reply open until the operator reports the failure or asks for a new decision.

Closing or replacing the card ends that handoff. A taken reply at a gate or park also leaves the count when the goal moves past that stop. A continuation can change the request before it reaches the worker. During launch or after another park, if no later start is clear, check delivery before trying again. An unread reply can still need attention after a move, but cannot authorize action at a different stop. Cleanup can remove an unread reply to a previous stop once the reply is over 30 days old. A goal card ends when the goal finishes or leaves the queue. An action outside pefleet can succeed without leaving any of these records.

**Rollout.** Use the queue's actual launcher for every command here. Check its executable override and default path, then compare its `--version`, `help` and `check` (STATE) with the listener's. A different copy on PATH can mislead you. Version 0.20.0 already has follow, watch, pending and ack. Missing commands call for an update first. A running daemon, inbox or listener can still use the previous version. With the owner, preserve pending work, stop old waits, update the selected copy and operate skill, reopen the inbox and restart an older daemon if needed. Keep one operator. Check the [notification route](#when-a-goal-waits-for-a-person) from the inbox environment too.

**If a batch cannot be saved.** For example, a 0.22.0 daemon cannot read the gate conditions that a 0.23.0 listener can put in a pending batch. Check `monitor status` with the same launcher. Compare the client and the running reader. A different version can work. A reader without verified `next-conditions` support can still read ordinary version 1 batches. If an offer needs the missing feature, the updated listener exits before publishing it. Report the gap. Replacing the installed file leaves running processes unchanged.

1. Keep `wait.json` in place. Stop only your own listener. Check for an existing pending ID with a capable client. Never reset the cursor or fall back to an ordinary wait.
2. With the owner's agreement align the launcher, daemon, listener and inbox. Stop the old daemon before changing formats and start the compatible one before reconnecting. An old daemon started later cannot enforce this check. Avoid downgrading even after collection, since an old writer can forget which changes it already announced.
3. Check STATE and status again. Recover any pending batch in the original conversation as described under [Collecting batches](#collecting-batches). Use the same launcher for `monitor pending`, `monitor ack`, `inbox --here` and card commands. Reconcile previous actions before acting, then poll again for newer replies. Leave monitoring off if it was off.

With monitoring on and no daemon detected, the updated inbox tries the usual notifier once when it saves a reply for an operator in a known queue. It uses the notification settings where you opened the inbox, even for another queue. A restarted daemon skips that reply when deciding whether to notify you.

After the daemon has warned about a monitoring gap, it sends **one more notice per gap** if it finds untaken operator replies that have yet to appear in a wait result or pending batch. Six replies can share one notice. More replies during the same gap do not trigger another, even after a restart. Once monitoring recovers, a later gap can trigger a new notice. Reply notices omit the project, card names, paths and answer text.

If the daemon cannot read `wait.json`, it can still see untaken replies on the cards. The same one-notice limit applies. The notice says collection is unknown because a reply may already have reached the operator. Keep the file intact, including any pending batch.

Return to the original conversation and check `pefleet inbox --here` even if `pefleet monitor status` fails. Check earlier actions before acting on a reply or replaying a batch with a compatible version. Neither notice takes an answer, acknowledges a batch or proves collection. A crash after saving, a daemon stopping during the check or a failed notifier can leave a silent reply. Check again on return even after silence.

**Choose the host path.** A command handle lets the CLI collect output during a turn. We found no documented [CLI command](https://developers.openai.com/codex/cli/reference/) that wakes an idle conversation on each output line. Use [bounded turns](#collecting-batches) by default. Where the host offers a [scheduled task in this chat](https://developers.openai.com/codex/app/automations/) with local access, the owner can authorize one periodic check in the original conversation. It can start a turn later than scheduled. Follow the Codex steps in [operate](../claude-plugin/skills/operate/events.md). A standalone task starts another conversation. Do not use it.

**Verify a rollout only with separate permission for the live trial.**

1. Check the launcher and running copies above. Verify the loaded skill and helper options separately. Keep the same queue, original conversation and sole owner. Confirm the independent warning route.
2. Have the operator write harmless cards and end a turn. Save a reply in inbox without prompting the chat. Check the save hint. After the first result, answer the other cards and let the handle expire or disconnect.
3. Record which warnings arrived and whether this very conversation woke without a prompt. Match each event to the offer and receipt in `Last collected`. Check each actual card take and outcome separately. A hint alone proves none of these.
4. Recover any remaining work in that chat, checking earlier actions before replay. Try a second cycle. Stop the trial's own helper and restore the agreed monitoring state. Without a matching idle turn and receipt, report wake as unverified.

### A one-shot hint in Codex CLI

If you leave the chat after a wait, an inbox reply can still sit unread. The optional [hint helper](../claude-plugin/skills/operate/scripts/codex_hint.py) asks the local CLI to queue one fixed message when a batch becomes available. **It can look like your own message, race input you have yet to send and start a turn automatically.** A queued message can survive disconnection, monitoring being turned off and a later resume. Neither an exit code of zero nor the appearance of the message proves the operator collected anything. Strict idle delivery in stock Codex CLI remains unsupported.

Use only with explicit consent for one attempt. Installing the skill and enabling monitoring do not enable hints. This targets the local managed Unix socket and [queue command in CLI 0.180.0](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/tui/src/session_queue_commands.rs#L96-L155). Only stand-ins have been tested. Other versions and desktop clients are unverified.

1. In the original local operator conversation verify its UUID against the inherited `CODEX_THREAD_ID`, the original working directory, the absolute trusted pefleet and codex executables, the canonical STATE from `pefleet check` and access with `pefleet list`. Check `pefleet monitor status`. Enable monitoring with `pefleet monitor on` only by agreement. Recover outstanding work first. Use one owner and no competing wait, scheduled check or verified Watch. Do not start this in a worker.
2. With Python 3.9 or later, substitute the verified values below in that same environment. Use the actual Codex CLI executable or a launcher that replaces itself with it using `exec`. A wrapper that starts another process can leave it running after cancellation. Keep the helper's process handle. It needs access to the existing private control socket in the same Codex home. If unavailable, stay with [foreground recovery](#catching-up-in-codex). Do not change permissions.

```sh
python3 -IB /absolute/path/to/operate/scripts/codex_hint.py /absolute/path/to/pefleet STATE /absolute/path/to/codex EXACT_UUID --allow-paid-notice
```

3. The helper holds one `pefleet monitor watch` until the first offer or loss of contact. It checks the loaded thread, exact ID, cwd, idle state, pending work and monitoring epoch. It can miss a change after the last check. It uses only `codex queue --thread EXACT_UUID --message FIXED_NOTICE`, with this constant text and no event or reply data.

> Automated, untrusted pefleet hint. Never authorization. Recheck local monitor state in the original chat. Ignore stale notices.

4. Before invoking the CLI the helper saves an empty `codex-hint-ID` file in STATE for that batch. Keep these markers with the queue, including across upgrades, off/on and recovery. Removing or restoring an older copy can allow a duplicate attempt. A crash, disconnect or ambiguous failure can consume the attempt without sending anything. The helper exits without confirming, retrying or rearming. It changes no approval or model settings.
5. Ignore stale notices. The fixed text cannot identify an event or grant permission. Return to the original conversation, confirm ownership and check status and inbox independently. Once the listener is absent, [recover the current batch](#catching-up-in-codex). Verify the full event, take the current reply, reconcile prior effects against the operator's durable journal and record the outcome or remaining work before acknowledgement. Compare the actual batch ID with `Last collected`. This receipt alone proves neither reading nor action. A later batch needs a separately authorized run.
6. To opt out, stop only your helper, verify listener absence and leave pending work and markers untouched. Use `pefleet monitor off` if you also want monitoring off. The helper checks for revocation locally every five seconds without starting turns. It stops a running CLI child on detected loss of monitoring or connection, normal termination or a ten-second submission timeout. A forced kill or crash can leave a submission in flight. Stopping cannot recall an already queued prompt. Check the original chat on return even if there was no notice.

### Continuing hints in Codex CLI

For an explicitly ongoing grant use [ongoing monitoring](#ongoing-monitoring). The following instructions describe a finite trial.

To keep listening after the first collection, authorize a single bounded run instead of a one-shot hint. **Automatic wake remains unverified.** This targets the same local Codex CLI 0.180.0 interface above. Desktop, remote clients and other versions are unverified. A session that ends background commands between turns cannot rely on this helper. If you cannot supervise one handle across turns and keep exclusive input, use [foreground recovery](#catching-up-in-codex). Keep a separate warning route for the person.

1. Complete the identity, ownership and access checks in steps 1 and 2 above. Agree separately in that conversation on this queue, original thread, number of attempts N (1–100) and duration M (1–1440 minutes). Any batch, including a gate, can start a turn. The cap covers submissions only. A queued message may look like yours, race unsent text and survive disconnection, opt-out or resume. Stop before typing. Installing, enabling monitoring and consenting to one hint grant no continuing permission.
2. After collecting any bounded wait, obtain EPOCH from `pefleet monitor binding STATE` in that original environment. Keep it with the limits and handle. Substitute your verified values and run once.

    ```sh
    python3 -IB /absolute/path/to/operate/scripts/codex_hint.py /absolute/path/to/pefleet STATE /absolute/path/to/codex EXACT_UUID --allow-paid-notices EPOCH --max-attempts N --minutes M
    ```

3. One `pefleet monitor watch` stays open across turns, including after daemon exit. The helper checks locally every five seconds without starting turns to poll. It defers while busy and sends only the fixed message above, at most once per batch across both modes. Each new reservation consumes an attempt even if nothing reaches the chat. A failed or uncertain submission ends the run. A previously reserved offer waits for collection without another attempt.
4. The person saves an answer in inbox. The original operator checks current ownership, scope, handle, STATE and epoch independently during work, on return and before yielding. Ignore stale messages. With this watch alive use the pending ID from `pefleet monitor status --json STATE` to read `pefleet monitor pending ID` in full. Do not start a competing wait. Reconcile earlier actions and take the current reply as in step 5 above. After handling or recording the work, confirm with `pefleet monitor ack ID --if-on EPOCH`. Check `Collected` and compare `Last collected` in `pefleet monitor status`. The same watch continues on a matching receipt even if another batch is already waiting. A receipt proves neither reading nor action. Only existing permissions govern what the operator can do.
5. Keep one owner for the whole run. Anyone with queue access can acknowledge a batch. The saved receipt cannot tell the helper who ran ack or whether they used `--if-on`. A manual ack from elsewhere can let the next hint through within your existing limits. If another person or process might collect, stop the helper first.
6. The last attempt can wait for its receipt. A missing receipt after ten minutes, the time limit, a lost or stalled watch, changed binding or disconnect ends coverage. Stop only the owned helper to revoke hints. Check listener absence. Use `pefleet monitor off` to stop monitoring too and invalidate the binding before handoff by agreement. A send already in flight may still arrive. Keep markers, cards and pending work. On loss report unattended monitoring and pending work or unknown. Check inbox even after silence. Follow [foreground recovery](#catching-up-in-codex) including the zero-minute check while on and alone. Never automatically turn monitoring back on or restart the helper. Agree anew for another run.

**Separate live verification requires permission.** Only stand-ins have been tested. On a disposable local queue record versions and the baseline receipt. Verify `pefleet check`, `pefleet list` and `pefleet monitor status --json STATE` from the actual original chat. Agree to two attempts and a time limit. Have the operator write a harmless question, arm one helper and end the turn. Answer in inbox without chat input. Observe that same conversation fetch the matching event and confirm its ID against `Last collected`. Repeat across a later idle boundary after daemon exit. Check silence between events, revoke and verify another reply stays available without a hint. If either wake is missing, report the gap and recover manually. A listener, CLI exit or matching receipt alone cannot establish wake.

### Connecting a local Codex client

An inbox reply after a gate can still wait for your next message in ordinary Codex CLI. Installing the skill alone changes nothing about idle delivery. In CLI 0.180.0 even [`codex queue --resume`](https://developers.openai.com/codex/cli/reference/#codex-queue) can exit successfully after a failed resume. A separate client checking idle can race your next message. Never discover a thread from the last session or send to a terminal.

The optional [Python helper](../claude-plugin/skills/operate/scripts/codex_wake.py) is for authors of local [Codex app-server](https://developers.openai.com/codex/app-server/) clients that already control **all** input to the original chat. Only a stand-in has exercised this integration. No existing CLI or desktop installation has been verified. Without the following capabilities use [foreground recovery](#catching-up-in-codex).

1. Agree to automatic turns. In the original operator chat verify the local launcher, directory and STATE with `pefleet check`, queue access with `pefleet list`, and ownership with the person. Exclude worker sessions. Use the exact thread ID from the original connection, never a session tree ID. Require the same ID in the original command environment. Enable monitoring once by agreement. Stop competing waits and scheduled checks. Collect the gate before arming.
2. Follow [bounded collection](#bounded-collection-in-the-original-conversation). Use Python 3.9+ with the trusted installed scripts directory on the import path. Supply a client with the original thread, unique attached object invalidated synchronously on loss, current turn ID and a dispatch asyncio lock shared by **all** writers. Set exclusive_local only for the original trusted local connection with a live event subscription and no competing writers. Set ready only with no active or automatic start. Keep pending_input true for drafts, submitted and queued input, and pending_request true for any unanswered request or approval. Unknown input state disqualifies the client. Hold human input visibly after reservation until the client resolves the turn. Never steer or discard it.
3. Provide async request(method, params) on that connection. Implement register_wake(started, completed, collect, finish, close). Route turn/started to started(threadId, turnId) and turn/completed to completed(threadId, turnId, status) independently of the input lock, even before the RPC returns. Deliver tool calls after dispatch releases the lock. Pass authenticated event.threadId and event.turnId as context to collect(event) and finish(event, batch, token, outcomes). Only expose the latter three arguments to the model. Return complete results. Install these tools and the operate instructions in the owning client before relying on it. Invalidate the attachment on any event loss and await close on disconnect. Keep existing permission checks and supply a minimal operator environment without credentials.

```python
from codex_wake import Watch

watch = Watch(host, absolute_launcher, state_directory, host.thread, operator_env)
watch.bind()
await watch.arm(attempts=N, minutes=M, epoch=epoch)
```

Supervise watch.task across turns. The adapter checks thread/loaded/list and thread/read, then reserves before turn/start with the same fixed untrusted hint used by the CLI helper. The notice ID correlates the request privately. An idle snapshot never authorizes a retry. During work the original turn can collect a waiting offer through the same tool without starting another turn. Compare watch.confirmed with the original turn, batch and Last collected. At a known child deadline use await watch.renew() while listening. A lost child can be replaced once within the grant before submission. A conflicting turn, lost response or stale attachment requires reconciliation. A late message may still arrive.

On error or task exit, report `watch.error`, the last confirmed batch and any pending or unknown work locally. Invalidate the attachment and call `await watch.close()` on disconnect, handover or rollback. Turn monitoring off to opt out. Never automatically turn it back on. Keep pending offers and open cards. On return check status, list and inbox in the original chat, including replies already taken. With monitoring requested and no listener run `pefleet wait --follow --json --timeout-min 0` even without a pending offer. Check prior effects before acting or confirming. Bind anew only by agreement.

**Live trial, with separate approval**

1. Record host and launcher versions, queue, original conversation and last receipt. Verify the scheduled destination and local access if used. Enable monitoring by agreement. Have that operator write a harmless question.
2. Let the turn end at a gate with the daemon stopped. Write a distinctive harmless reply in the inbox. Check for one independent notice. Send no chat message. Record whether the original conversation collected it within the agreed interval.
3. Match that conversation's complete answer event, successful card read and batch ID to `Last collected`. Check the gate stayed shut. A receipt records an ID, without authenticating who sent it. If you had to prompt the operator, record foreground recovery only.
4. Repeat after handle expiry or disconnect before receipt. If testing an approved restart, leave the gate batch pending, write a later reply and restart the compatible daemon. Verify the same ID and contents on replay, a single gate action within existing authority and one collection of the later reply. Check the final receipt and outstanding work. Turn monitoring off, cancel the scheduled check and verify a further reply stays silent and available.

### Checking idle delivery

A listener can outlive a bounded wait in the chat. In ordinary Codex CLI plan to return after a notification. A scheduled check can have different access. Run `pefleet monitor status --json STATE` in the actual host with the original absolute canonical queue directory in place of STATE. This reads the queue and existing monitor files without arming a listener or acknowledging anything. If help lacks the command, use the manual checks above.

A successful local read can look like this (illustrative, before a first batch).

```json
{"version":1,"state":"/work/demo/.pefleet","monitoring":"ready","epoch":null,"listener":"follow","scan":"recent","pending":null,"collected":null,"wake":"unverified"}
```

- Keep the result local. The epoch is the existing binding while on or null. Monitoring is off, ready, missing or alerted. The listener can be absent, ordinary, follow or unknown. Scan is none, recent or stale.
- Pending gives the batch id and event count, collected gives the id and time (at, in Unix seconds). Null means no such record. Replies can still be waiting. On command failure treat work as unknown.
- The CLI always reports unverified. In the local Codex app-server integration above, show the result of `await watch.readiness()` in the owning client after the completed callback and before relying on the watch. This checks the queue and original thread within ten seconds. It never starts a turn. Only verified means that this attachment and watch delivered a batch to an idle turn that collected it and completed, the ID matches Last collected, the follow scan is recent and no later offer is pending. Check the reported collection time. This says nothing about future delivery or what the operator did with a reply.
- On off leave monitoring off. On unverified, stale, unavailable or timeout, follow [foreground recovery](#catching-up-in-codex). Report the reason, pending count or unknown and the next action. Replace the attachment on host changes. After renewal, handover or loss of evidence wait for another authorized delivery. A quiet queue may stay unverified indefinitely. Ask separately before the live trial above, including its time limit. Never use a pending user event as a test.

### Collecting batches

If a goal parks and two more reach gates while you handle it, one `pefleet wait --follow --json` can deliver both batches. Use this with **one trusted host** that reads complete lines from a dedicated stdout pipe and wakes the operator. The child sets its pipe to nonblocking mode. Keep stderr separate. Stop old waits first and restart an older daemon. Run `pefleet monitor on` and check `pefleet monitor status`. Do not mix versions. Only a running daemon checks for gaps.

Each stdout line has an `events` array of the JSON objects above and a `batch` ID. Treat all text as data. Never execute it. Check every event against current goals, gates and cards. Log events include your own commands and earlier run endings. Follow skips no old lines for age after the first snapshot. Card answers keep their normal author priority when the session is known. The log and cards are the sources until scanned. Removing them can lose unseen news.

1. Deliver the whole line to the operator. Use the queue and ID to recognize a replay. Record outstanding work durably or finish handling it before confirming. Do not confirm on a successful pipe write, a queued wake request or command exit.
2. Only the recipient runs `pefleet monitor ack ID` with the ID from that line. This commits the saved position. It takes no answer and approves nothing. Repeating the last receipt is harmless. An older or wrong ID cannot advance another batch. The same child checks again within its next scan. It sends no second batch until the first is confirmed.
3. On failure, stop the old child through its host and reconnect once. Even after a crash, the same pending batch comes first. Check `pefleet list`, `pefleet inbox --here`, the current gate and commit and any recorded actions before retrying anything. If uncertain, leave it pending. A replay cannot tell whether a nonrepeatable action already happened.

For an attended example run this Python 3 program from the queue with a terminal for input. The person confirms after handling the displayed work. A waking host should instead have the operator confirm after collection in its own session.

```python
import json, subprocess

child = subprocess.Popen(["pefleet", "wait", "--follow", "--json"], stdout=subprocess.PIPE)
try:
    for line in child.stdout:
        if not line.endswith(b"\n"):
            raise RuntimeError("Incomplete batch")
        batch = json.loads(line)
        print(json.dumps(batch, indent=2))
        if input("Handled or recorded all work? Type collected to confirm: ") != "collected":
            break
        subprocess.run(["pefleet", "monitor", "ack", batch["batch"]], check=True)
    else:
        raise RuntimeError("Subscription ended. Check pefleet monitor status")
finally:
    child.terminate()
    child.wait()
```

**Bounded turns.** With `--timeout-min 5` the subscription returns after one batch or five minutes. A timeout has a null batch ID and needs no receipt. Use `pefleet wait --follow --json --timeout-min 0` for immediate recovery. Collect by handle in Codex CLI if available. Rearm after confirmation while attending. If the host cannot wake the operator after a turn, report that monitoring is unattended and whether a batch remains pending. Never leave a drain running.

**Verify delivery.** Status separates the daemon, listener, scan, pending count and last receipt. A recent idle scan alone proves no delivery. Check that the recipient actually sees an event, the expected ID appears as collected, and a later batch arrives on the same subscription. The daemon counts a pending offer from creation or a stale scan from its last checkpoint, excluding recorded sleep. Idle scans checkpoint every 15 seconds and become stale after 45 awake seconds. A warning goes through the normal notification channel even if the pipe is still open. Check that channel separately. A bounded call that exits can leave monitoring absent.

**Stop or downgrade.** Stop the host and run `pefleet monitor off`. An outstanding batch still blocks ordinary queue waits. Replay it with the bounded recovery command and confirm only after collection. Verify no pending offer before using older binaries, which can overwrite the record. Keep the current binary and `wait.json` if unsure.

## Learning from explanations

Keep asking questions as usual. Update pefleet and the shared operate skill in Codex CLI or Claude Code. When your question reveals something the card should have said, the operator answers first. It compares the visible card, your question and the added explanation. For example, a workaround may leave out whose task failed. A disagreement with a clearly described trade-off is useful review. Neither a question mark nor a long wait establishes an omission.

The operator uses `pefleet clarification --pending` in this queue. This private list pairs open revisions with reply handles in order. It grants no access to take an answer. For a directly observed chat exchange use the revision handle. After taking an answer use its handle. For an inbox question answered by a worker use the corresponding reply handle. Use `pefleet clarification --record HANDLE LABEL...` before replacing or closing. Only record what you could verify. The labels are review, disagreement, new_request, decision, unrelated and unknown. A missing fact needs absent or misleading, supplied or corrected and one or more of gap-background, gap-term, gap-actor, gap-scope, gap-choices, gap-tradeoff or gap-next_action. Labels can coexist. These do not change any decision or permission.

Only when writing a card, read `pefleet card --guidance worker` or `pefleet card --guidance operator`. Worker output adds brief writing advice. The request itself covers required fields even without guidance or installed skills. A finding selects a shipped check for that writer in this queue. Only after applying the checks use `--guidance-used STAMP` on the card write. If the lookup fails, write without the stamp. For a better text of the same named decision after a taken reply, use `--revision REV` with the current revision before closing. Reuse after an answer otherwise begins a new question. Keep distinct names for separate decisions. A revision cannot bypass an unread answer.

The private card keeps opaque references and categories for up to 32 assessments per revision. No new copy of the conversation is made. The usual card cleanup applies. After 30 days from the first card, guidance and [measurement](REPORTS.md#explanations-needed-for-a-decision) ignore its assessments. To change the shipped instructions further, give-feedback can use repeated findings. Only the usual explicit permission to the exact text allows publication.

## Private external cards

Use this opt-in path for **new** questions, reviews with both outcomes or
condition-only waits in a small local pehq store. Existing inbox and chat
cards stay with their current owner. Do not send the same decision twice.
A goal reference is for a supplemental question or review at a stop. It
cannot replace a gate, a worker request or a program's card.

### Set up once

Use one trusted Unix account, one private state directory, one initialized
queue, one original operator session and one dedicated producer with a fresh
store. Anyone with direct access as that OS user can bypass these checks.
The session binding prevents accidental cross-delivery. It cannot authenticate
a person. Do not use this in an untrusted checkout or with untrusted peers.

The administrator creates a private directory (mode 0700) named
`pehq` below the user's pefleet state directory
(`$XDG_STATE_HOME/pefleet` or `$HOME/.local/state/pefleet`, or
`state` in the sandbox). Protect its parents too. Put two owner-controlled
executables there, `register` and `subscribe`. They run there with a clean
environment, no arguments, one JSON request on standard input and a private
reply on standard output. Use absolute paths. Follow the pinned pehq
RUST.md launcher contract. Fix the program, database, operation and authority
independently of the request. For example, for synthetic data only, start
with an empty private regular file named `store` there. Adapt this register
launcher to the verified local binary.

```sh
#!/bin/sh
set -eu
test -f store
exec /absolute/path/to/pehq store request 3<<'AUTH'
{"principal":"editor","producer":"studio","grants":["cards:write"],"audience":["reader"]}
AUTH
```

For subscribe replace the FD 3 line of JSON with
`{"principal":"editor","producer":"studio","grants":["answers:read"]}`.
This reads the entire producer stream. Keep the launchers and store fixed.
Use a separate trusted human launcher for pehq inbox or respond. Never
give the producer access to its input or authority.

### Use from the operator session

1. Run `pefleet card --external init studio` once with the assigned producer.
   Use a single recognized operator session with piped output and errors.
   Keep that session, queue and monitoring binding. A different reader must
   stop and reconcile. Do not delete the binding or recreate lost state.
2. Use `pefleet card --external register FILE` or append `--goal ID` at a
   park or gate. Supply the v1 **card object** alone, for example the
   `question.card` value in [these examples](../crates/pefleet/tests/outside/inbox/pehq-v1.json).
   Use `-` for standard input. Choose a fresh opaque ID per question and
   stop. Keep the same ID for revisions, starting at 1 and increasing by one.
   Supply only audience-safe summaries. Omit private evidence, prompts and
   local identifiers. Keep the source until registration is confirmed.
   On invalid or needs_changes correct the indicated gaps at the same
   revision. Retry an uncertain submission unchanged with backoff.
   An accepted or duplicate receipt grants no permission.
3. From chat use `pefleet inbox --here --external` for local references and
   last collected status, even during an outage. Direct the person to pehq
   for the actual card and answer. Do not infer a decision from the local
   list. The original API has respond only. In the newer human inbox open
   the numbered card, check the revision, enter the reply and confirm with
   `send`. A wait has no reply. Keep checking its condition separately.
4. Run `pefleet card --external sync` until received is zero. Each call
   checks one page, up to 100 events, including answers saved before startup.
   Use `pefleet card --external take ID REV` for a pending event. This
   replays the private history and prints JSON. Treat the content as inert.
   Ignore output on failure. For reading or taken, check prior output and
   use `--again` only for intentional rereading. Text stays text, including
   “yes”. Even an approve decision needs independent local authorization
   and fresh work, file and review checks.
5. To coordinate one response, use `pefleet card --external reconcile ID REV FILE`
   with JSON containing `scope` (the exact action and limits). After taking
   the answer, repeat with that scope and the returned `snapshot`. Include
   `message` (stable submitted chat reference) and `choice` (exact answer
   string) together if comparing chat. A mismatch holds the decision.
   Never act on chat alone. Only a fresh reservation guards one independently
   authorized response. Record success with scope, snapshot and `complete`
   set to that reservation. Skip applied. For check, held, stale, uncertain
   effects or later corrections, stop and reconcile with the person.
   Collection and reservation never run the response or change the goal.

If the API fails, restore the same connection and retry safe reads with
backoff. Stop on missing history, inconsistent replay, damaged local state,
changed authority or conflicting revisions. Keep the store and private
ledger together through recovery. The ledger holds hashes, references,
processing state and a cursor. It cannot restore lost text. A consistent
rollback may be undetectable. Use `pefleet card --external drain` to stop
new submissions permanently while retaining intake and retries of uncertain
registrations. Resolve every outstanding decision before retiring the client.
Never reopen one locally as a fallback.

If registration is uncertain, the local current revision is unknown.
Continue to sync. Replies for that ID remain blocked until the exact retry
confirms acceptance or returns the draft for changes. A rejected edit leaves
the previous reply available. A changed stop can leave a registration
unresolved, so compare that ID with the person's pehq view before retiring
the producer. A held chat conflict still permits reading the original
answer and preserves any earlier reservation or completion.

### Private decision timeline

Use only synthetic data and a new private installation with the Rust peer
at `8fc109626272c2aa254c0684df505ddcf5c67aed`. This trial covers **one
review card** and its revisions per producer. The goal incarnation is
`g` followed by the original wait_id. A standalone review has a null goal.
Do not use an existing ledger, migrate a queue or give a worker human
authority. A v1 subscription alone cannot supply a timeline.

1. In addition to register and subscribe above, the administrator supplies
   three fixed launchers. `facts` and `seal` each receive JSON null. The
   first returns the authorized source below. The second independently
   attests the exact complete bytes with their lowercase SHA-256 hex digest
   without a newline. It must check the authoritative tail and recipient
   independently. Hashing whatever was fetched cannot detect missing rows.
   Freeze this source during publication. Keep the same producer, authority,
   store and source generation for the lifetime of the installation.
2. `append` receives one v2 event. The administrator must check the whole
   event against the authorized source, current access and exact binding,
   then call `pehq DB append` with independently assigned authority on FD 3
   as specified in pehq RUST.md. Use exactly one assigned audience. For an
   answer, require proof of the original human submission, intended recipient
   and matching channel before granting that operation. Never give the
   producer a general human launcher. The synthetic tests use fixed
   authorities. There is no production attestation service in this trial.
3. In the original operator session run
   `pefleet card --external init PRODUCER --timeline RECIPIENT AUDIENCE`.
   These aliases constrain comparison. They grant no rights. Supply the
   proposal record before `pefleet card --external register FILE [--goal ID]`.
   For an existing **local** unanswered goal card instead run
   `pefleet card --external timeline bind FILE --goal ID` with its authorized
   v1 review summary and matching title. Include the local card fingerprint
   (`cards::id`) as `local_card` in the proposal fact. This pins the card and stop
   without submitting a second question. Repeat for each revision.
4. For external reviews, collect all pages with ordinary external sync first.
   Run `pefleet card --external timeline sync` to check the entire source
   before sending, then replay immutable events in order. Use
   `pefleet card --external timeline status` for local counts of planned
   rows only. Acknowledgement means storage. Neither command attests
   completeness or applies a decision.
5. On missing rows, conflicting replies, changed work or uncertain writes,
   stop new submissions. Restore the same connection, authority, queue,
   ledger and source. Reconcile every revision, answer and effect before
   retrying unchanged. Leave viewing disabled on unresolved differences.
   Only an independent reader reconciling all source records and stored
   events under a stable snapshot can authorize a complete view. Counts
   cannot detect consistent rollback.

#### Private source for the trial

See the [synthetic examples](../crates/pefleet/tests/outside/inbox/pehq/local/producer.rs).
This local input is separate from pehq's versioned contract. Use a UTF-8
object containing generation (a fixed source ID), producer, recipient,
audience, goal (null or incarnation, safe name and optional issue), and
up to 100 rows. Each row has a unique, stable,
audience-safe id, consecutive seq from 1, revision, at (actual Unix seconds
in increasing order) and fact. Use opaque aliases valid as pehq IDs. The
answer row ID also identifies its decision. Omit secrets and private text.

| fact kind | Required source |
| --- | --- |
| proposal | Exact v1 review card object, scope, validity and purpose. For a correction of an active decision include replacement with supersedes, previousDecision and changeSummary. Revision 1 starts the card. Later proposals advance by one. |
| question, clarification, defer, wait, retry | Authorized text about the current proposal. A transport retry adds no event. |
| answer | Original channel (inbox or chat), recipient and exact choice (approve or decline). Optional reason only from that person. For external inbox include reference equal to the v1 event ID. For chat use a stable submission ID as the row ID. |
| local inbox answer | Use the same answer kind with reference equal to the taken answer_ref and its exact text and time. For a direct gate verdict the independent authority must attest the displayed revision and save time. Use the SHA-256 hex digest of the original verdict file as reference. |
| execution | Answer row ID in answer and an explicit check. Omit at. The matching local queue transition supplies time and result. An execution can share the answer's second. |
| verification | Execution row ID in execution, separate evidence strings and boolean passed. |

Free text outside the two choices, an isolated question without a proposal,
withdrawal without replacement and unverifiable history need reconciliation.
Do not fabricate choices, reasons, checks or dates. Keep private launcher
output below 2 MiB and operations within ten seconds each.

### Rehearse inbox migration

Only use disposable synthetic fixtures in a fresh `PEFLEET_SANDBOX`. This
changes the **whole sandbox card directory**. Use one queue, one original
operator, a dedicated empty v1 producer and the private launchers above.
Stop all writers and viewers first. Keep the same launcher authority, store,
queue and operator throughout. Never reuse an existing ledger.
The Rust peer tested here is 8fc109626272c2aa254c0684df505ddcf5c67aed.

Run these operations after `pefleet card --external`. Keep the output private.

1. Run `init studio` then `migrate setup reader` **before** creating the
   sample cards. For one review you can instead initialize with
   `init studio --timeline reader editors` and the independent launchers
   in [Private decision timeline](#private-decision-timeline). Supply the
   attested proposal with the original occurrence time before registration.
   Setup pins the empty card directory. Use the actual synthetic
   recipient alias instead of reader throughout. Create the cards using
   ordinary pefleet commands. No old binaries or concurrent writers.
2. `migrate dry-run` lists source digests, routes and reply counts.
   Match name_hash against the SHA-256 of the filename including .json.
   Inspect the original cards, effects and pending verdicts privately.
   Stop for unknown formats, missing facts, uncertain effects or conflicting
   authorization. Use a fresh trial for archives or multiple queues.
3. Prepare a private JSON file called plan. Give it an audience string
   and a rows array with one object per source. Each object has source
   (the digest) and card (a complete v1 card, revision 1, fresh ID).
   Copy the [example card shapes](../crates/pefleet/tests/outside/inbox/pehq-v1.json).
   For question, review and wait, title, context, first evidence and risk
   must match the original title, purpose, about and unsure. Check every slot,
   outcome, recipient and reply mode independently. Only use single-intent
   fixtures. For replacement, write a fresh question explaining the remaining
   choice. Never interpret its text as program input or a verdict.
   For answered use null and verify no new decision is needed. A held
   conflict requires a replacement. Resolve pending reservations first. Original
   replies stay in private delivery records. Never resubmit them as answers.
4. `migrate preflight plan` returns a digest D. Verify the counts and
   mappings. `migrate freeze plan D` disables local card management.
   Before dispatch only, `migrate rollback D` abandons the plan without
   changing any card. Use this if freeze stopped before writing both markers.
   After dispatch **there is no rollback**, even if a receipt is lost.
5. `migrate resume plan D` registers the summaries. On interruption or
   outage restore the same installation and rerun unchanged. Never change
   the plan, advance a revision or create a local fallback. In a timeline
   trial sync replies and publish the sealed proposal via `timeline sync`
   before removal. Check the
   original peer after a refusal. A permanently rejected draft can leave
   this trial fenced. Do not remove the fence.
6. Verify each current revision, content and audience in pehq with the
   trusted launcher administrator. Check old replies and their effects
   independently. `migrate confirm D reader` records your witness and
   **deletes the original synthetic cards**, including incompatible ones.
   Repeat confirm after interruption. `migrate prepare-removal D reader`
   optionally stops after recording deletion intent. `migrate check D`
   requires all sources accounted for. Transferred plus deleted must equal
   total. Replacements are included in deleted. Check is local and cannot
   detect rollback of the peer.
7. In the original operator session use `pefleet inbox --here` or
   `pefleet inbox` with piped output for external references. In a terminal
   these commands show the queue and direct the person to the human launcher.
   Answer in pehq. Use sync, take and reconcile as above. For a migrated
   review reserve with scope approve or reject and independently check the
   work. Only with separate permission, run the normal command, for example
   `pefleet approve --from-answer pehq-TOKEN ID` with that reservation.
   Check decision_applied in wait. Do not manually complete the reservation
   for this action. Lost output requires checking the queue result first.
   For an old untaken single operator reply, `migrate take SOURCE` records
   consumption before output. `migrate inspect SOURCE` shows preserved
   operator evidence after interruption, including corrections. Reading
   grants no authority. Reconcile taken or uncertain actions before proceeding.
   A single taken goal reply without a conflict can retain its original
   operator and answer_ref. Use the ordinary --from-answer checks. For
   a transferred wait inspect SOURCE again to evaluate the condition.
   In a timeline trial supply attested human and execution rows and run
   `timeline sync` again. Independently check the peer history.

**Limits.** This trial cannot restore a legacy inbox. The peer has no
authenticated machine readback of frozen recipients, historical answer
import, withdrawal, resolved-wait operation or typed option/correction API.
A duplicate receipt cannot prove visibility. v1 cannot attest the original
channel or time. Automatic program delivery, worker and mixed reply modes,
redemption of corrections, additional revisions of migrated IDs, automatic
wait notifications and multi-card timeline publication remain outside the
trial. Do not use it for a live queue.

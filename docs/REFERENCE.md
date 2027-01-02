# Commands, settings and files

## Commands

| Command | What it does |
|---|---|
| `init` | Create an empty queue |
| `issues --project-done [--release TAG \| --landed-only] [--notify \| --approve-close ITEM]` | [Check open issues marked Done](ISSUES.md#check-open-issues-marked-done) as JSON lines. Optionally report gaps in inbox or spend one exact private approval in `project-close.json` |
| `add <id> <prompt> [options]` | Add a goal. Use optional `--purpose TEXT` for a [display summary on cards](OPERATING.md#writing-a-card). The prompt can also [come from a file](#a-text-from-a-file). With `--from URL`, it is about [an issue](ISSUES.md), which no goal was made from before. `--again` allows another one, and `--again --after-plan` one after a goal from it that [only planned the work](ISSUES.md#after-a-goal-that-only-planned). With `--pr URL` and `--branch`, it [works on that pull request](WORKTREES.md#working-on-a-pull-request-that-exists) and opens none. It is refused if the branch is not here, or not where its remote-tracking branch is |
| `issues [--candidates \| --planned \| --project-sync] [--json]` | With `--project-sync`, [preview Project status changes](ISSUES.md#mirror-progress-to-a-project) using the separate private `project-sync.json` grant. For idle Building entries, see [inspection fields](ISSUES.md#why-a-landed-change-still-says-building). With `--planned`, [preview the bound project](ISSUES.md#start-implementation-from-planned) from the private file `$PEFLEET_HOME/planned.json`. In its JSON entries, use `item` for identity. The proposed `goal` can change until added and can be empty when blocked. Otherwise show the open [issues](ISSUES.md#what-issues-shows) that are accepted or were taken. With `--candidates`, also show those written and edited only by people in `PEFLEET_TRACKER_PEOPLE` |
| `issues --planned --url URL [--json]` | Match one issue against the full selection and existing goals. [Read the Planned preview](ISSUES.md#read-the-planned-preview) for completed checks, deferred checks and possible blockers in `eligibility`. [Linear preview](ISSUES.md#preview-linear-issues) uses `tracker/linear` and `PEFLEET_LINEAR_KEY_FILE` (empty by default). It cannot start work |
| `issues --planned --next URL --json` | Read a [private snapshot](ISSUES.md#continue-one-planned-issue) for one taken issue. Includes policy and goal prompts |
| `card --planned URL FILE` | Record a [finding or proposal](ISSUES.md#record-the-result-of-inspection) for one taken issue. No goal is added |
| `add --from-card NAME` | Private [mention intake](ISSUES.md#direct-slack-mentions) program exchange. One JSON request on stdin. The program must confirm a fresh checked issue after ready. No manual approval or publication through this command |
| `add --planned-next FILE --from URL --again --fits REASON` | Authorize [one more outcome](ISSUES.md#continue-one-planned-issue) from that snapshot. Requires enabled intake and a running daemon |
| `adopt <id> <prompt> [options]` | Take over work that exists already. See [Taking over existing work](WORKTREES.md#taking-over-existing-work) |
| `list` | Show all goals. If no daemon runs although there is something to do, it says so on the standard error |
| `check` | Validate `queue.json`, and print the directory with the state and what of yours [takes the place](TEAM.md#what-wins) of something of the project |
| `doctor` | Say what is missing here for a goal to run, and how to repair it. See [`check` or `doctor`?](#check-or-doctor) |
| `preview <id> [--step STEP]`, `preview --pipeline NAME [--step STEP]` | Show [the request that a worker would get](PIPELINES.md#what-a-worker-reads), and whose words each part is, for a goal or for one that would be added here with this pipeline. For a pipeline [on top of a shipped one](PIPELINES.md#on-top-of-a-shipped-pipeline), it first shows where each step comes from. Without `--step`, it is about the current step, and at a gate about the next one for a worker. `TOKEN` stands for the word that is new in each request. It is the request with which a step begins: to a worker that has the step already, `continue` sends [less](PIPELINES.md#what-a-worker-reads). Changes nothing. The exit code is `1` if there is no such request, or if it could not be built |
| `next` | Print the goals that could start or resume now, in this order and without starting them. It does not matter whether a slot is free |
| `start` | Start [the daemon](OPERATING.md#the-daemon) in the background. It runs rounds until every goal is done and merged. With Planned intake it stays up even then. See [When a goal waits for a person](OPERATING.md#when-a-goal-waits-for-a-person) |
| `run` | The same in the foreground |
| `tick` | Run a single round |
| `stop` | Stop the daemon, and wait up to 10 seconds for its end. Workers and the queue stay |
| `gates` | Print the goals waiting at a gate as JSON |
| `inbox [--here]` | Show [everything that needs you](OPERATING.md#everything-that-needs-you-in-one-place), from all your queues, with the text of its card, and answer there. Collection warnings appear above the cards without changing their counts. At a gate, `y` approves and `n` rejects. Gates that wait for somebody else are only counted. With `--here`, use only the queue of this directory or `PEFLEET_HOME` and skip discovery. If it is missing, see [how to open an existing queue](OPERATING.md#everything-that-needs-you-in-one-place) |
| `inbox --here --proposal-target GOAL` | Print the two [issue comment choices](GATES.md#suggest-a-decision-on-an-issue) for this stop and revision |
| `inbox --here --proposal GOAL COMMENT_URL --by AUTHOR_ID` | Review one suggestion by an independently selected account in a personal terminal. Confirmation checks it again |
| `clarification --pending`, `clarification --record HANDLE LABEL...` | [Assess an explanation](OPERATING.md#learning-from-explanations) locally. No answer or approval. |
| `card --guidance worker`, `card --guidance operator`, `card NAME [--revision REV] [--guidance-used STAMP] FILE` | Read `checks` and mark those applied with the returned `stamp`. Workers also get `writing` advice. The stamp also works with `card --goal`. |
| `card --goal ID [--park TOKEN [--login-page URL]] [--commit SHA] [--from TEXT] [--as-is] FILE`, `card NAME [--from TEXT] [--as-is] FILE`, `card --close NAME [--say TEXT]`, `card --close --goal ID [--say TEXT]`, `card --language` | [Write down](OPERATING.md#writing-a-card) what the person has to decide, for `inbox`, also by the worker before a gate. A worker uses `--park TOKEN` for a decision before stopping or for a card requested while parked, take it away, or say in which language it should be. `--say` tells the person what came of their answer. `--login-page` checks a [local HTTP page](OPERATING.md#checking-a-local-login-page). `--as-is` stores a card without [the checker](OPERATING.md#a-checker-for-the-text-of-cards) |
| `card --goal ID --no-pr TOKEN --commit SHA FILE` | A worker can [propose finishing without a PR](GATES.md#finishing-without-a-pull-request). Only a person can confirm it in `inbox`. |
| `card --goal ID --nothing-open` | Say that no person has to decide anything, so that the goal goes past the [gate for questions](GATES.md#gates-for-questions) after its step. For the worker of that step, or for you if the goal was parked because its worker has not said it |
| `review ID [--part NAME] [--base REF] [--again] [--wait]`, `review ID --end [--part NAME]` | [Open a goal at a gate](GATES.md#reviewing-in-a-tool-of-your-own), or [the change of a parked one](GATES.md#a-parked-goal), in your review tool and print its address, or end its reviews. With a background tool, `--wait` warns on standard error if the branch moves. Refused for a worker, and without `PEFLEET_REVIEW_TOOL` |
| `card --ask ID`, `card --ask --all` | Have the worker of a parked goal or one at a gate [write the card](OPERATING.md#asking-the-worker-for-a-card) that is missing there, or those of all such goals |
| `card --goal ID --answer FILE` | For the worker that was [asked something](GATES.md#asking-the-worker-something): hand in the answer. `-` reads it from standard input |
| `card --take NAME [--again]`, `card --take --goal ID [--again]` | Print [the answer of the person](OPERATING.md#reading-an-answer) as JSON, once |
| `card NAME --to PROGRAM [--with ID] [--from TEXT] FILE`, `card --take NAME --to PROGRAM`, `card --state NAME` | For [a program that asks](EXTENSIONS.md#asking-a-person) and reads the answer itself: ask, read the answer as often as it wants, and print whether there is one, without using it up. For [selected changes](OPERATING.md#comments-on-your-pull-requests) the answer includes `selection_v1` for the program to check |
| `state [--span 3h] [--work] [--all] [--stream]` | Print [public JSON](REPORTS.md#the-whole-queue-for-other-programs) for this queue or, with `--all`, for [several queues](REPORTS.md#several-queues). Use `--stream` for [live updates](REPORTS.md#live-state-updates). |
| `times [id] [--tokens] [--json]` | Show how long goals have spent working and waiting, for each step with an ID. See [Where the time goes](REPORTS.md#where-the-time-goes). With `--tokens`, show what they have used. See [Tokens](REPORTS.md#tokens) |
| `recap --since TIME [--until TIME]` | Show what needs you now and [what changed](REPORTS.md#returning-to-a-queue) in this queue. Give a span such as `8h` or a local time such as `"2026-12-13 20:28"`. The period ends now by default |
| `retro [--follow]` | Show private suggestions for repeated trouble after completion or removal. With `--follow`, watch for new endings until interrupted. See [Reviewing finished work](REPORTS.md#reviewing-finished-work) |
| `insights [--since TIME] [--until TIME] [--compare-since TIME [--compare-until TIME]] [--json]` | Show what goals under way waited for in a period, who had it, how long decisions waited for you, how often goals stopped for each reason, and what may be worth a change. See [Finding the bottleneck](REPORTS.md#finding-the-bottleneck). With `--compare-since`, show its numbers beside those of an earlier period. See [Comparing two periods](REPORTS.md#comparing-two-periods) |
| `monitor on`, `monitor off`, `monitor status` | [Ask the daemon to report a missing queue listener](OPERATING.md#when-you-expect-continuous-monitoring), cancel the request or show its state. Status shows the client, running daemon reader and any compatibility warning. If a new batch needs unsupported or unverified conditions, follow and watch exit with an error before publishing it. [Recovery and reply counts](OPERATING.md#catching-up-in-codex). Initial operator attachment enables reporting. Explicit off persists |
| `monitor attach STATE [GENERATION yes\|no]` | [Original operator setup](OPERATING.md#chat-and-inbox). Use the canonical queue directory. Only pass a generation and decision for the one-time migration question |
| `inbox --here --external`, `card --external status` | Show [external references](OPERATING.md#private-external-cards) and collection status for the bound operator |
| `card --external init PRODUCER`, `card --external register FILE [--goal ID]`, `card --external drain` | Bind one private producer, submit a v1 card or stop new submissions |
| `card --external init PRODUCER --timeline RECIPIENT AUDIENCE`, `card --external timeline bind FILE --goal ID`, `card --external timeline sync`, `card --external timeline status` | [Synthetic review trial](OPERATING.md#private-decision-timeline). A watched local decision adds its source fingerprint, time, action and state under card_applications_v1 in queue.json. |
| `card --external sync`, `card --external take ID REV [--again]`, `card --external reconcile ID REV FILE` | Collect one page, read one external answer or coordinate a response without approving work |
| `card --reconcile [--goal] NAME FILE` | [Compare answers](OPERATING.md#chat-and-inbox) in the original conversation. Read JSON from FILE or standard input with `-`. No approval or execution |
| `wait --follow --json [--timeout-min N]` | [Subscribe to queue events](OPERATING.md#collecting-batches) with monitoring on. With a limit, return one pending batch or timeout. A bounded call can replay an outstanding batch even after monitoring stops |
| `monitor status --json STATE` | [Check local access from the original host](OPERATING.md#checking-idle-delivery). Supply the absolute canonical queue directory. Reports listener and delivery evidence without collecting work. Only the owning host can verify the recipient |
| `monitor watch` | With monitoring on, [send short notices to the operator](OPERATING.md#resuming-in-the-same-conversation) on the exclusive follow subscription. Each line is `pefleet batch ID`. [Continuing hints in Codex CLI](OPERATING.md#continuing-hints-in-codex-cli) need separate consent, with both limits for a finite trial |
| `monitor watch --bound STATE --if-on EPOCH --max-attempts N --minutes M [--client]` | [Bind one local conversation](OPERATING.md#bounded-collection-in-the-original-conversation) for 1–100 wake attempts and 1–1440 minutes. Only the owning adapter uses --client |
| `monitor watch --bound STATE --if-on EPOCH --continuous [--client \| --hint \| --shared-hint \| --events]` | [Ongoing monitoring](OPERATING.md#ongoing-monitoring) with explicit consent to automatic starts for this queue and conversation. The CLI helper uses --hint for exclusive input or --shared-hint alongside chat. Only the owning client selects --client or --events |
| `monitor recover RUN GENERATION ACTION` | Record pre-send loss (transient), suspend automatic wake (suspend), allow foreground collection (reconcile), or authorize restart after repair (resume). The continuous hint adapter uses auto-STAGE for recovery and failed-STAGE for a failed restart. Both return the next retry time or null. Stages are reader, connect, status, ready, scan, reserve, submit and receipt |
| `monitor watch --continue RUN GENERATION --if-on EPOCH` | Replace a lost listener once per generation without extending permission |
| `monitor inspect` | Private JSON for the original owner with run, generation, live listener, notice, pending batch, limits, gap and dispositions. `overdue` checks the continuous run's original receipt deadline, including time waiting to submit. Continuous hints report attempts, last stage, hint_due, hint_held and collectible. A due reminder still needs a fresh answer and host check. Access is no proof of reading. During a bound watch ordinary ack is refused. Revoke and check listener absence before foreground recovery |
| `monitor collect RUN NOTICE` | Return JSON with the immutable batch and events, count, read token, later work and unresolved card references |
| `monitor finish RUN NOTICE TOKEN OUTCOME...` | Confirm that read with one disposition per event in order, each pending, handled or obsolete. Takes no answer and grants no permission |
| `monitor revoke RUN` | Stop that grant, preserving monitoring and pending work |
| `monitor dispatch RUN NOTICE ACTION [TURN]` | Adapter only. Reserve a submission (reserve), record CLI submission (submitted or unknown), reserve and check a single continuous hint reminder (retry then verify), record a returned turn (accepted TURN), bind an existing working turn (active TURN), confirm continuous client completion (complete TURN), or freeze an uncertain send (uncertain) |
| `monitor pending ID` | While monitoring is on, print the matching offer as JSON with `batch` and `events`. Requires the ID from the notice and refuses stale IDs. Reads without moving the cursor or starting a listener |
| `monitor binding STATE` | While on, require the canonical absolute STATE directory and return JSON with the queue directory in `state` and a 32-digit hexadecimal `epoch` for this monitoring request. Creates the private `monitor-binding.json` on first use. The epoch expires on off and identifies no person |
| `monitor ack ID [--if-on EPOCH]` | Confirm that the operator collected this batch. Leaves answers and goals untouched. With `--if-on`, require the uninterrupted request from [the original host](OPERATING.md#connecting-a-local-codex-client). Plain ack still works for deliberate manual recovery while off |
| `wait [--json] [--timeout-min N]` | End as soon as something needs attention, and print what is new since the last call. See [Letting an agent look after the queue](OPERATING.md#letting-an-agent-look-after-the-queue) |
| `wait --card NAME [--card NAME]... [--timeout-min N]` | End as soon as the person [has answered](OPERATING.md#reading-an-answer) one of these cards. Needs no queue |
| `allow [VERSION]` | Show what the project brings for pefleet, or what is new in it, and use it if you agree. With the full version that was shown, it does not ask. See [Sharing with a team](TEAM.md#sharing-with-a-team) |
| `approve <id> [--tell TEXT] [--without-review \| --whole-issue]` | Approve a gate. Use `--whole-issue` only for the [final review of the entire linked issue](ISSUES.md#mirror-progress-to-a-project). Refused during an errand, and at a gate that [needs a review](GATES.md#gates-that-need-a-review) as long as there is none, unless you use `--without-review`. The worker gets the text [with its next step](GATES.md#approving-and-rejecting). It can [come from a file](#a-text-from-a-file), and is kept until a worker has it |
| `ask-person <id>... \| --all` | From now on, no gate of these goals [opens by itself](GATES.md#gates-that-open-by-themselves). There is no way back |
| `opened [--since 12h\|2d\|"YYYY-MM-DD HH:MM"] [--json]` | Show [which gates opened](GATES.md#what-has-opened) without a person, the newest last |
| `tell <id> <text> [--to STEP]` | [Add instructions](OPERATING.md#adding-instructions) to a running worker and its notes. For a done goal, `--to STEP` is required and reopens it with the text as feedback. Use `main` for a goal without steps. The text can [come from a file](#a-text-from-a-file) |
| `reject <id> <feedback> [--to STEP]` | Send a goal at a gate, or a parked one, back to a work step, and cancel its errand. The feedback can [come from a file](#a-text-from-a-file), and `-` reads it from standard input |
| `ask <id> <question>`, `ask <id>` | [Ask the worker](GATES.md#asking-the-worker-something) of a goal at a gate something. It answers and changes nothing, and the goal stays at its gate. The question can [come from a file](#a-text-from-a-file). Without a question, show what was asked and answered at this gate |
| `continue --prepare-login REF <id>` | Ask the worker to [prepare the local page again](OPERATING.md#checking-a-local-login-page) using the reference shown in inbox. Takes no other instructions |
| `continue <id> [text]` | Resume a parked goal, or let one that waits for the end of a [usage limit](OPERATING.md#when-the-agents-have-reached-their-usage-limit) try again now. The text can [come from a file](#a-text-from-a-file), and is kept until a worker has it |
| `back-to-gate <id> --idle TOKEN` | After [a permission review timeout](TROUBLESHOOTING.md#when-automatic-permission-review-times-out), confirm that the request cannot still write and return to the preceding gate |
| `accept <id>` | Accept a parked goal that now meets its conditions |
| `pause <id>... [--off]` | Pause goals at their gates, or end the pause: no watcher runs for them and no errand is sent meanwhile. Approving, rejecting and `rm` work as before. Only for a person to decide. See [Pausing a goal at its gate](OPERATING.md#pausing-a-goal-at-its-gate) |
| `urgent <id> [--off]` | Put a goal first, also if no slot is free, or no longer. Only for a person to decide. See [Putting a goal first](CONCEPTS.md#putting-a-goal-first) |
| `focus [THEME,THEME... \| --off]` | Let the goals of these themes go first, in this order, or of none. The list takes the place of the old one. Without it, show what is in focus, and the other themes. Only for a person to decide. See [Themes and the focus](CONCEPTS.md#themes-and-the-focus) |
| `change <id> [options]` | Change what a goal waits for, its prompt, its theme, its steps or its place in the queue. See [Changing a goal in the queue](OPERATING.md#changing-a-goal-in-the-queue) |
| `done <id>` | Mark a goal as done, whatever its state. Cancels an errand and a check |
| `reset <id>` | Set a goal back to pending at its first step. Cancels an errand and a check |
| `rm <id> [--keep]` | Remove a goal that is not running and has no errand, whose check has ended, and that no other goal [names in `after`](OPERATING.md#changing-a-goal-in-the-queue). Its directory under `goals/` is deleted, the place of its worker is closed, and its worktree is removed if [nothing is only there](WORKTREES.md#removing-a-goal). The branch stays. `--keep` leaves the worker and the worktree as they are. Also deletes the directory of a goal that has left the queue |
| `clean [id...]` | Remove the worktrees of finished goals, merged or not |
| `tidy` | [Clean up](WORKTREES.md#cleaning-up) after all goals that are merged or cleaned, as each round does, and print why the others stay. The exit code is `1` if one could not be cleaned up |
| `orchestrate [words...]` | Start or resume the session in which you [talk to an agent about the queue](OPERATING.md#talking-to-an-agent-about-the-queue). Claude Code gets all words. For [Codex CLI](OPERATING.md#talking-to-codex-cli) use `[resume UUID] [--model MODEL] [--] [QUESTION]` |
| `extension new NAME [--watch] [--python]` | Create a [check](EXTENSIONS.md#your-first-check) in `$PEFLEET_HOME/extensions/` that works at once, for you to change. With `--watch` a [watcher](EXTENSIONS.md#a-watcher), and with `--python` in Python instead of bash. It never overwrites a file |
| `extension run NAME\|./FILE [options]` | [Try a check or a watcher](EXTENSIONS.md#trying-one) and say what pefleet would do with its answer. `--watch` takes it for a watcher, `--goal ID` tries it on a goal, `--base REF` compares with another commit (not with `--goal`), and `--for-real` lets it change what it says it changes |
| `help` | Show the usage |
| `--version` | Print the version |

`approve`, `accept`, `done`, `reset` and `rm` take one ID and nothing else, except for the options of `approve` and `rm` and the answer reference below. With more words, as in `pefleet approve search but rename it first`, they change nothing, and for a goal at a gate or a parked one, they say what to use instead. `ask-person`, `pause` and `clean` take several IDs.

When acting on a [taken goal reply](OPERATING.md#reading-an-answer), use `pefleet approve --from-answer REF ID` or put the same optional pair before the ID of `reject`, `continue` or `accept`. Copy REF from `answer_ref`. It identifies the source for [timing](REPORTS.md#how-long-decisions-wait) and grants no permission. If the reply, stop or work changed, recheck it before acting. Never drop the reference to bypass a refusal. Commands without it keep their usual behavior.

A command refuses a word too many or an option that it does not know before it does anything, shows its usage or the right command, and ends with 1. So `pefleet stop search` does not stop the daemon, but says how to end a single goal. An empty word after an ID does not count. `orchestrate` passes all its words on when the agent is Claude Code.

Options of `add`:

| Option | Meaning |
|---|---|
| `--prompt-file FILE` | Read the prompt from a file, in place of `<prompt>`. See [A text from a file](#a-text-from-a-file) |
| `--after a,b@STEP` | Dependencies, separated by commas. Repeatable |
| `--resources r,s` | Resources, separated by commas. Repeatable |
| `--steps-file JSON` | File with the steps |
| `--pipeline NAME` | Take the steps from `pipelines/NAME.json` in `$PEFLEET_HOME`, from the [project](TEAM.md#sharing-with-a-team), or from those that come with pefleet. Same format as `--steps-file`, or one of yours [on top of a shipped pipeline](PIPELINES.md#on-top-of-a-shipped-pipeline). The steps are copied, so later edits do not affect the goal until you use [`change --pipeline`](OPERATING.md#other-steps) |
| `--artifact PATH` | A file that must exist at the end. Repeatable |
| `--timeout-min N` | Timeout in minutes |
| `--cwd DIR` | Working directory. Defaults to the top of the main checkout. A relative path starts where you are. In another worktree, it stands for the same directory in the main checkout, unless `PEFLEET_WORKTREE=0`. If no goal in the queue and not the queue itself is in that repository, `add` warns that its agent may ask whether to trust the folder |
| `--base REF` | Starting point of the branch |
| `--branch NAME` | Branch of the goal. Defaults to `pefleet/<goal ID>`. If the branch exists, the goal continues from it. Two unfinished goals cannot use the same branch, and the worktree of a finished goal has to be removed with `clean` first |
| `--agent-kind KIND` | The agent of this goal, such as `codex`. Defaults to `PEFLEET_AGENT_KIND`. `add` refuses one that the terminal cannot run. See [Agents](TERMINALS.md#agents) |
| `--agent-args ARGS` | Extra arguments for the agent of this goal, such as `--model opus`. They follow `PEFLEET_AGENT_ARGS` if the goal has the agent of that setting |
| `--copy PATH` | Untracked file or directory to copy. Repeatable |
| `--setup CMD` | Setup command. An empty string turns setup off |
| `--backend herdr\|rex\|tmux\|orca` | Terminal for this goal |
| `--ask-person` | No gate of this goal [opens by itself](GATES.md#gates-that-open-by-themselves) |
| `--theme NAME` | What the goal is about. Goals of a theme in focus go first. See [Themes and the focus](CONCEPTS.md#themes-and-the-focus) |
| `--first`, `--ahead-of ID` | Put it ahead of all others, or of this one. See [Changing a goal in the queue](OPERATING.md#changing-a-goal-in-the-queue) |
| `--fits REASON` | Why the goal fits the [policy for new goals](OPERATING.md#a-policy-for-new-goals). Needed if `$PEFLEET_HOME/policy.md` exists, and kept in any case. `adopt` has it too |

The values of a repeatable option add up: `--after a --after b` is the same as `--after a,b`. Any other option that is given twice is refused, also by `adopt` and `reject`.

### A text from a file

A long text is easier to pass in a file, because the shell then changes nothing in it, and an agent need not put all of it into a command:

```bash
pefleet add search --prompt-file brief.md --pipeline full-pr

# From standard input
git show HEAD:notes/import.md | pefleet add fix-import --prompt-file -
```

| Command | `--prompt-file FILE` takes the place of |
|---|---|
| `add`, `adopt` | `<prompt>` |
| `change` | `--prompt TEXT` |
| `reject` | `<feedback>` |
| `tell` | `<text>` |
| `continue` | `[text]` |
| `approve` | `--tell TEXT`, `--without-review` |

- A relative path starts in the directory where you call pefleet. pefleet reads the file once, so you can change or delete it afterwards. This is not the `prompt_file` of a [step](PIPELINES.md#steps-and-gates), which is read when the step begins.
- The text has to be in UTF-8. If the file is missing, empty or not text, the command says so and changes nothing. Empty lines at the end do not count.
- A text can have at most 100,000 bytes, also one in the command. [The whole request](TROUBLESHOOTING.md#a-request-that-is-too-long) has a limit too.
- A text in the command has to be one argument, so put it in quotes. `pefleet continue search go on` is refused, and the answer has the right command.
- A prompt that only begins with these words, such as `"--prompt-file is slow"`, is still a prompt. A text that is nothing but an option, such as `--force` or `-h`, is refused. `-` alone is none: only `reject` takes it for standard input.
- pefleet 0.8.0 and older do not have this option. There, `add` refuses it, but `continue` sends the word `--prompt-file` to the worker.

### `check` or `doctor`?

| | `check` | `doctor` |
|---|---|---|
| The question | Is the queue valid, do the files and terminals it names exist, and are its checks executable? It also gives a hint for a line in `pefleet.conf` that [lacks quotes](#settings), and for keys in the steps of a goal that pefleet does not know. And it names your [notes for the agent](OPERATING.md#notes-for-the-agent-that-looks-after-the-queue), if there are any | Can a goal run here and now? |
| It looks at | `queue.json`, pipelines, prompts, checks, watchers and `pefleet.conf` | All of that, and the terminal, the agent, git, the starting point and target branch of each goal, the programs that its checks need, and the daemon |
| Use it | After an edit, also in a script or on a machine without a terminal for workers | Before the first `start`, where you will start it |

`doctor` also [points out repeated worker instructions](PIPELINES.md#what-a-worker-reads) in available pipelines and the saved steps of unfinished goals, even between updates. This advice has no effect on the exit code.

`doctor` changes nothing and starts no agent and no server. It ends with 1 if something would stop a goal, and with 0 otherwise.

- What stops every goal comes first, then what stops only some, with their IDs. A program that only a pipeline in `$PEFLEET_HOME/pipelines/` needs is mentioned if it is missing. A pipeline there that is [on top of a shipped one](PIPELINES.md#on-top-of-a-shipped-pipeline) is shown with where each step comes from, or with why it does not fit its base any more. One that nothing here needs is never mentioned.
- It looks at what the unfinished goals use. Without any, it looks at what the first one would get from the settings.
- It asks Claude Code whether you are logged in, with `claude auth status`, in each directory that goals start from. An API key, a token, an `apiKeyHelper` and another provider such as Bedrock count as a login. Whether the key is valid, nobody asks. Claude Code may renew its login on this occasion, and create its own configuration file if there is none.
- It cannot tell about the login, and says so, if Claude Code is older than 2.1.325 or gives another answer. The same goes if Claude Code knows of no login, but a key may come from where `claude auth status` does not look: the `env` of a project's `.claude/settings.json`, or `--settings` in the arguments of the agent.
- It cannot know whether the agent trusts the directory and has enough permissions. It says where to look.
- The terminal starts the agent, and may find another installation than `doctor` does. Compare the path in the output if you have several. It may also have another environment, so a login that is only a variable there or here can be missed or mistaken.
- It says if its `PATH` has another pefleet, with the version, or none. Requests then tell workers to call this one [by its path](OPERATING.md#writing-a-card), so this stops no goal. Commands that you type still reach the first one in your `PATH`.
- It calls `gh auth status` if a goal or a pipeline of your own needs the GitHub CLI. That asks GitHub, and it fails if the account in use has trouble on any host.
- It says if the program for notifications is missing. Whether one that is there can show them, it cannot know: `notify-send` fails without a desktop. This stops no goal.
- It says if git does not ignore the queue or the log, with the line for `.gitignore`. `init` says this too. Other files of the directory can be in git on purpose, so it says nothing about those.
- If a setting is invalid, it prints only that, like every other command. Repair it first.

## queue.json

To change what a goal waits for, its prompt, its theme, its steps or its place, use [`change`](OPERATING.md#changing-a-goal-in-the-queue). For anything else, you can edit `.pefleet/queue.json` directly. Stop the daemon first, so that your editor does not overwrite its changes, and run `pefleet check` afterwards. [examples/queue.sample.json](../examples/queue.sample.json) shows a complete queue.

**The form of this file belongs to the version that you use,** and [can change with any other](STABILITY.md#never). Programs should read [`state`](REPORTS.md#the-whole-queue-for-other-programs) or [`gates`](GATES.md#gate-verdicts-from-other-tools) instead.

| Key | Meaning |
|---|---|
| `id` | Up to 29 lowercase letters, digits and hyphens, starting with a letter |
| `purpose` | Optional display summary for inbox. New goal cards keep a copy. |
| `prompt` | The request. In a goal with steps, it comes before the request of each step |
| `cwd` | Working directory. The worktree is made from the repository it is in |
| `after` | Array of dependencies: `"<id>"` or `"<id>@<step>"` |
| `resources` | Array of resource names |
| `base` | Ref the branch starts from |
| `requires_worktree` | A Planned continuation sets this to true. Launch stops if worktrees have since been disabled |
| `branch` | Branch of the goal. Without it, pefleet records the default name here at launch |
| `pull_request` | The address of the pull request that the goal [works on](WORKTREES.md#working-on-a-pull-request-that-exists), from `add --pr`. It needs `branch`, the branch of that pull request. Absent if the goal opens its own |
| `agent_kind` | The agent of this goal. Defaults to `PEFLEET_AGENT_KIND` and is fixed at launch |
| `agent_args` | Extra arguments for the agent of this goal, separated by spaces |
| `theme` | The [theme](CONCEPTS.md#themes-and-the-focus) of the goal. Absent if it has none |
| `timeout_min` | Timeout in minutes. Defaults to `PEFLEET_TIMEOUT_MIN` |
| `done_when.artifacts` | Array of files that must exist, relative to the directory the worker starts in. Ignored if the goal has steps |
| `copy` | Array of untracked paths to copy, relative to the top of the repository |
| `setup` | Setup command. Replaces `PEFLEET_WORKTREE_SETUP`. An empty string turns setup off |
| `backend` | `herdr`, `rex`, `tmux` or `orca`. Defaults to `PEFLEET_BACKEND` and is fixed at launch |
| `steps` | Array of [steps](PIPELINES.md#steps-and-gates). Without it, the goal is a single step |
| `status` | See [Goal status](CONCEPTS.md#goal-status) |

pefleet adds keys of its own while it works. These are the ones worth knowing when you look into a goal:

| Keys | Meaning |
|---|---|
| `worktree`, `repo`, `workdir` | The worktree, the main checkout, and the directory the worker started in |
| `base_commit`, `base_ref` | The starting point and where it came from |
| `rejected_bases` | The goals that were [rejected after this one had started from their work](CONCEPTS.md#when-the-other-goal-is-rejected), with the commit of that work, and when |
| `other_branches` | The branches beside its own on which a step or an errand with `any_branch` has ended. If the worktree is on one of them when the goal goes back to a step before that, it is [switched back](WORKTREES.md#a-goal-that-goes-back) |
| `target` | The branch the work is meant for, settled when the worktree is created. Empty if there is none |
| `adopted` | When the goal was taken over, the worktree and the agent that came with it, until pefleet makes a new worktree or starts a new worker, and the `--note` for the person at its gate |
| `copied`, `copy_skipped` | Untracked paths that were copied, and those that were not, with the reason. Each has at most 100 paths that a pattern has named |
| `setup_run` | The last setup: command, where it was set, result, exit code, duration, log. `left` has the new files that it has left although git does not ignore them, each with a mark that changes with the file. [They do not keep the worktree](WORKTREES.md#running-a-setup-command) |
| `workspace`, `pane`, `agent` | Handles of the worker in its terminal |
| `step`, `reached` | Position of the current step (from 0), and the commit at which later steps were reached. `done` removes steps that the goal did not get back to after a rejection |
| `turned_down` | Where the branch was when the goal was last rejected or reset, or, if git did not say, the commit of its last arrival at a step. A merge of that commit [opens no gate](OPERATING.md#gates-that-open-after-the-merge) |
| `released` | `true` at a gate with `hold` where the goal does not have its resources |
| `paused` | Whether a person has [paused](OPERATING.md#pausing-a-goal-at-its-gate) the goal at its gate: `at`, the `gate_since` of the stop, `ended_at` once the pause has ended, and `released` if it gave up resources. It counts only for that stop |
| `urgent_at` | When a person marked the goal as [urgent](CONCEPTS.md#putting-a-goal-first). Absent if it is not |
| `from` | The [issue](ISSUES.md) that the goal was made from: its `item`, a name that never changes, and its `url` |
| `fits` | Why the goal fits the [policy for new goals](OPERATING.md#a-policy-for-new-goals), as `add` or `adopt` got it with `--fits` |
| `passed` | How often you have put another goal [ahead of this one](OPERATING.md#changing-a-goal-in-the-queue). Absent once it has started |
| `attempts`, `warnings` | How often each step was started, and checks that failed with `on_fail: warn` |
| `check_run`, `check_moves` | The check that waits or runs, or that has not ended yet although nobody needs its answer (`cancelled`). How often the work changed while it was checked. `nothing_open` names the [gate for questions](GATES.md#gates-for-questions) that the goal goes past after the checks, unless its worker asks something meanwhile |
| `times` | How long the goal has spent where. See [Where the time goes](REPORTS.md#where-the-time-goes) |
| `usage` | The requests that the worker was given, with their steps, and what was used for them once the goal is done. See [Tokens](REPORTS.md#tokens) |
| `errand`, `errands` | The errand the worker is on, and all errands with their keys and results. `launched_at` is there if the errand needed a new worker, and `null` while that starts. `new_worker` marks such an errand in `errands`. `kind` is `card` if it is for [the card](OPERATING.md#asking-the-worker-for-a-card) or `question` if it is for [an answer](GATES.md#asking-the-worker-something), which `text` asks for, and `commit` is where the branch was then. For a parked goal, `step_token` keeps the original request separate from the card errand |
| `card_wish`, `card_failed` | That somebody has asked for the card of this gate or parked goal (`at`), since when the worker cannot be asked (`tried_at`), and whether one about older work is to be written again (`again`). Or when and why there is none, with the `commit` at which the errand began until pefleet has compared the branch with it. Both go when the goal leaves this stop |
| `question_wish`, `question_failed` | The question that somebody has asked the worker at this gate (`text`, `at`), and since when the worker cannot be asked (`tried_at`). Or when and why there is no answer to it, with the `commit` as above. Both go when the goal leaves the gate. The answers are not in the queue, but beside the cards |
| `failed_start` | Why the worker could not start, if that [may pass](TROUBLESHOOTING.md#an-agent-that-does-not-start), and when the other attempt is due (`again_at`). Without `again_at`, that attempt has begun. It goes when the worker is there or the goal is parked |
| `usage_limit` | The [usage limit](OPERATING.md#when-the-agents-have-reached-their-usage-limit) that the worker has met with the request in `token`: since when the goal waits (`since`), the time of the agent's record (`at`), the end if the agent has said one (`until`), when the worker is told to carry on (`again_at`, absent once it was told), how many tries have failed (`tries`), and `over` if another goal has shown that the limit is over. `agent` stands for the program and its arguments without naming them |
| `new_worker` | `true` from the moment an errand needs a new worker until a request has arrived there |
| `watching`, `watched_at` | What the watchers found at this stop, and when they last ran. `request` is the whole text of what an errand did not fix, and `told` what you have been notified of, with what `note` is about at the end. `its directory` is no watcher: its `note` says that the directory of the goal is gone |
| `no_pr_request`, `no_pr_decisions` | The current proposal and the history of decisions about [finishing without a PR](GATES.md#finishing-without-a-pull-request), with reasons and links. |
| `feedback`, `approvals` | Rejections and approvals, with who decided. If it was [conditions](GATES.md#gates-that-open-by-themselves) or a [follower](OPERATING.md#gates-that-open-after-the-merge), also the commit and what they said. At a gate that [needs a review](GATES.md#gates-that-need-a-review), an approval has `reviewed` or `without_review` |
| `instructions` | What you have said with `continue` or `approve --tell`, with the step that it is for. Without `delivered_at`, no worker has it yet as far as pefleet knows, and the next request for this step has it |
| `conditions` | Where the conditions of the gate are: `due`, `asking` or `person` |
| `ask_person` | `true` if no gate of the goal opens by itself |
| `look` | What a check has asked a person to look at, for which commit, and since when nobody has. It stays when the goal goes [back to its gate](PIPELINES.md#back-to-the-gate) |
| `next_move` | What the [follower](OPERATING.md#who-has-the-next-move) said last at this stop: `next`, `text`, `url` and `commit`, since when `next` is this (`since`), when it was last said (`at`), the news that you have heard of (`told`), the `gate_since` of the stop, and with `over` why the gate has not [opened by itself](OPERATING.md#gates-that-open-after-the-merge) (`held`). It goes when the goal leaves the gate |
| `park_reason`, `done_ready_at` | Why the goal was parked, and when it was found to meet its conditions after that |
| `transcript`, `nudged_at` | The transcript in use, and the time of the nudge |
| `reset_at`, `cleaned_at`, `tidied`, `kept` | When the goal was last reset, when the worktree was removed, whether a round did that because the work was merged, and why the goal could not be [cleaned up](WORKTREES.md#cleaning-up) |

Beside `goals`, there are seven more keys of pefleet:

- `version` is the form of the file, and has been `1` so far. pefleet refuses a queue with any other version, whatever the command, because it could misread it. If it says that the version is of a newer pefleet, update pefleet and leave the file alone. A daemon that still runs with the older version [notifies you once](OPERATING.md#the-daemon) and does nothing until it is [stopped and started again](INSTALL.md#updating). A queue without this key counts as version 1.
- `opened` keeps what `pefleet opened` shows of goals that were removed. Nothing ever shortens it.
- `slept` says when the machine was [asleep](TROUBLESHOOTING.md#when-the-machine-sleeps). The daemon notes a sleep when it notices it, so `to` can be later than the moment at which the machine woke up. Old entries go away once no limit needs them.
- `disk` says why no new goal starts, if [little disk space](OPERATING.md#when-little-disk-space-is-left) is left: the `path` that is on that disk, the `limit` in bytes, and since when (`since`). `told_at` is when you were last notified. It is there alone once there is enough room.
- `usage_limit` says in `told` when you were last notified of a [usage limit](OPERATING.md#when-the-agents-have-reached-their-usage-limit), and of which end, for each kind of agent. Whether a limit holds is not in there, but follows from the goals.
- `follow` says when the [follower](OPERATING.md#who-has-the-next-move) was last asked (`at`), and why it was broken the last time (`broken`), if it was.
- `focus` is an array with the [themes](CONCEPTS.md#themes-and-the-focus) whose goals go first, the most important one first. It is absent if there is none.
- `taken` has the [issues that goals were made from](ISSUES.md#an-issue-is-taken-once): for each `item` its `url`, the IDs of its `goals`, since when it is there (`at`), and the IDs of those that [only planned the work](ISSUES.md#after-a-goal-that-only-planned) and have left the queue (`plans`). The optional `reuse` counts additions that reused a recorded ID since this counter was introduced. An absent counter means zero. Nothing ever takes one out. Optional `progress` records the admission generation, automatic Project entry ID, reviewed whole scope and outcomes after removal. Automatic goals also carry `project_entry`. Missing evidence cannot establish completion.

## Where the state is

In a git repository, there is one queue: `.pefleet` in the main checkout, or the place that `git config pefleet.home` names. pefleet works as if you had started it at the top of the main checkout, and only the paths that you type start where you are.

So `pefleet list` shows the same from a subdirectory and from any worktree, and a goal means the same wherever you add it. `pefleet check` prints the directory in use. In these documents, `$PEFLEET_HOME` stands for that directory, also if you have not set the variable.

To keep the state elsewhere, say so once per repository. A relative path starts at the main checkout:

```bash
git config --local pefleet.home ../notes/pefleet
```

- Only the configuration of the repository itself counts, not the global one and not a file that it includes.
- `PEFLEET_HOME` in the environment wins over all of this. A relative path starts at the current directory then, as do the paths in the settings and the default for `--cwd`. The same goes for `./.pefleet` outside of a repository.
- A `.pefleet` with a queue in a subdirectory or in another worktree is not used, because it could be a copy. If you are in that directory or below it, pefleet mentions it. If there is no other queue, pefleet stops and says how to go on with that one.
- A bare repository has no main checkout, so set `pefleet.home` to an absolute path there, and call pefleet from one of its worktrees. The same goes for the other worktrees of a repository that was made with `--separate-git-dir`. A submodule is a repository of its own.
- If `pefleet.conf` names files of the state, such as the queue, begin their paths with `$PEFLEET_HOME`. Another relative path starts somewhere else when that variable is set, as it is for checks and setup commands that call pefleet.
- pefleet runs programs from this directory: `pefleet.conf` is a script, and checks are in `extensions/`. So it must not be part of the repository. Files for a team belong into [`.pefleet-project`](TEAM.md#sharing-with-a-team). If git tracks anything in it, or the directory itself as a link or a submodule, every command except `stop` refuses to work. The message says how to take it out of git, or how to keep your queue elsewhere. If you have read what is in the directory and want to use it, set `PEFLEET_HOME` to it. Then pefleet does not ask git.
- The directory can also become part of the repository while the daemon runs, through a pull or the landing of a goal. So the daemon asks git again in every round and before it uses your files. If git tracks anything in the directory by then, the daemon starts nothing more with these files, sends one notification and ends. The goals wait where they are. Only a request that a watcher or `continue` was just sending is given up, and you are told. `pefleet check` says what you can do. After that, look into `.pefleet`, and start the daemon with `pefleet start`. A check that was running begins again.
- While another git command changes the main checkout, the daemon waits for it, as do `tick`, `accept` and `continue` before they use your files, because git lists new files only at the end. This includes a `git commit -a` whose editor is open. If it takes longer than a minute, pefleet tells you.
- `pefleet stop` also works if the directory is part of the repository. It refuses only if git tracks `daemon.pid` or `daemon.lock`, which say what process to stop, or the directory itself as a link or a submodule. The daemon ends by itself then, at the latest in its next round.
- git does not know where every file comes from. If a pull breaks off, or you use `git reset` to leave somebody's branch, files can stay behind that git does not track, and pefleet would use them. Look into `.pefleet` then. And do not start pefleet while a pull is running, because the first look at a command's start does not wait for git.
- `orchestrator.md` in this directory has your [notes for the agent that looks after the queue](OPERATING.md#notes-for-the-agent-that-looks-after-the-queue), if you have written any.
- `policy.md` in this directory is your [policy for new goals](OPERATING.md#a-policy-for-new-goals), if you have written one. `fits.jsonl` has a line for each goal that was added or taken over with a reason why it fits: `at`, `goal`, `command` (`add` or `adopt`), whether a `policy` was in force, and the reason in `fits`. Nothing shortens it, and nothing reads it, so you can delete it at any time.
- `proposals/` in this directory has what `github/comments` has [proposed and done](OPERATING.md#comments-on-your-pull-requests), in one file for each thread. Do not change these files while a card is open. What is over is removed after 90 days.
- Checks and setup commands get `PEFLEET_HOME`. If one of them changes the main checkout and calls pefleet after that, that call does not ask git.
- Outside of a repository, pefleet cannot tell where `./.pefleet` comes from. If you have unpacked an archive that contains one, read it first.

### Trying things in a sandbox

To try pefleet, a setting or an extension without touching your queues, set `PEFLEET_SANDBOX` to an existing directory. Every command and the daemon then keep everything of pefleet's in there:

```bash
mkdir /tmp/try && cd /tmp/try
export PEFLEET_SANDBOX=$PWD
pefleet init && pefleet inbox    # SANDBOX /tmp/try: queues outside of it are not shown
```

| What | Where it is in a sandbox |
|---|---|
| The queue and the files beside it | `.pefleet` in the sandbox. git is not asked for another place. `PEFLEET_HOME` can name one, also for a second queue, but only in the sandbox. A queue that was not created in a sandbox is refused, also a copy |
| What your queues share: the [list of queues](REPORTS.md#several-queues) and the [cards](OPERATING.md#writing-a-card) | `state` |
| Notifications | lines in `notifications.log`. Only a program in `PEFLEET_NOTIFY` whose path is in the sandbox is called instead |
| Temporary files of pefleet | `tmp` |
| Transcripts of the agent | `projects`, and for Codex CLI `codex/sessions`. `PEFLEET_TRANSCRIPT_ROOT` and `PEFLEET_CODEX_HOME` can name other places, also ones outside |

- **What leads out is refused,** and the message says what it is: one of the paths in the settings, or a goal in a repository outside. So clone a repository into the sandbox to try goals with it. A queue with a goal from outside is not used at all, because cleaning up would delete a branch there. A `pefleet.conf` from outside never runs.
- **Name the terminal for the workers** with `PEFLEET_BACKEND`. Without it, `start`, `run`, `tick` and `adopt` are refused, because the terminal is the real one, also in a sandbox.
- `inbox`, `check` and `doctor` say that you are in a sandbox, and commands to copy begin with the variable. It cannot be set in `pefleet.conf`.
- **It is no protection.** It separates what pefleet itself reads and writes, and keeps its own calls of git out of a repository around the sandbox. A worker, a check or a setup command can do there what it can do everywhere. Workers do not get the variable. Their request names it in the command for [their card](OPERATING.md#writing-a-card), but a worker that calls pefleet in another way uses your real queues.
- **Take a new directory.** The variable must not be empty, and the directory cannot be one around the list of your real queues. The main checkout of a repository with a real queue does not work either: pefleet refuses that queue.
- An older pefleet ignores the variable. `pefleet help` names it if yours knows it.
- To end it, stop its daemon with `pefleet stop`, `unset PEFLEET_SANDBOX` and delete the directory.

## Settings

Set these as environment variables, or in `$PEFLEET_HOME/pefleet.conf`. That file is a bash script that pefleet runs at startup, so restart the daemon after a change.

**Put a value with spaces into quotes,** as in `PEFLEET_WORKTREE_SETUP='npm ci'`. Without them, bash runs the command `ci` each time you call pefleet, and the setting has no effect. `check` and `doctor` give a hint for such a line if it begins with the name of a setting and has nothing but plain words after it. This works for most of the settings below. They do not find every such line, for example not `export PEFLEET_WORKTREE_SETUP=npm ci`, one with `&&` or quotes in it, or one whose second word is `exec`, which ends pefleet before it can say anything. If you do want to run a command with such a variable, write `env` before the line.

For the optional [review size check](PIPELINES.md#how-much-there-is-to-review), set `PEFLEET_PR_LINES` (default 500), `PEFLEET_PR_DELETED` (default 0 percent) and `PEFLEET_PR_IGNORE` (paths to skip).

For [`changes/private-history`](EXTENSIONS.md#check-history-for-private-text), `PEFLEET_PRIVATE_HISTORY_FILE` is the absolute path to your private JSON file. It defaults to empty. The optional check requires it when run.

A plain `NAME=value` in `pefleet.conf` overrides the environment. Write `: "${NAME:=value}"` if the environment should win. `PEFLEET_HOME` and `PEFLEET_SANDBOX` can only be set in the environment. A project can bring [values for some of them](TEAM.md#settings-of-a-project), which count where you have set nothing. Relative paths start at the top of the main checkout.

| Variable | Default | Meaning |
|---|---|---|
| **General** | | |
| `PEFLEET_HOME` | `.pefleet` in the main checkout | [Where pefleet keeps its state](#where-the-state-is) |
| `PEFLEET_SANDBOX` | not set | A directory in which you [try things](#trying-things-in-a-sandbox), away from your queues |
| `PEFLEET_QUEUE` | `$PEFLEET_HOME/queue.json` | The queue |
| `PEFLEET_LOG` | `$PEFLEET_HOME/pefleet.log` | The log |
| `PEFLEET_VERDICT_DIR` | `$PEFLEET_HOME/verdicts` | Where other tools put gate verdicts |
| `PEFLEET_PROJECT` | `1` | Use what the [project brings for pefleet](TEAM.md#sharing-with-a-team), once you have allowed it. With `0`, it is ignored |
| `PEFLEET_MAX_PARALLEL` | `2` | How many goals run at the same time. Steps with `past_limit` and one [urgent](CONCEPTS.md#putting-a-goal-first) goal can begin beyond that. With `0`, no goal starts or resumes |
| `PEFLEET_MIN_FREE_GB` | `5` | With fewer GB free on a disk that goals use, [no new goal starts](OPERATING.md#when-little-disk-space-is-left). A whole number. `0` switches this off |
| `PEFLEET_MAX_ERRANDS` | `2` | How many errands are open at the same time, also those for [a card](OPERATING.md#asking-the-worker-for-a-card). With `0`, watchers still run, but no worker gets an errand |
| `PEFLEET_ERRAND_NEW_WORKER` | `0` | With `1`, an errand at a gate or a card request for a parked goal starts a [new worker](EXTENSIONS.md#if-the-worker-is-gone) if the old one is gone. Only a repair may push if an earlier step was allowed to |
| `PEFLEET_TICK_SECS` | `20` | Seconds between rounds |
| `PEFLEET_WATCH_SECS` | `300` | Seconds between two looks of the watchers at a goal. `0` means every round |
| `PEFLEET_TIMEOUT_MIN` | `60` | Default timeout in minutes |
| `PEFLEET_WAIT_HUMAN` | `1` | Keep the daemon running while goals wait for a person, also for one who merges them |
| `PEFLEET_TIDY` | `1` | [Clean up](WORKTREES.md#cleaning-up) after goals whose work is merged, as git or a [follower](OPERATING.md#gates-that-open-after-the-merge) says. This deletes worktrees with the files that git ignores, and merged branches |
| `PEFLEET_PLACES` | empty | How many goals can hold a resource at the same time, as in `suite=2 build=3`. Those that are not named have one place. Not for things that exist once, such as a port or a database. See [Several places](CONCEPTS.md#several-places) |
| `PEFLEET_PARK_HOLDS` | `1` | Parked goals keep their resources |
| `PEFLEET_EXTENSION_TIMEOUT_SECS` | `60` | Time limit of one check, watcher, condition or [checker of cards](OPERATING.md#a-checker-for-the-text-of-cards) in seconds. `0` means no limit |
| `PEFLEET_APPROVE_IF` | `1` | Let conditions [open gates](GATES.md#gates-that-open-by-themselves). With `0`, every gate waits for a person, also with `PEFLEET_FOLLOW_APPROVES=1` |
| `PEFLEET_TRACKER` | empty | The program that asks about [issues](ISSUES.md#switching-it-on), such as `tracker/github`. Empty means that there are none. The settings of that program are on the same page |
| `PEFLEET_TRACKER_PEOPLE` | empty | The IDs of the people [whose issues count](ISSUES.md#whose-text-counts), separated by blanks. Empty means nobody |
| `PEFLEET_ISSUE_CHECK` | `issue/form` | The program that says [what an issue lacks](ISSUES.md#what-an-issue-should-say) when a goal is made from it with `--from`. `0` switches it off. A project cannot set this, but can [replace the program](ISSUES.md#a-check-of-your-own) |
| `PEFLEET_FOLLOW` | empty | The program that says [who has the next move](OPERATING.md#who-has-the-next-move) at the gates, such as `follow/github`. Empty means that nobody asks. A project cannot set it |
| `PEFLEET_FOLLOW_APPROVES` | `0` | Open a gate [once the follower says that everything is merged](OPERATING.md#gates-that-open-after-the-merge). Does nothing without `PEFLEET_FOLLOW`. A project cannot set it |
| `PEFLEET_GITHUB_MERGE_REVIEWERS` | empty | Space-separated GitHub User node IDs of trusted human reviewers for [github/merge-stack](OPERATING.md#waiting-for-a-stack-to-be-ready). Empty permits nobody. A project cannot set it |
| `PEFLEET_GITHUB_MERGE_BOTS`, `PEFLEET_GITHUB_MERGE_METHOD`, `PEFLEET_GITHUB_MERGE_UNCHECKED` | empty, empty, `0` | What has to be true before a pull request [is merged](OPERATING.md#merging-what-you-have-allowed) with `github/merge`. A project cannot set them |
| `PEFLEET_GITHUB_ASK_AGAIN` | `0` | With `1`, the watcher `github/ask-again` [asks for another review](EXTENSIONS.md#asking-for-another-review) without asking you before. A project cannot set it |
| `PEFLEET_GITHUB_CI_RETRY_WORKFLOWS` | empty | Space-separated `host/owner/repo/workflow-id` entries that may [retry failed jobs once](EXTENSIONS.md#retrying-failed-jobs). Empty permits none. A project cannot set it |
| `PEFLEET_GITHUB_COMMENT_PEOPLE`, `PEFLEET_GITHUB_COMMENT_ROUNDS` | empty, `10` | Whose [comments on pull requests](OPERATING.md#comments-on-your-pull-requests) `github/comments` listens to, and how often the worker of a goal proposes something. `github/ask-again` [leaves these people out](EXTENSIONS.md#asking-for-another-review) while their comments are open. A project cannot set them |
| **Terminal and agent** | | |
| `PEFLEET_BACKEND` | `herdr` | Terminal for the workers: `herdr`, `rex`, `tmux` or `orca` |
| `PEFLEET_AGENT_KIND` | `claude` | The agent of a goal without its own. See [Agents](TERMINALS.md#agents) |
| `PEFLEET_AGENT_ARGS` | empty | Extra arguments for the agent of `PEFLEET_AGENT_KIND`, separated by spaces. A goal with another agent does not get them. For Claude Code, pefleet adds [permissions for `pefleet card` and for the file with notes](OPERATING.md#what-pefleet-allows-a-worker), and [settings without suggestions](TERMINALS.md#terminals-and-agents) unless yours have `--settings` |
| `PEFLEET_CLAUDE` | `claude` | Claude Code, as `orchestrate` calls it. Workers are started with `PEFLEET_AGENT_KIND` |
| `PEFLEET_ORCHESTRATE_KIND` | `claude` | Agent for the person running `orchestrate`. Choose `claude` or `codex` independently of workers |
| `PEFLEET_ORCHESTRATE_NAME` | empty | In Codex CLI only the tab gets this name. In Claude Code, the name of the session that `orchestrate` starts. Empty means `pefleet: ` and the directory of the project |
| `PEFLEET_CARD_LANGUAGE` | empty | The language in which agents should [write cards](OPERATING.md#writing-a-card), such as `Japanese`. Empty leaves it to the agent, which takes yours as far as it knows it. A project cannot set it |
| `PEFLEET_CARD_CHECK` | empty | The extension that looks at [the text of a card](OPERATING.md#a-checker-for-the-text-of-cards) before it is stored, such as `card/english`. None comes with pefleet. Empty means that nobody looks. A project cannot set it |
| `PEFLEET_NEEDS_REVIEW` | `0` | With `1`, only a [finished review](GATES.md#gates-that-need-a-review) opens the gates at which you look at a change. A gate can say otherwise for itself. A project cannot set it |
| `PEFLEET_INBOX_TEST` | empty | Absolute path of one administrator-approved diagnostic test outside the repository and worktree. [Run it once from inbox](OPERATING.md#yes-and-no-at-a-gate). Empty disables it |
| `PEFLEET_REVIEW_TOOL` | empty | The extension in which you [review a goal](GATES.md#reviewing-in-a-tool-of-your-own) at a gate, such as `review/crit`. Empty means that `inbox` offers none. A project cannot set it |
| `PEFLEET_NOTIFY` | empty | Program that shows a notification. Empty uses the default of the terminal |
| `PEFLEET_VERIFY_SECS` | `15` | Seconds to wait for a status change or a matching record after sending a prompt, or in tmux and Orca for a report of the agent |
| `PEFLEET_READ_LINES` | `400` | Lines of output to search for the declaration |
| `PEFLEET_REX_READY_SECS` | `60` | Rex: seconds to wait until a started agent accepts input |
| `PEFLEET_REX_ENTER_DELAY` | `1` | Rex: seconds between writing a prompt and pressing Enter |
| `PEFLEET_TMUX_SERVER` | empty | tmux: name of the server for new workers, as for `tmux -L`. Empty means a name made from `PEFLEET_HOME`. `default` is refused |
| `PEFLEET_TMUX_CONF` | empty | tmux: configuration file of that server. Empty means none |
| `PEFLEET_TMUX_READY_SECS` | `60` | tmux: seconds to wait until a started agent accepts input |
| `PEFLEET_TMUX_ENTER_DELAY` | `0.3` | tmux: seconds between pasting a prompt and pressing Enter |
| `PEFLEET_ORCA_READY_SECS` | `60` | Orca: seconds to wait until Orca knows a new worktree, and then as many until a started agent accepts input |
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
| `PEFLEET_DIALOG_SECS` | `180` | How long a worker may be [at a dialog](OPERATING.md#a-worker-at-a-dialog) before its goal is parked. `0` parks at once |
| `PEFLEET_COMMAND_WAIT` | `1` | Tell a worker that waits for a command or the model apart from a stalled one |
| `PEFLEET_STALL_COMMAND_SECS` | `1800` | Seconds of silence before waiting for a command or the model counts as a stall. `0` means no limit |
| `PEFLEET_TRANSCRIPT` | `1` | Measure silence from the transcript, and read the [tokens](REPORTS.md#tokens) from it |
| `PEFLEET_TRANSCRIPT_ROOT` | `~/.claude/projects` | Where Claude Code keeps its transcripts. With `CLAUDE_CONFIG_DIR` set, `projects` in that directory |
| `PEFLEET_CODEX_HOME` | `~/.codex` | Where Codex CLI keeps its records, in `sessions`. With `CODEX_HOME` set where pefleet runs, that directory. If you set `CODEX_HOME` only for the terminal of the workers, set this too: otherwise pefleet finds no records, so it types each request a second time and parks the goal. If the directory is not there at all, pefleet tells from the terminal whether a request has arrived |
| `PEFLEET_TRANSCRIPT_TAIL` | `200` | Lines to read from the end of a transcript |

For settings that are on or off, `1` means on and `0` means off.

### Conditions on questions and parks

Use `card --keep --goal ID --from-answer REF --say TEXT [--until VALUE]` to report a decision and leave its goal parked. Use the latest successful take's `answer_ref`. Add a missing condition later with `card --keep --goal ID --from-answer REF --until VALUE`. Repeating the same report or binding is safe. A different report or target needs a fresh decision. To ask a new question at this park use `card --goal ID --from-answer REF [--commit SHA] FILE`. After the goal moves on, `card --close --goal ID --from-answer REF --say TEXT` checks the reply before closing. See [Writing a card](OPERATING.md#writing-a-card).

Use `card --until VALUE NAME` or `card --until VALUE --goal ID` to update an unanswered wait. The optional card field `until` takes the same value. See [Writing a card](OPERATING.md#writing-a-card). The commands `list`, `inbox` and `wait` use local observations. Only the follower contacts the remote.

Use `add ID PROMPT --review-of URL` to identify the pull request being reviewed. The goal stores `review_of`. This does not select a branch. `--pr` still needs `--branch`. Goals and cards created by the commands get an opaque `wait_id` for references. Reusing a name cannot transfer its wait.

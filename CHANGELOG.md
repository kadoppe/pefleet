# Changelog

What users notice, newest version first. The version is that of the program. [What stays stable](docs/STABILITY.md) is a short list. Everything else can change with any version, and if that needs a change on your side, the section of the version begins with it. What the next version brings is in `changelog.d/`, one file per change.

## Unreleased

## 0.32.0 - 2027-01-02

### Added

- A new private trial can send a review and its authorized decision history
  to pehq. Existing inboxes and subscriptions keep their current behavior.
- Rehearse moving synthetic cards to pehq in a fresh sandbox. Preview the
  transfer, freeze local writes, confirm removal and check delivery records.
- In new `quick-trunk` and `full-trunk` goals, a worker can send a reproducible defect in the approved change back to implementation once during landing. The goal releases its resources and needs fresh checks and approval. See “Return to implementation” in `docs/PIPELINES.md` for existing queues and custom pipelines.

### Fixed

- Continuous CLI monitoring can recover in the original chat after a disconnect or uncertain hint without asking again. An unread answer can trigger one additional hint after two minutes. Check the recovery stage with `pefleet monitor inspect`.
- The add-goals filing helper now accepts gh under a Git checkout, including a Homebrew prefix. Use only trusted absolute directories on PATH.

## 0.31.0 - 2027-01-02

### Added

- `pefleet:give-feedback` can suggest a synthetic regression case for a recurring inbox or operator mistake and point to existing coverage.
- An operator can opt in to a private local pehq producer with `card --external`, collect replies across restarts and compare them with chat. Existing cards stay in the built-in inbox.

### Fixed

- In Claude Code and Codex CLI, `operate` no longer asks again in chat after a clear written answer to an ordinary yes-or-no gate in `pefleet inbox`. Declining alone requests no changes.
- `pefleet wait` reports applied inbox decisions, including those made while the operator was away. A saved reply alone leaves the gate closed.

## 0.30.0 - 2027-01-01

### Added

- Contributors can check staged instructions with the same agnix version as CI and opt into a local hk pre-commit check.

### Changed

- Workers get shorter requests. Only card writers fetch extra writing advice with `pefleet card --guidance worker`. No skill installation is required. The shared skills also have shorter instructions.

## 0.29.0 - 2027-01-01

### Added

- In local Codex CLI you can opt into ongoing hints while using ordinary chat. A new inbox answer can start a turn in the original conversation, even while you type. The operator checks submitted instructions for conflicts. Existing grants keep their limits. Use `pefleet monitor off` to stop monitoring. Idle delivery still needs verification in your conversation.

## 0.28.0 - 2027-01-01

### Added

- New queues recover inbox replies when the original operator returns. Older queues without a monitoring record ask once. Explicit stops persist.
- The operator can compare chat and inbox replies and hold conflicting answers. An owning Codex client can deliver separate tool events with paid consent. Stock Codex CLI still needs a return to the chat for reliable collection.
- `pefleet doctor` points out instructions repeated across worker rules or copied from an applicable shipped instruction. `pefleet preview` shows their sources and rule sizes without changing what the worker gets.

### Fixed

- `pefleet inbox` no longer confirms an answer when a busy machine reads an early Enter late or when Enter comes with other text.

## 0.27.1 - 2027-01-01

### Fixed

- Continuous monitoring can keep the original local Codex CLI, bound client or Claude Code Monitor listening after a gap without spending another wake on an unchanged answer. Explicit ongoing consent allows paid turns without a count or time limit. Trials keep their limits. Uncertain sends suspend for reconciliation. Verify idle delivery separately.
- Slack mentions `status` and `drafts` can read the new state when the listener replaces it during a read.
- The daemon accounts for sleep during a round before warning about uncollected queue events or starting a new grace period after collection.
- The shipped prompts and skills now distinguish a finished change from a verified user result and carry missing checks into review and follow-up.

## 0.27.0 - 2026-12-31

### What you have to do

- Update worker and operator instructions and restart older inbox readers. New
  decision cards require purpose, progress, obstacle, waits and reason. Supply
  pick for numbered options. Older saved cards remain readable.
- If you integrate the optional Codex Watch adapter, update the host callbacks and supply a separate bounded grant before arming it. See “Connecting a local Codex client” in the operating guide.

### Added

- `review/crit` shows the worker's answers under questions from the last review.
  An open thread with only the worker's answer since your comment no longer sends the goal back.
  Reply again to request more work.
- In `pefleet inbox --here`, review one proposed gate decision from a GitHub issue comment. The person chooses the author and confirms locally for the exact work. Update the daemon too so it can check these decisions.
- `pefleet inbox` and `pefleet review ID --wait` warn when a branch moves during review. After a base merge, you can finish a review of identical changes in `inbox` and approve the new commit separately.
- `pefleet add --purpose TEXT` gives goal cards a safe summary. `inbox` shows
  the available replies and distinguishes a park waiting only on a condition.
- An operator can opt into bounded collection through Claude Code Monitor or a local Codex App Server client that controls all input. The original conversation can inspect later work behind an unconfirmed batch. Stock Codex CLI alone still needs foreground recovery. Idle delivery on live hosts remains unverified.

### Changed

- Use `pefleet card --keep` to report a taken reply while its goal stays parked.
  Give the wait condition now or later. Closing that reply at the same park is refused.
  When the wait clears, the operator can check the result without asking the same question again.
- Without a card, `inbox` shows the goal's purpose or ID in place of prompt text.

## 0.26.0 - 2026-12-31

### Added

- Workers can request a local page check with `card --park TOKEN --login-page URL`. If the page stops answering, `inbox` and `list` warn you. Use the `continue --prepare-login` command in `inbox` to ask the worker to prepare it again.
- `pefleet insights` shows how often each reason stopped work and how many goals it affected, also with `--json` and `--compare-since`. Stops without a recorded reason count as `unknown`.
- In local Codex CLI you can authorize hints for successive batches in the same conversation, with time and attempt limits. Each hint can start a paid turn. Idle delivery remains unverified.
- The optional `slack/mentions` listener periodically searches through an existing authorized Slack user integration and asks in `pefleet inbox` before adding a checked issue or saving a private draft from a direct Slack mention in an allowed public channel. Search may miss requests.

### Changed

- `pefleet inbox` shows numbered references beside the evidence, before the choices and recommendation, on screen and in print. Workers and operators now learn to point to the exact check and explain what each answer changes.
- Workers and operators now get the same advice to open each `inbox` card with who does what, where and when, and the limit most likely to affect your decision.
- `pefleet issues --planned` explains why eligibility is provisional, which checks passed and what can still block admission. JSON entries add `eligibility`. Preview leaves the project issue check to the daemon.
- When you save a reply for the operator, `pefleet inbox` can point you back to the original chat in a monitored queue. A running listener alone cannot confirm collection.
- The operate skill explains gaps before leaving a continuous watch and offers bounded hints once in eligible Codex CLI conversations. Paid hints still require separate consent.
- At final review, `pefleet inbox` explains when approval leaves a linked issue in Building. After cleanup, inbox shows the last scan’s idle Building count and `pefleet issues --project-sync` shows what to check for each issue.

### Fixed

- In Herdr and Rex, pefleet also checks the Claude Code transcript for the current
  request, including `pefleet tell`. A match during verification avoids a false
  warning that would wake `pefleet wait`.
- `split/size` leaves out changes merged from the target, including a fetched target ahead of the local branch. It still counts edits made to resolve conflicts, separately for each part.
- `pefleet wait` no longer reports a gate just because the machine slept. After wake, pefleet retries a missing follower answer once while the previous answer is still fresh. If the check keeps failing or the answer expires, `wait_changed` says why.

## 0.25.0 - 2026-12-27

### Added

- In `pefleet inbox`, submitting a lone `y` in a reply now offers reviewed local landing when available. Press `L` to approve, Enter to send text or Esc to keep editing.
- With explicit consent, the operate skill can try one local Codex CLI hint for a pending batch. It can cost a turn and appear as a user message. Delivery remains unverified.
- `pefleet insights` shows how long goal replies wait for a decision and for work to start. Use `--from-answer` before the goal ID to link an operator decision to a reply from `pefleet card --take`.
- The operator can queue a release proposal after a fixed list of goals lands, with a separate decision before publication.
- `pefleet inbox` shows one warning per monitored queue when a batch is overdue or recovery is uncertain. It tells you where to check without adding a card.
- `pefleet monitor status --json STATE` checks local queue access and shows
  listener and receipt evidence. The optional Codex app-server helper can
  verify an idle delivery in the original conversation.

## 0.24.0 - 2026-12-26

### What you have to do

- Replace calls to `pefleet top` and `pefleet state --html` before upgrading. Both commands are gone. Install and call a separate viewer directly, or read JSON with `pefleet state`. Inbox and workers need no viewer.

### Added

- `pefleet tell ID TEXT` sends extra instructions to a running worker and records them in the goal's notes. For a done goal, add `--to STEP` to reopen it there with the text as feedback.
- After an upgrade the operator compares local rules, scripts and settings with new features and proposes simplifications on one card if any fit. You decide before files change.
- `pefleet doctor` points out likely copies of shipped pipelines and the steps, checks and watchers they lack.
- The operator can learn from explanations needed for inbox decisions. Later cards get writing checks in the same queue. `pefleet insights` shows the observed share and compares decisions around recorded use of a check. Update the shared skills for Codex CLI and Claude Code with pefleet.
- The optional `changes/private-history` check looks for private text in every outgoing commit, even when a later commit removes it. It reports where to look without printing the text or path.
- `pefleet state --stream` prints live JSON updates. Add `--all` for an initial queue list, independent updates and notices when queues become idle.
- The contribution guide now points to the code of conduct and first issues, and explains when to expect a reply.
- `pefleet issues --project-done` shows open Done issues, missing evidence and open children. Owners can report gaps in inbox and separately authorize closing one verified issue.
- The installation guide shows how to pin an archive with mise and explains what still stands in the way of Cargo installs, notarized Mac downloads and Homebrew core.
- In `pefleet inbox`, confirm `L` to approve a reviewed local landing or `T` to retry one administrator-configured test without opening the gate. The daemon checks the evidence again and reports the outcome in inbox.
- Local Codex app-server clients that control the original chat can integrate an opt-in monitor watch and confirm receipt only during the same monitoring request. Ordinary Codex CLI users still need to return to the chat.

### Changed

- The shipped implementation request leaves the full run to a later shipped suite when there is one. Landing asks for a fresh run if the merged files changed or the evidence is incomplete.
- When two goals change the same rule, the landing request asks the worker to check relevant local notes in the same queue and ask you if the intent remains unclear.
- In Claude Code and Codex CLI, `give-feedback` compares safe summaries of local rules and settings with shipped behavior even between updates. `operate` recommends a lasting fix for recurring trouble and explains when a temporary workaround is needed.
- Workers and the operate skill now ask card writers to keep commands, feature names and labels as displayed in every language and explain what each choice changes using the request or observed events.
- When a goal comes back after rework, `review/crit` keeps your viewed marks on unchanged files and reports how many it kept.
- The shipped `impl` prompt and `review/ran` reminder ask workers to pass on applicable limits without sharing private context or granting permissions. Reviewers are asked to consider concurrent edits, interruption and unavailable or silent dependencies where relevant.

### Fixed

- During a monitoring gap the daemon still warns once about untaken inbox replies when it cannot read `wait.json`. It leaves the file intact and says collection is unknown.
- `suite/ran` and `trunk/land` reject a Git tree ID in place of the tested commit.
- Queue listeners check that the running daemon can read a new batch with gate or card conditions before saving it. `pefleet monitor status` shows the client and running reader. Keep pending batches in place and use the same queue launcher for listening, receipts and the inbox.

## 0.23.0 - 2026-12-26

### Added

- When disk space is low, `pefleet list` and `pefleet doctor` show which done worktrees to review for cleanup and why to keep the others.
- If work turns out to need no pull request of its own, the worker can ask in `full-pr` or `quick-pr`. Confirm in `pefleet inbox` to end the goal and waive the listed remaining work, or send it back. The goal keeps the reason and links.
- Named questions and park cards can say when to ask again. Inbox counts deferred waits, list gives the reason, wait reports changes and insights separates time spent waiting for conditions.
- Adding a review can show earlier reports kept in the same queue. Use `--review-of URL` to name the pull request.
- You can let `github/ci` retry failed GitHub Actions jobs once per commit when the worker finds a cause unrelated to the change. Choose workflows with `PEFLEET_GITHUB_CI_RETRY_WORKFLOWS`. None are enabled by default.

### Fixed

- After a reply has been read, `pefleet monitor status` still counts it while the operator has work to check. `pefleet inbox` shows who should act next and why.
- When you review somebody else's pull request, `follow/github` brings the goal back to `inbox` when the author replies in a review thread, even if GitHub omits the reply from the timeline.
- `pefleet inbox` stops pending git questions when it closes or finishes printing the list. A git check for an approval also ends when the attempt times out.
- The follower leaves reviews of draft pull requests with their authors. A failed or expired check brings a hidden decision back into view.

## 0.22.0 - 2026-12-24

### Added

- Workers now write an inbox card before stopping for a human decision. `pefleet card --ask ID` and `--ask --all` can request missing cards for parked goals. `adopt --park` shows how to write one yourself.
- The optional `github/merge-stack` watcher waits for a listed person's approval and passing checks on each permitted commit, merges bottom first and reports where it stops.
- Use `split/size` with `on_fail` set to `warn` to hear when a pull request exceeds your review limit. It counts added lines separately for each part of a goal. You can exclude paths and give deleted lines a weight.
- After a merge in a stack, `github/conflicts` and `follow/github` warn you if a pull request above it still targets the merged branch or its diff has grown sharply.
- `pefleet monitor status` shows untaken card replies even before a listener offers them. With monitoring on and the daemon stopped, the inbox sends a notice when you reply to an operator. Reopen the inbox after updating.

### Changed

- Workers are asked to prepare verification first, list all known sign-ins and other manual steps in order on one card, and resume in the same windows without signing out.
- pefleet now tells workers to append findings worth keeping to the goal's `notes.md` and warns that files ignored by git disappear with the worktree.
- pefleet asks workers to run one step per shell call so long commands are less likely to hold up work at a permission prompt. Permissions stay the same.

### Fixed

- After warning that queue monitoring has stopped, the daemon now sends one more notice if unread operator replies are waiting for delivery. Return to the original conversation and check `pefleet inbox --here`.
- After automatic permission review times out before a merge starts, you can
  confirm the worker is idle with `pefleet back-to-gate` to let other tests run.
  The inbox and list show how many goals are waiting directly for resources.

## 0.21.0 - 2026-12-23

### Added

- A worked procedure and an offline example compare token reports for two small goals with one agent directing two workers.
- Save `pefleet state --html` to a local HTML file to see decisions, progress and dependencies in a browser. Run it again to refresh.
- Preview visible Linear issues in one team's workflow state with `tracker/linear` and match existing goals by issue UUID. Use `pefleet issues --planned --url URL` to check one issue. Linear admission remains blocked because edit history can be incomplete.
- Ask `pefleet:guide` in Claude Code or Codex how to make everyday work easier, for example when reviews pile up. It explains one option and helps configure it if you ask.

### Changed

- `pefleet inbox` shows how to confirm the whole linked issue at an eligible final review. A normal yes still approves only the goal.
- `pefleet issues --project-sync` points out when Building has no active goal and explains what to inspect after cleanup.

### Fixed

- The Claude Code and Codex skills now check for an inbox card before asking for a decision, even before a goal exists or after a handoff. Filing an issue and starting work get separate decisions.

## 0.20.0 - 2026-12-21

### Added

- Ask the add-goals skill what remains on a taken Planned issue and select one distinct outcome. Preview it with `pefleet issues --planned --next URL --json`. An explicit `add --planned-next` can start that work once.
- With monitoring on, one host can use `pefleet wait --follow --json` to receive queue events in batches. Confirm collection with `pefleet monitor ack ID`. Unconfirmed batches survive disconnects and block competing queue waits. The daemon warns about stalled delivery and `pefleet monitor status` shows pending work and the last receipt.
- Open a goal in `pefleet top` to see its link or branch and recent requests for fixes, errands and rejections.
- Planned intake now brings idle taken issues with uncertain coverage to the inbox, including older admissions. Restart the daemon after upgrading. Use `card --planned` to record findings, defer, decline or propose one outcome. A board move never authorizes a repeat.
- Owners can preview and enable automatic status updates on existing GitHub Project entries for linked goals. Use `pefleet issues --project-sync` to preview and `pefleet approve ID --whole-issue` to confirm whole scope at the final review. Writes are off by default.
- Review means an owner decision is pending. Finished slices leave the parent in Building. Independently approved sub-issues can reach Done through ordinary Planned intake and whole-issue review.
- `pefleet monitor watch` sends short batch notices to the conversation looking after a queue. After reconnecting, the operator can read the full batch with `pefleet monitor pending ID` using the ID from the replayed notice. The operate skill explains how to reconnect in local Claude Code and how to catch up when idle wake is unavailable.

### Changed

- A manual `add --again` refuses if another goal took the same issue while it was being checked. Inspect the new goal before deciding what remains.
- New Planned goals use readable names and show a short issue title on the first line. Existing names stay the same. Match preview and report rows by `item`. The `goal` field can be empty when no name is known.
- `trunk/land` now runs in Rust like the other shipped extensions. Its name and the checks before moving the local branch stay the same.

### Fixed

- When you ask to file an issue and implement the fix, the personal agent now follows up after clarification and checks the queue before reporting a goal. It tells you if intake is still waiting.
- When `pefleet inbox --here` finds no queue, it shows why it looked there and how to open an existing queue before suggesting `pefleet init`.

## 0.19.0 - 2026-12-20

### Added

- A queue can start implementation from Planned issues in one GitHub Project. Preview the backlog with `pefleet issues --planned` before enabling it. The daemon then stays up while idle and reports blockers in the inbox.

### Changed

- In Codex CLI and Claude Code, `give-feedback` can use inbox questions and replies to spot unclear decisions. It counts repeated questions about one decision only once.
- In Codex CLI and Claude Code, asking `add-goals` to file one routine bug or improvement in a clear public GitHub repository now suffices without a second approval. Stricter instructions still apply. Ask for the fix too if you want work to start.
- Before adding a goal from an existing issue, the `add-goals` skill now shows what work overlaps, which decisions apply and what still needs an answer. It drafts questions locally.

### Fixed

- `pefleet inbox` no longer marks a card as `new` when you answer it or resume a gate you paused. A different question under the same name or a reply from the worker can still be `new`.
- When an open `pefleet inbox` refreshes, cards in CLOSED WITH A REPORT no longer show `new`.
- The operate skill distinguishes withdrawing a goal from pausing it or declining a change. It checks that the branch remains and verifies issue closure when you request it.

## 0.18.0 - 2026-12-20

### What you have to do

- If you review pull requests of others with the example in `examples/review-pr`, copy its `get`, `review-pr.md` and `review-pr.json` again, so that its goals name the pull request for the follower. Older copies work as before. A goal that is at its gate already names it only after a `reject`, or once you write `{"url": "..."}` into `reviewing.json` in its state yourself.

### Added

- The watcher `github/unpushed` says when the branch of a goal has commits that none of its pull requests has, with their
  number, in NOTE of `list` and in one notification, at the gate and after the goal is done. It pushes nothing and asks
  GitHub nothing. The gates of `full-pr` and `quick-pr` have it, so a goal that is done with such commits now shows up in
  `inbox` and `wait` until they are pushed or the goal is cleaned up.
- Codex CLI users can install the five pefleet skills as one plugin from GitHub. See [Skills for Codex CLI](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#skills-for-codex-cli) to switch from manual links.
- `pefleet retro` suggests fixes for repeated trouble in completed or abandoned work. Use `--follow` to watch privately for new findings.
- `pefleet inbox --here` shows only the queue of the current directory or `PEFLEET_HOME` and skips other projects' configuration.
- `pefleet issues --candidates` also shows open issues without the acceptance label when only people in `PEFLEET_TRACKER_PEOPLE` wrote and edited them. The GitHub tracker supports this search.
- You can give the add-goals skill advance consent to file routine issues for one public GitHub repository. By default it still asks about each draft.
- `pefleet monitor on` asks the daemon to warn you once when a queue with unfinished goals has had no listener for two minutes, and to tell you when a listener returns. Use `pefleet monitor status` to check and `pefleet monitor off` to cancel.
- Set `PEFLEET_ORCHESTRATE_KIND=codex` to talk to Codex CLI about the queue. Run `pefleet orchestrate resume UUID` to return to a thread. You can link the five pefleet skills into Codex. Claude Code stays the default.
- `pefleet recap --since 8h` shows what needs you now and what changed in the queue while you were away, without taking events from `wait`.
- With `github/release-receipt` you can preview and approve a comment on a public GitHub issue about the version that shipped a change. Closing a complete issue needs separate approval.
- In `pefleet inbox`, press `f` on a proposed fix to compare changes for the same pull request and revision. Select the ones you want and read their replies together before confirming.
- Set `PEFLEET_REVIEW_TOOL=review/tuicr` to review commits in your terminal and send line comments to the worker after checking the preview.
- With `PEFLEET_FOLLOW=follow/github`, a goal that reviews a pull request of somebody else, and names it in `reviewing.json` in its state, waits for the author once you have written a comment or submitted a review there since the goal came to its gate: `list` says `others`, and `inbox` hides it. When the author answers with a comment, a review, a reply in a thread or a new commit of their own, the move is yours again, you are notified, and NEXT MOVE says that the author has answered. See "Who has the next move" in docs/OPERATING.md.

### Changed

- Inbox cards now show why a decision is due and what each choice changes. Workers and queue operators are asked to distinguish observations from examples and explain the cost of waiting.
- The `land` request tells the worker to rerun tests without asking again
  when it already has permission. Limits on test runs still apply.
- `pefleet orchestrate` now asks the agent to leave implementation and tests to workers, report missing approvals and distinguish a draft from a queued or running goal, also on resume.
- `github/mergeable` no longer refuses a pull request in a stack on GitHub. It lists the open pull requests above the next one with the permissions that they would need, also as `above` with `--json`. The skill `operate` merges a stack one after the other with those permissions, after one yes of the person.
- A goal whose Claude Code stops at its question whether to trust the folder says so in `list` and `inbox`: if you trust the repository, say so once in the worker's terminal, which the reason names, and then use `continue`. It is still parked there.
- `add` warns when a goal is the first of the queue in a repository other than that of the queue, because its agent may stop at that question as it starts. The goal is added all the same.
- In `examples/review-pr`, `get` writes `reviewing.json` and prints what has been said on the pull request, also in threads of reviews. After `reject`, the agent checks its earlier findings and verdict against what the author has answered. The note of its gate says to reject the goal once the author has answered.

### Fixed

- A card of a goal that you have answered no longer stays open after the goal is done or has left the queue. It is closed with a report that says how the goal has ended, so `inbox` shows it under CLOSED WITH A REPORT for a day, with your answer. A card of a goal that is still in the queue stays as before.
- A worker of Codex CLI, in Herdr or Rex, no longer counts as one that got its request because its status changed
  while Codex was coming up. pefleet now looks for the request in the records of Codex, types it once more if Codex has
  recorded no message, and parks the goal at once with "the agent has recorded no message with the request" if it is not
  there after that, with the last lines of the screen in the log. Before, such a worker went on without its request, and
  without a transcript, until a nudge minutes later. If the home of Codex (`PEFLEET_CODEX_HOME`) is not there, as in a sandbox that does not
  name it, pefleet tells from the terminal as before.
- When you agree in writing to land a change locally, the agent looking after the queue can act after checking the work, even if the worker wrote the review card. You no longer have to say yes again in chat.
- A worker can finish a step while a shell command runs in the background even if
  the terminal still shows it as working. The transcript must confirm that the
  reply declaring completion has ended.
- `github/screenshots` no longer counts the files that a goal's branch gets by merging the branch it is meant for, such as `main` or `origin/main`. It compares from where the branch has left that branch, as the page of a pull request does, so a goal that only stays current is not asked for a screenshot. A goal on top of another one is still compared from where it started.
- `github/merge` merges a pull request that GitHub treats as part of a stack. GitHub refuses the usual merge for those, so it asks for the asynchronous merge and waits until the pull request is merged. If that takes longer than about 50 seconds, it ends with `30`, and the next call with the same permission says `0` once the pull request is merged. It still deletes no branch. This was tried only with a stand-in for GitHub.
- `pefleet wait` no longer reports `run_finished` from a previous daemon after a new one has started.

## 0.17.0 - 2026-12-18

### What you have to do

- Checks of different goals can now run at the same time. Give a check that must not run beside another one, such as a test suite that uses a fixed port, an exclusive name: `{ "run": "tests", "exclusive": "suite" }`. An older pefleet warns about the key and ignores it.
- The package for Debian and Ubuntu and the formula for Homebrew no longer bring jq, because no extension that comes with pefleet needs it any more. If you have jq only because pefleet brought it, `sudo apt autoremove` or `brew autoremove` can remove it. If extensions of your own use jq, install it yourself: `sudo apt install jq` or `brew install jq`. `pefleet doctor` says if an extension needs it and it is missing.
- If `$PEFLEET_HOME/policy.md` exists, `add` and `adopt` now refuse a goal without `--fits REASON`. Move the file away
  if it is not meant as a policy for new goals, and give `--fits` in scripts that add goals there.
- A worker of Codex CLI gets no permission from pefleet, and its sandbox lets no commit, card or note through in a worktree. Give it `--approve-for-me` in `--agent-args`, or rules of your own. "What pefleet allows a worker" in docs/OPERATING.md has the details.

### Added

- The key `exclusive` of a check in `checks` and `watch_checks`. Of the checks with the same exclusive name, only one runs at a time, whichever goal it belongs to.
- A goal can repair or continue a pull request that exists already: `pefleet add ID --branch BRANCH --pr URL` with the branch and the address of that pull request. The worker pushes to that branch and opens no other pull request. `github/pr` asks GitHub about exactly that address and parks the goal if it does not exist, is closed, comes from another branch or a fork that is no remote here, or goes into another branch than the target. The watchers, the follower and `github/merge` follow only that pull request, whatever a worker writes into `prs.json`. The work of such a goal starts at the tip of the branch, and cleaning up never deletes the branch. Checks and watchers get the address in `PEFLEET_GOAL_PULL_REQUEST`, and a follower in the key `pull_request` of each goal. See "Working on a pull request that exists" in docs/WORKTREES.md.
- `pefleet pause ID` lets a goal rest at its gate, for example while its reviewer is away: no watcher runs for it, no errand is sent, and its follower is not asked, until `pefleet pause ID --off`. Approving, rejecting and removing it work as before. At a gate with `hold`, the pause gives up the resources of the goal for other goals. `list`, `inbox`, `state`, `gates` and `wait` say that it is paused, and `card --ask --all` leaves it out. A daemon that was started before the update does not know pauses: stop it and start it again before you use one.
- `p` in `inbox` pauses the chosen gate, or ends its pause. Paused gates are counted in the top line and shown with `h`.
- `docs/EXAMPLES.md` shows two more ways of working: [goals from your issues on GitHub](https://github.com/kadoppe/pefleet/blob/main/docs/EXAMPLES.md#goals-from-your-issues), and [a team in which everybody has a queue](https://github.com/kadoppe/pefleet/blob/main/docs/EXAMPLES.md#a-team-in-which-everybody-has-a-queue) and shares rules and checks in `.pefleet-project`.
- A parked goal whose work is finished can be reviewed in your review tool, with `r` in `pefleet inbox` and with `pefleet review ID`, as at a gate. Comments send it back to the work step before, at once. After a review without comments, `y` in `inbox` accepts it as `pefleet accept` does. A parked goal that has committed nothing offers no review.
- A pipeline of your own in `$PEFLEET_HOME/pipelines/` can name a shipped pipeline as its `base` and say only what
  differs: checks and watchers added to a step, settings of a step changed, and steps inserted after others. The rest
  comes from the pefleet that is installed, so a new release reaches the goals that are added after it. `preview
  --pipeline` and `doctor` show where each step comes from, and a difference that no longer fits its base is refused
  with what is missing. Older versions of pefleet refuse such a file. See "On top of a shipped pipeline" in
  docs/PIPELINES.md.
- A policy for new goals: with `$PEFLEET_HOME/policy.md`, `add` and `adopt` print it and refuse a goal without a reason
  why it fits, given with `--fits REASON`. The goal keeps the reason in the key `fits`, which `state` and `gates` show,
  and `fits.jsonl` keeps a line for each reason. `check` says when a policy is in force.
- A goal can have its own agent: `add --agent-kind codex` (and `adopt --agent-kind`) starts Codex CLI for it in Herdr or Rex. pefleet reads the records of Codex for stalls, slow commands, usage limits, tokens and `review/ran`, and `doctor` looks at its version and login. `add` refuses Codex in tmux and Orca, with the reason. The table "Agents" in docs/TERMINALS.md says what works with each agent.
- The setting `PEFLEET_CODEX_HOME` says where Codex keeps its records. It defaults to `CODEX_HOME` or `~/.codex`.

### Changed

- A check runs beside the rounds of the daemon: while it runs, the daemon goes on with the other goals, so a slow check, such as a test suite, no longer holds up their gates, launches and errands. `pefleet tick` and `accept` still wait for the checks that they run.
- A worker that asks for a human decision while its check runs has its goal parked at once, and no longer after the check.
- The review tool `review/crit` is a program in Rust now and no longer a bash script. Its name, input, output and exit codes stay the same, and it needs no jq any more.
- The follower `follow/github` is a program in Rust now and no longer a bash script. Its name, input, output and exit codes stay the same, and it needs no jq any more.
- If GitHub describes one pull request in a form that `follow/github` does not expect, only the goals of that pull request are left out. Until now, the follower could fail as a whole, or drop the other pull requests that it had asked about together with that one.
- `github/mergeable` and `github/merge` are programs in Rust now and no longer bash scripts. Their names, settings, output and exit codes stay the same, and they need no jq any more. `github/mergeable` asks the follower as a part of itself, and no longer starts `follow/github`.
- The tracker `tracker/github` and the check `issue/form` are programs in Rust now and no longer bash scripts. Names, settings, output and exit codes are the same, and issues on GitHub need no jq any more. A copy of an old script in your `extensions/` goes on working.
- The script of `issue/form` is an [example](https://github.com/kadoppe/pefleet/blob/main/examples/extensions/issue/form) now. For other headings, copy it from there and change the list at its top, as before.
- The watcher `github/ask-again` and the helpers `github/open-comments` and `github/covers` are programs in Rust now and no longer bash scripts. Names, settings, output, exit codes and the file `ask-again.json` stay the same, so a question that waits in `pefleet inbox` goes on after the update, and nobody who was asked is asked again. They need no jq any more.
- The watcher `github/comments`, the check `github/answers` and the helper `github/proposal` are programs in Rust now and no longer bash scripts. Names, settings, output, exit codes, the keys of errands and the files in `proposals/` stay the same, so a card that waits in `pefleet inbox` and an errand that a worker has goes on after the update, and nothing is posted twice on GitHub. They need no jq any more.
- `pefleet add --from` refuses another goal from an issue if an earlier goal from it only planned the work: it reached
  its last step, a gate, without a commit of its own. One goal with a gate after the design does both. `--again
  --after-plan` adds it all the same.
- pefleet stays a beta: the first number of the version stays at 0, and no 1.0 is planned. [What stays stable](https://github.com/kadoppe/pefleet/blob/main/docs/STABILITY.md#what-you-can-rely-on) holds as before, in every version before 2.0.
- `PEFLEET_AGENT_ARGS` goes only to goals with the agent of `PEFLEET_AGENT_KIND`. Until now every goal had that agent, so nothing changes for a queue without `--agent-kind`.
- A goal that waits behind a usage limit waits only for goals with the same agent. The kind of agent is written to a goal when its worker starts, as the terminal is.
- The request of the step `impl` asks for a review by a fresh subagent, without naming the tool of Claude Code.
- With a follower, the first call of `pefleet wait`, and the call after a long gap, leave out the gates where others or their worker have the next move, as `inbox` does, and say on the standard error how many. Its event `timeout` names them apart after those that wait for a person.
- With a follower, NEEDS YOU in `pefleet top` leaves out these gates too, and counts them in a dim line, or with `+N elsewhere` in the small view. `pefleet state` has the new key `waits_elsewhere` of each goal.
- With a follower, `pefleet list` says `others` or `its worker` under WAITING-ON only where `inbox` hides the gate too. Where a watcher asks for you, or the worker has got no errand for long, it says `you`.
- With a follower, `pefleet insights` counts the time at gates where others or the worker had the next move on a line OTHERS, and in a column OTHERS of THEME, and no longer under PERSON. The line about cards without an answer says how many of them were at such gates. `insights --json` has `others_secs`, `worker_secs` and `elsewhere` in `person`, `others_secs` in each theme and `unanswered_elsewhere` in `cards`. `gate_secs` is still all of the time at gates.
- `history.jsonl` records what the follower says at gates, with a key `next` on lines at a gate, a new line `turn` when only that changes, and a key `follows` on the line `run`, after which a daemon with a follower writes what it says at each gate. An older pefleet passes over all of it.

### Fixed

- pefleet reads a record of a Claude Code transcript whose text was cut after the first half of an emoji, and no longer misses, for example, that the worker has reached its usage limit. Such a half stands for an unknown character.
- `review/crit` ends the server that crit has started for a review whichever way the review ends: also when crit is killed or cannot list the comments, when crit itself does not end after it is told to, and when the server does not end after it is told to. Before, a server could stay behind, and the next review could find its port taken. A server that ran before the review is still left alone.
- `follow/github` leaves a goal out if a field is missing in the answer of GitHub about one of its pull requests. Until now, it could take a missing field for one without a value, for example checks for none.
- `github/mergeable` says no, or asks again later, if a field is missing in the answer of GitHub, or does not have the form that GitHub promises. Until now, a missing state of the checks could count as no checks, and with `PEFLEET_GITHUB_MERGE_UNCHECKED=1` such a pull request could be merged. A missing review decision could count as no review being required.
- `tracker/github` asks again later if an answer of GitHub lacks a field or makes no sense. Until now, it could take a missing time of the last edit for none, or stop at a broken page of accepted issues and leave out the rest.
- When the agent of a new worker ends at once or cannot be started, and the goal is parked, pefleet closes the place that it has opened for that worker. `continue` no longer leaves an empty second place in the terminal, such as a Herdr workspace with the same label. A place in which the agent stopped at a dialog, or may still be coming, stays open.
- On Linux, the review with crit no longer waits in vain for its server to end when nothing has reaped that server yet, and no longer says then that the server does not end.

## 0.16.0 - 2026-12-17

### What you have to do

- Only if the `PATH` of pefleet has another pefleet than the one that you use, or none: requests now call pefleet by its path. Workers that run during the update lack the permission for that. Answer their dialog when they write a card, and use `pefleet continue` if the goal is parked.
- In the same case, if you use another agent than Claude Code, or take workers over with `adopt`: allow them `card` with the path too. `pefleet doctor` prints the path.

### Added

- `pefleet ask ID "..."`, or `?` in `pefleet inbox`, asks the worker of a goal at a gate something. It answers in one to three sentences with the reason, and adds more only if the answer would be wrong or misleading without it. It changes nothing, and the goal stays at its gate. `pefleet ask ID` and `inbox` show the answer, and `pefleet wait` has the new event `reply`. Until now, a question could only go through `reject`, and workers took it for an order. See [Asking the worker something](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#asking-the-worker-something).
- The documentation and the skill `operate` say how to [have something small changed](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#having-something-small-changed): `reject` without `--to` goes back only to the last work step before the gate.
- `pefleet doctor` says if the `PATH` has another pefleet, with its version, or none.
- A gate can say that only a finished review opens it. Set `"needs_review": true` at a gate of a pipeline, or `PEFLEET_NEEDS_REVIEW=1` for all gates at which you look at a change, also those of goals that are in the queue already. `y` in `pefleet inbox` then opens the review until you have finished one, and `pefleet approve` is refused and says what is missing. A review counts only for the commit that you have seen, and only without comments that wait. If you are in a hurry, `pefleet approve ID --without-review` goes on, and the log says so. With the setting, gates with `approve_if` do not open by themselves any more. Without the key and the setting, nothing changes. See [Gates that need a review](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#gates-that-need-a-review).
- You can open the work of a goal in your review tool from `pefleet inbox`. Set `PEFLEET_REVIEW_TOOL=review/crit` for [crit](https://crit.md), and press `r` at a gate. The address is then at the top of the entry. If you finish with comments, the goal goes back to its worker with them. If you finish without any, `inbox` asks whether you want to approve. Each part of a split goal can be opened by itself. The command `pefleet review ID` does the same without `inbox`. [Reviewing in a tool of your own](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#reviewing-in-a-tool-of-your-own) says more, also how to connect another tool.

### Changed

- The watcher `github/conflicts` is a program in Rust now and no longer a bash script. Its name, settings, requests and exit codes are the same, and it needs no jq any more. The other extensions that come with pefleet follow, one after the other. If you want one to do something else, write [one of your own that calls it](https://github.com/kadoppe/pefleet/blob/main/docs/EXTENSIONS.md#shipped-extensions-in-rust). A copy of the old script in your `extensions/` goes on working.
- pefleet has a second program for this, `extensions/pefleet-extensions`. Homebrew, the package, the archives and `cargo build --release` bring it. Only if you put an installation together by hand, you have to copy it too.
- The checks `suite/ran` and `trunk/merged`, the conditions `gate/docs` and `gate/small`, and their helpers `changes/list` and `changes/protected` are programs in Rust now and no longer bash scripts. Names, settings, output and exit codes are the same. A copy of an old script in your `extensions/` goes on working.
- The scripts of `suite/ran`, `trunk/merged` and `gate/docs` are [examples](https://github.com/kadoppe/pefleet/blob/main/docs/EXTENSIONS.md#examples-to-read) now, for people who write extensions of their own.
- The checks `split/check` and `review/ran`, and `split/parts`, which a review asks for the parts of a goal, are programs in Rust now and no longer bash scripts. Names, settings, output and exit codes are the same, and they need no jq any more. A copy of an old script in your `extensions/` goes on working.
- The watcher `github/ci` and the checks `github/pr` and `github/screenshots` are programs in Rust now and no longer bash scripts. Names, settings, output and exit codes are the same, and they need no jq any more. A goal that is under way goes on with its `prs.json`, and a copy of an old script in your `extensions/` goes on working.
- The script of `github/screenshots` is an [example](https://github.com/kadoppe/pefleet/blob/main/docs/EXTENSIONS.md#examples-to-read) now, for people who write extensions of their own.
- After an answer in `pefleet inbox`, the next entry that waits for you is chosen, so you can answer one after the other without moving. Before, the selection went along to YOU HAVE ANSWERED. `u` still takes the last answer back, also while another entry is chosen, and goes to its entry.
- The example script for crit, `examples/crit-adapter.sh`, is gone, because `review/crit` now comes with pefleet. A copy that you have made goes on working. What was `--base REF` there is now an option of `pefleet review`. There is nothing in place of `--approve`: an approval in a review tool opens no gate, and `inbox` asks you instead.
- The skill `operate` is less than half as long, so all of it is left after Claude Code has compacted a conversation. Before, an agent that had looked after a queue for hours could lose the rules about merging, cards and parked goals. These are in files next to the skill now, and it says when to read which, and to read it again after a compaction. No rule has changed. Claude Code may ask you before the agent reads one of these files. ["Skills for Claude Code"](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#skills-for-claude-code) has the line that allows it for good.
- After a long gap, `pefleet wait` no longer tells everything that has happened since the last call. If there are more than 20 events and the oldest is more than a day old, it begins with the new event `left_out`, which says how many it leaves out, since when, and where the log is. Then it tells what waits for you now, as the first call does, and what else may still matter, such as a failed errand or an error. The same goes for `wait --json`, so a program that collects events such as `done` has to call it at least once a day. See [Letting an agent look after the queue](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#letting-an-agent-look-after-the-queue).

### Fixed

- `split/check` no longer sends the worker back if git itself has failed. It ends as broken then.
- `review/ran` no longer overlooks a review, or that one has failed, if the text beside it in the transcript was cut in the middle of an emoji.
- `github/ci`, `github/pr` and `github/screenshots` ask again later if a field is missing in an answer of GitHub. Until now, `github/ci` could take that for a commit without checks.
- `github/pr` no longer tells the worker that a merge lacks commits if git failed to compare them. It ends as broken then.
- A worker now reaches the pefleet that has sent it the request. If the `PATH` has another one, or none, the request names the path. Until now, a worker could call an older one that did not understand the card, and the gate had none. Workers get [the permission](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#writing-a-card) for it from pefleet.
- If the worktree of a done goal is gone, its watchers do not run any more. Before, they ended with "it is broken", and `pefleet inbox` showed the goal as one that needs you until you removed it. Such notes from before are not shown any more either.
- If the worktree of a goal at a gate is gone, you are notified once, with the command that puts it back. Before, each watcher said that it was broken.
- `pefleet inbox` no longer says "a watcher has found something" if the watcher is broken or could not run. In `pefleet state`, `needs_person` has the new key `broken` for that.

## 0.15.0 - 2026-12-17

### What you have to do

- If you have a copy of `full-pr` or `full-trunk` in `.pefleet/pipelines/` and want its goals to stop for questions about the design, add the gate `decisions` from the shipped pipeline to it, and `done_when` in the step `design`.
- If you shut workers in, the goals of `full-pr` and `full-trunk` are parked after their design, unless the workers can run `pefleet card` and write into `~/.local/state/pefleet`. Allow that, or use a copy of the pipeline without the gate `decisions`.
- Only if you use another agent than Claude Code, have taken over a worker with `adopt`, or update while workers run: allow the agent to write `notes.md` in the directory of its goal, `$PEFLEET_HOME/goals/<goal ID>`, or answer its dialog once and use `pefleet continue` if the goal is parked. All other workers get this permission from pefleet, except with [a few unusual paths](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#what-pefleet-allows-a-worker).

### Added

- `github/ask-again` and `github/comments` work together at one gate: `github/ask-again` leaves out reviewers with comments that are still open for `github/comments`, also with `PEFLEET_GITHUB_ASK_AGAIN=1`. After a change, `github/comments` asks them itself. If it has given up on a comment, react with 👀 or resolve the thread.
- A gate with `"only_if_asked": true` stops a goal only if its worker asks you something. The worker writes a card with its questions, or says with `pefleet card --goal ID --nothing-open` that there are none. If it does neither, the goal does not go on. In `pefleet inbox`, `y` takes all recommendations, and `a` sends your answers to the worker. See [Gates for questions](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#gates-for-questions).
- A place for what only the agent that looks after your queue has to know, such as what you have decided before: `orchestrator.md` in `.pefleet`. The skills `operate` and `add-goals` read it, `operate` also again after the conversation was compacted. `pefleet check` and `pefleet wait` say where it is. No worker gets it, and it gives the agent no permission. Keep it short, and if you have a file with this name already, look whether it fits. See [Notes for the agent that looks after the queue](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#notes-for-the-agent-that-looks-after-the-queue).
- The watcher `github/ask-again` finds reviewers whose last review is for an older commit than that of the pull request, and asks you in `pefleet inbox` whether to ask them again: `y` does it on GitHub, and `n` waits for the next commit. It comes after the checks have passed, and not if the worker has only merged the base branch after an approval. With `PEFLEET_GITHUB_ASK_AGAIN=1`, it asks them without asking you. No shipped pipeline has it, so [name it at your gate](https://github.com/kadoppe/pefleet/blob/main/docs/EXTENSIONS.md#asking-for-another-review).
- Comments on a pull request become proposals that you decide. With the watcher `github/comments` and the check `github/answers` at a gate, the worker says for each thread whether it would change something, only answer, or leave it alone, and drafts the reply. Each thread is a card in `pefleet inbox`. Only after your answer does the worker change and push something, and pefleet post the reply that you have read, with your login. Only comments of the people in `PEFLEET_GITHUB_COMMENT_PEOPLE` count, and nothing happens until you set that and name the watcher in a pipeline. See [Comments on your pull requests](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#comments-on-your-pull-requests).
- `pefleet preview ID --step STEP` shows the request that a worker would get, and whose words each part of it is: those of the goal, the step, a rule or pefleet. It names the files, and says if one of yours takes the place of another. `pefleet preview --pipeline NAME` does the same without any goal. Neither changes anything.
- Every step and errand asks the worker for notes about what it decided, what it left out and what it could not check, also if your project has its own requests. They go into `notes.md` in the directory of the goal, and are no condition for completion. See [Notes of the worker](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#notes-of-the-worker).
- pefleet starts Claude Code with the permission to read and write this one file without asking you.

### Changed

- The skill `operate` says to look at the base branch first if the checks of several goals fail at about the same time. If the same check fails there, the agent that looks after your queue sends none of these goals back for it, and proposes one goal that repairs the base. Once the base is repaired, it proposes to have it merged into the goals that still need it.
- `full-pr` and `full-trunk` have such a gate, `decisions`, between `design` and `impl`. So a goal that ran through until its review can now stop before the code is written, if its design leaves something open that only you can decide. `pefleet list` counts one step more. Goals that are in the queue already keep their steps.
- The step `pr` of the shipped pipelines opens no pull request while a decision about the work itself is open. The worker asks you instead.
- The skill `operate` says that the agent that looks after your queue does not repair the work of a goal itself. It proposes to send the goal back with `reject --to`, also if the worker is gone: to `pr` if only a pull request needs a repair, such as a conflict or a failed check, and to `impl` if the work itself is wrong. If no goal fits, it proposes a new one.
- Workers in Herdr, Rex and tmux no longer show the suggestions of Claude Code for the next request, which looked like text that somebody had typed. In Orca, it was so already. Your own sessions keep theirs. If you give workers in Herdr or Rex a `--settings` of your own, [switch them off there](https://github.com/kadoppe/pefleet/blob/main/docs/TERMINALS.md#terminals-and-agents).
- There can be a new version every day, usually only one, if something has changed that users notice. You need not take each one. See [Updating](https://github.com/kadoppe/pefleet/blob/main/docs/INSTALL.md#updating).
- Every request tells the worker what to do if a skill, a command or a file that it was told to use is not there: ask you if the result depends on it, and otherwise go on and say what was missing and what it used in its place. So a goal can now stop where its worker took something else before and did not say so. If a step or a rule of yours says itself what to do then, that counts. See [What a worker reads](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#what-a-worker-reads).

### Fixed

- A verdict that did not count no longer gets into `verdicts/ignored/` before its `.reason` file. For a moment, or if pefleet was killed just then, the reason was missing.
- `pefleet state` and `pefleet inbox` now also say that a check does not end while the conditions of the next gate are being asked. This could happen if you approved a gate at which a check had lost its pefleet. The check keeps its resources until you end it, but the goal seemed to need nobody.

## 0.14.0 - 2026-12-16

### What you have to do

- If the prompt of a goal, a step or a rule of yours, or a check or a watcher of your own, asks the worker to push, give that step `"push": true` in its pipeline. The request now says that pefleet's own rules at its end count above everything else, so "Do not push" there wins over your text. The same goes for a prompt that sends the worker to another branch, which needs `"any_branch": true`, and for a rule against the card for a gate.
- `pefleet rm` now also ends the worker of the goal and removes its worktree, see below. If a script of yours, or you, go on using the worker or the worktree after `rm`, use `pefleet rm ID --keep`. Files in the worktree that git ignores, such as build output or a local `.env`, are deleted with it.
- Only if a goal was split into several branches before 0.13.0, and you send it back to `impl` or another step that works on the branch of the goal: if it is parked because "No step of the goal is known to have ended there", switch its worktree to the branch of the goal and use `pefleet continue`. See [A goal that goes back](https://github.com/kadoppe/pefleet/blob/main/docs/WORKTREES.md#a-goal-that-goes-back).
- Restart the daemon after the update, before you use a focus. An older one does not know themes, and goes on starting goals in the order of the queue.
- Only if you use another agent than Claude Code, have taken over a worker with `adopt`, or update while workers run: allow `pefleet card` there if the agent asks. Otherwise the goal stops at a dialog before its gate. All other workers get this permission from pefleet. See [Writing a card](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#writing-a-card).

### Added

- `y` and `n` in `pefleet inbox` approve and reject a goal at a gate, with or without a card. `n` asks what has to change. This goes to pefleet directly, so it also works while no agent runs. A yes is only for the work that you have seen: after a new commit, with a changed design or card, or without a daemon, nothing is approved, and the view says why. Until the next round, `u` takes the answer back. See [Yes and no at a gate](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#yes-and-no-at-a-gate).
- `pefleet inbox` shows at which commit a goal at a gate is.
- `pefleet card --ask ID` has the worker of a goal at a gate write the card that is missing there, and `pefleet card --ask --all` those of all such goals, for example for goals that got to their gate before you updated. The worker gets an errand that only reads the work and writes the card, and the gate stays shut. `pefleet inbox` and `pefleet list` show how far it is. Each card costs the tokens for reading the work, so try one goal first. If the worker is gone, a new one starts with `PEFLEET_ERRAND_NEW_WORKER=1`. See [Asking the worker for a card](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#asking-the-worker-for-a-card).
- `pefleet insights` says how long decisions waited for you, in the lines CARDS: how many [cards](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#writing-a-card) were written and answered, the time from a card to its answer and from the answer to the agent that read it, cards without an answer, and how long goals were at gates without a card. `--json` has it in `cards`, and `--compare-since` shows it for both periods.
- With `PEFLEET_CARD_CHECK` in `pefleet.conf`, a program of yours looks at the text of each card before it is stored, for example for long sentences. If it finds something, `pefleet card` refuses the card with the findings, and the agent has to write it better, or uses `--as-is` if a finding is wrong. If the program fails, the card is stored with a warning. pefleet comes with no such program. See [A checker for the text of cards](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#a-checker-for-the-text-of-cards).
- An extension can ask you something in `pefleet inbox` and act on your answer itself: `pefleet card NAME --to PROGRAM` asks, `pefleet card --state NAME` says whether there is an answer, and `pefleet card --take NAME --to PROGRAM` reads it. `pefleet wait` says nothing about such an answer, and no agent uses it up. With `--with ID`, the question ends when that goal is done. See [Asking a person](https://github.com/kadoppe/pefleet/blob/main/docs/EXTENSIONS.md#asking-a-person).
- A card with `options` can name the one that the key `y` stands for, such as `"yes": 1`.
- Extensions get `PEFLEET_PROGRAM`, the path of the pefleet that runs them.
- With `PEFLEET_SANDBOX=DIR`, you can try pefleet away from your queues. The queue, the list of queues, cards and notifications are then below DIR, and pefleet refuses what leads out of it. `inbox` and `top` say `SANDBOX`. See [Trying things in a sandbox](https://github.com/kadoppe/pefleet/blob/main/docs/REFERENCE.md#trying-things-in-a-sandbox).
- `pefleet add --from` says what an issue lacks that a worker needs to know: the problem, when it is done, what is out of scope, and what is already decided. The goal is added all the same. A project can replace the check `issue/form` with one of its own, which can also refuse an issue. `PEFLEET_ISSUE_CHECK=0` switches it off. Without a tracker, nothing changes.
- The skill `add-goals` knows which part of an issue belongs where in the text of a goal. It can also file an issue in this form, after a yes to the exact text.
- Each request says that the ground rules of pefleet count above everything else in it. That for a step also says that otherwise the later part counts if two contradict each other. [What a worker reads](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#what-a-worker-reads) lists the parts, who writes each, what a project can replace or add to, and what a prompt of your own has to keep if it takes the place of a shipped one.
- `pefleet rm ID --keep` takes a goal out of the queue and leaves its worker and its worktree as they are, as `rm` did before.
- After an update of pefleet, the first `pefleet wait` of each queue ends with the new event `updated`. It tells the agent that looks after the queue that its skills may be older than pefleet, and how to update and reload them. The agent asks you first. See [Skills for Claude Code](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#skills-for-claude-code).
- The skills know more of what came since 0.11.0. `operate` tells you what slows your goals down, what to do when little disk space is left, and which settings can help with gates that wait for pull requests. `setup` proposes `PEFLEET_FOLLOW` if your work ends in pull requests on GitHub. `add-goals` knows how to take over work that somebody has begun, and how to keep all gates of a goal for you.
- Goals can have a theme, and you can say which themes go first: `pefleet add ID "..." --theme inbox`, and `pefleet focus fixes,inbox`. Goals of these themes then go before others, also those that you add later, so you need not put each one first. Landings and goals under way still go before new ones, and `urgent` goes before every theme. `pefleet focus` shows what is in focus and what the goals of each theme are doing, and `pefleet focus --off` brings back the order of the queue. Without a focus, the order is as before. See [Themes and the focus](https://github.com/kadoppe/pefleet/blob/main/docs/CONCEPTS.md#themes-and-the-focus).
- `pefleet change ID --theme NAME` gives a goal another theme, and `--no-theme` takes it away.
- `pefleet list` has a column THEME if a goal in the queue has a theme, and says below the table what is in focus. `top` and `inbox` show the theme of a goal too, and `state` has the keys `focus`, and `theme` and `focus_place` for each goal.
- `pefleet insights` says for each theme how long its goals worked, waited, and were at gates or parked. The history keeps the theme from this version on.
- If a worker of Claude Code reaches a usage limit, its goal waits and goes on in the same session after the reset. Before, it got a nudge and was parked, and the next goals ran into the same limit. Meanwhile no goal starts whose agent would meet that limit, and the waiting ones keep their place. `list`, `top` and `state` say so, and until when if Claude Code has said it. You are notified once, and not for each goal. See [When the agents have reached their usage limit](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#when-the-agents-have-reached-their-usage-limit).
- If the limit ends earlier, `pefleet continue ID` on one of the waiting goals tries at once, and if that works, all others go on too.
- `pefleet state` has the key `usage_limit`, for the queue and for each goal, and `usage_limit` as a `kind` in `waits_for`.
- `add`, `approve`, `reject`, `continue` and `accept` tell an agent in one line if goals are not done and nobody runs `pefleet wait`. After its context was compacted, an agent could forget to call it again, and parked goals went unnoticed. A person who types these commands in a terminal does not get the line. The skill `operate` says it too.
- The worker of the step before a gate writes the card for it, so `pefleet inbox` has the text as soon as the goal is at the gate. The card says that the worker wrote it. The agent that looks after your queue can replace it, and a goal without a card goes on as before. This is in every request before a gate, also in your own, see [A card for the gate](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#a-card-for-the-gate).
- pefleet starts Claude Code with the permission to run `pefleet card`, and nothing else, without asking you.
- `pefleet card --goal` also takes a card while the worker is at the step before a gate.
- `pefleet card` also takes a card without JSON, in lines such as `title: ...`.

### Changed

- With a follower (`PEFLEET_FOLLOW`), `pefleet inbox` lists a gate only if the next move is yours. Those that wait for others, for CI or for their worker are hidden. The first line says how many and why, and `h` shows them. Without a terminal, they have a line each at the end. Without a follower, every gate is listed as before.
- `inbox` shows what the follower has said about a gate, such as who wants changes on which pull request, and warns if that is old or the follower is broken.
- `pefleet card --goal` says if `inbox` hides the goal, so that an agent does not wait for an answer to what nobody sees.
- The forms for issues of pefleet also ask when the work is done, what is out of scope and what is already decided. These fields are optional.
- The number of a version now follows a rule: the last one goes up if a version only repairs something, and the one in the middle if it brings anything else. See [Which number goes up](https://github.com/kadoppe/pefleet/blob/main/docs/STABILITY.md#which-number-goes-up).
- With `continue` and `approve --tell`, you can allow a push in a step without `push`, if your text asks for it in so many words. This counts until the next request. An agent that looks after your queue can do that too.
- A worker without a worktree is now told whether it may push. Before, its request said nothing about that.
- `pefleet rm` closes the place of the worker that pefleet has started for the goal, such as its workspace in Herdr. Before, the worker went on there, and nothing said so. It also removes the worktree if nothing in it is uncommitted and no commit is only there. Otherwise it keeps the worktree, and says why and what you can do. The branch always stays, and so does work that was taken over with `adopt`. The goal leaves the queue in any case, also if the terminal does not answer. [Removing a goal](https://github.com/kadoppe/pefleet/blob/main/docs/WORKTREES.md#removing-a-goal) has the details.
- pefleet no longer reads `segments.json` to find the branches of a goal that was split. It goes by `other_branches` in `queue.json` alone, the branches on which a step or an errand has ended. So if the worker has stopped on a segment on which none has, and you send the goal back, the goal is parked and you switch the worktree yourself. The request names only the branches in `other_branches`. The checks and watchers that come with pefleet read `segments.json` as before.
- `--first` and `--ahead-of` do not go past a theme in focus. For a goal outside of the focus, `--first` means first among those outside. The answer says which goals go first all the same, and that a change of the focus or `urgent` helps. Without a focus, both work as before.

### Fixed

- `pefleet inbox` keeps the titles of its sections, such as NEEDS YOU and YOU HAVE ANSWERED, when the list is longer than the screen. The first line of the list is always the title of the section that begins there, also in the middle of a long one. What still needs you has priority over what is answered or closed, and the numbers of what is above and below count only entries.
- A goal is no longer parked at once if its agent could not start for a reason that may pass: its program is being replaced, as when Claude Code updates itself, or the terminal took too long or gave no answer in the middle of the start. pefleet tries once more after a minute, while the other goals go on, and the log and `list` say so. If that fails too, the goal is parked as before. It starts no second agent if the first one may be there after all. See [An agent that does not start](https://github.com/kadoppe/pefleet/blob/main/docs/TROUBLESHOOTING.md#an-agent-that-does-not-start).
- In Herdr, pefleet does not type the command of the agent again while something still runs in the pane after a start that took too long.

## 0.13.0 - 2026-12-15

### Added

- You can answer in `pefleet inbox`: `y` and `n` for a yes or no, a number for one of the options, and `a` for a text. The text is typed at the bottom of the screen, also with an input method such as that for Japanese, and enter sends it. Ctrl-G opens your editor for a long one. `u` takes an answer back until somebody has read it. At a gate, you can send a text, and still say yes or no in the chat or with `approve` and `reject`. See [Answering](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#answering), also for what an answer proves and what not.
- `pefleet card --take` gives an agent the answer, once. `pefleet card --close NAME --say TEXT` tells the person in `inbox` what came of it. `pefleet wait` ends with the new event `answer`, and `pefleet wait --card NAME` waits for single cards, also without a queue. See [Reading an answer](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#reading-an-answer).
- A card can have `options`, two to six answers to choose from. It says so if the worker of a goal has written it.
- You get a notification when an agent writes a card with a new question that is about no goal.
- With `PEFLEET_FOLLOW_APPROVES=1`, a gate opens by itself once the follower says that everything is merged, and the goal goes on as after `approve`. In `quick-pr` and `full-pr` it is then done. It is off by default, needs `PEFLEET_FOLLOW`, and never opens a gate before a step that may push. `ask-person` and `PEFLEET_APPROVE_IF=0` win over it. Cleaning up then removes the worktree and closes the place of the worker also after a squash or a rebase, and keeps the branch. See [Gates that open after the merge](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#gates-that-open-after-the-merge).
- `PEFLEET_STEP_APPROVED_BY` is `follower` after such a gate.
- With `PEFLEET_CARD_LANGUAGE=Japanese` in `pefleet.conf`, or any other language, the agent that looks after your queue writes cards in that language. `pefleet card --language` tells it which one, and the skill `operate` lets it ask. The texts of pefleet itself stay English.
- `pefleet top --terminal-colors` shows the queue in the colors that you have chosen for your terminal, as `inbox` does now.
- `pefleet insights --compare-since TIME` shows the numbers of a period beside those of an earlier one, with the difference, for example before and after a change. Waiting is for each goal that got done, and work for each visit to a step, so periods of different length compare. It says when too few goals got done to tell. `--compare-until` ends the earlier period before the later one begins, and `--json` is for programs. See [Comparing two periods](https://github.com/kadoppe/pefleet/blob/main/docs/REPORTS.md#comparing-two-periods).
- `pefleet insights --json` says how many visits to each of the `steps` have `ended`.
- `pefleet extension run github/mergeable --goal ID` says whether the next pull request of a goal may be merged, at which commit, and if not, why. `github/merge` merges exactly that commit, after you have allowed it, and changes nothing else. Nothing is merged unless you or your agent call it. A reviewer who was asked and has not answered stops the merge, and the approval of a bot counts only if `PEFLEET_GITHUB_MERGE_BOTS` names it. [Merging what you have allowed](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#merging-what-you-have-allowed) has all conditions. All of this can still change.
- The skill `operate` shows you which goals can be merged, merges those that you name, and reports what is left for you to do.
- A pipeline can mark a gate that takes only a minute with `"quick_decision": true`. Such goals come first in `inbox` and in NEEDS YOU of `top`, `list` names them below its table, and the notification says that a quick decision is needed. [Quick decisions](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#quick-decisions) says when to use it. Stop and start the daemon after the update. Until then, notifications and `wait` do not know the mark, and it is missing in the history for `insights`.
- `gates`, `wait --json` and `needs_person` in `state` have the key `quick_decision`.
- `insights` shows how much of the time at gates was for quick decisions.

### Changed

- `pefleet inbox` has the keys of vim: `j`, `k`, `g`, `G`, Ctrl-D and Ctrl-U. The arrows still work.
- What you paste into `pefleet top` or `pefleet inbox` no longer presses keys there, if the terminal marks what is pasted, as most do.
- `pefleet card` does not replace or close a card with an answer that nobody has read.
- `pefleet list` also says that everything is merged while the worker is still on an errand.
- If a goal cannot start because another worktree uses its branch, such as one that Claude Code has made for a subagent, the reason now says whether that worktree has uncommitted changes or commits that are nowhere else, and what you can do, with the command that removes it. pefleet never removes it itself.
- `pefleet inbox` uses the background, the text color and the palette of your terminal, and no longer colors of its own. So it fits a light scheme as well as a dark one. What you must not miss has a `!` before it, also in the printed form.
- The sections of `pefleet inbox` say what is in them: NEEDS YOU FIRST, NEEDS YOU, YOU HAVE ANSWERED and CLOSED WITH A REPORT.
- A queue in a hidden directory that `PEFLEET_HOME` names, such as `.local/pefleet`, has the name of its project in `inbox`, `top`, `state` and on cards, and no longer that of the directory. The session that `pefleet orchestrate` starts is called as before.
- Lines of Japanese in `pefleet inbox`, and in the details of a goal in `pefleet top`, end between phrases: after `、` and `。`, after a particle, or where kanji, katakana or Latin letters follow hiragana. A phrase is only taken apart if it is longer than a line. English has the same lines as before. So have Chinese and Korean in `inbox`, while in `top` they now fill their lines.
- The request for the step `pr` tells the worker to write what a person has to do before and after the merge into `before-merge.md` and `after-merge.md`, in the directory of the goal. This also reaches goals in the queue that have not come to that step yet.
- For work that was taken over with `adopt`, `pefleet list` and `pefleet clean` say when that was and with which agent. `clean` and `rm` also say how to end that agent if nobody needs it, because pefleet never does that itself.

### Fixed

- If GitHub refuses something, the checks and watchers in `github/` and the follower `follow/github` give the error as the reason. `gh` 2.107 can print a hint after an error, and they took the last line of that instead.
- If you replace the directory of the queue while pefleet is at work, no change to the old queue gets into the new one. Before, the daemon or a command could still write one change there, if you did it at the very moment between its last look and the write.
- If the disk is full by the time you have repaired a damaged queue, the log says so. Before, a launch could wait for that without a word.
- You no longer hear that the queue cannot be used if you have repaired it at the moment when pefleet noticed the damage.
- `pefleet inbox` no longer cuts the name of a queue in the middle, and it tells two queues of one project apart with a short name.
- New files that your setup command has left in a worktree, and that git does not ignore, no longer keep the worktree of a finished goal. `pefleet clean` and the cleaning up in the rounds remove it if nobody has changed these files, and if there is nothing else that is not committed. A file that the worker has changed or added still keeps it. This holds for setups that run from now on. See [Running a setup command](https://github.com/kadoppe/pefleet/blob/main/docs/WORKTREES.md#running-a-setup-command).
- A goal whose work was split goes on if you send it back to `impl` or another step that works on the branch of the goal, also if its worker is gone. Before, it was parked with "the existing worktree is on another branch", because the worktree was still on the branch of a segment. Now pefleet [switches it back](https://github.com/kadoppe/pefleet/blob/main/docs/WORKTREES.md#a-goal-that-goes-back) if nothing is uncommitted there, and tells the worker about the other branches. Otherwise the reason says what you have to do. If a goal of `full-pr` is parked like this now, use `pefleet continue`.
- After such a rejection, the request for `impl` tells the worker to bring over fixes that only the segments have, and to leave the segments themselves to the step `split`.
- In Rex and tmux, a goal that gets the ID of a removed one no longer starts a second agent in the same worktree while the old agent is still there. The goal is parked, and the reason names the old agent and where it is. Without worktrees, this also holds for an agent of another queue that has the same ID and works in the same repository.
- With `exit-empty off` in the file of `PEFLEET_TMUX_CONF`, pefleet notices that a worker is gone also if it was the last one on the server. Before, its goal could not go on, because tmux seemed to give no answer.
- `pefleet clean` no longer removes the worktree of work that was taken over without its agent while a worker still runs there whose place pefleet does not know. It keeps the worktree and says so, as for any other goal.
- If an agent that was taken over has ended and pefleet has started a new worker, the goal no longer counts as one with that agent.

## 0.12.0 - 2026-12-15

### Added

- With `PEFLEET_FOLLOW=follow/github`, pefleet asks every `PEFLEET_WATCH_SECS` who has the next move at each gate: you, others, the merge or the worker. It also does so for goals whose worker is gone. `list` shows the answer under WAITING-ON, with a line of sums on the standard error, and `gates` and `state` have it as `next_move`. You are notified once when the move comes to you, and `wait` has the event `next`. The first answer at a gate is silent, so switching it on sends nothing. All of this can still change, and only the name of the setting is promised. Without the setting, nothing changes, except that `gates` and `state` have `next_move` as `null`.
- `pefleet inbox` shows everything that needs you, from all your queues, on the whole screen: goals at a gate, parked ones, workers at a dialog, and questions that are about no goal. Keep it open beside the chat. What holds up other goals comes first. [Everything that needs you, in one place](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#everything-that-needs-you-in-one-place) says more.
- `pefleet card` writes down what you have to decide, for somebody who has forgotten all of it: what it is about, what to decide, what is recommended, and what was not checked. `inbox` shows this text, and warns if the work has changed since. The skill `operate` lets the agent that looks after your queue write one for each question. Both commands can still change.

### Fixed

- In Herdr and Orca, a new goal no longer takes over the agent of a removed goal with the same ID, or in Herdr that of another queue. Such a goal got no worktree, and was parked with a reason like `prompts/impl.md uses {{base}}, but the goal has none`, or its request went to the old agent. Now nothing is typed into that agent, the goal is parked, and the reason names the agent and says what to do. `continue` refuses as long as the agent is there. [An agent that belongs to another goal](https://github.com/kadoppe/pefleet/blob/main/docs/TROUBLESHOOTING.md#an-agent-that-belongs-to-another-goal) says more.

## 0.11.0 - 2026-12-15

### What you have to do

- If you always have less than 5 GB of free disk space and do not mind, set `PEFLEET_MIN_FREE_GB=0` in `pefleet.conf`, or a lower limit. Otherwise no new goal starts any more.
- If you want to keep the size at which the step `split` of `full-pr` divided the work, about 1000 changed lines with everything counted, write this into `$PEFLEET_HOME/rules/split.md`: ``Decide only by the size whether to split: up to about 1000 changed lines in `git diff --shortstat {{base}}...{{branch}}`, use a single segment. Above that, look for parts, whatever the change is.``
- pefleet needs git 2.33 or later now to create worktrees. Ubuntu 22.04 and later and Debian 13 have it.

### Added

- `pefleet approve ID --tell "rename it first"` opens a gate and tells the worker something for its next step. The text can also come from a file with `--prompt-file`. It is kept until a worker has it, and if no step with a worker follows, nothing is approved. [Approving and rejecting](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#approving-and-rejecting) says more.
- An example script that sends your comments in a review tool back to the worker. [`examples/crit-adapter.sh`](https://github.com/kadoppe/pefleet/blob/main/examples/crit-adapter.sh) opens [crit](https://crit.md) on the work of a goal at a gate, and turns your comments into a rejection with their paths and lines. An approval there opens the gate only if you ask for that. [Gate verdicts from other tools](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#gate-verdicts-from-other-tools) says more.
- The example for [crit](https://crit.md) can show the work of a goal as a story, in chapters by subject. The rule [`examples/crit-story.md`](https://github.com/kadoppe/pefleet/blob/main/examples/crit-story.md) lets the worker write it before the gate, so nobody waits for it, and `examples/crit-adapter.sh` shows it only with the commits that it is about. [With a story](https://github.com/kadoppe/pefleet/blob/main/docs/GATES.md#with-a-story) says how to set it up.
- With less than 5 GB free on the disk of the queue or of the worktrees, no new goal starts, and you are notified once. Goals under way go on, and new ones start again by themselves when there is room. `list`, `top`, `doctor` and `wait` say why no goal starts. [Running a queue](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#when-little-disk-space-is-left) has the details.
- `pefleet state` has the key `disk`, and `disk` as another `kind` in `waits_for`.
- The plugin for Claude Code has a fifth skill, `give-feedback`. Say "What could pefleet do better?", and the agent looks at the records of your queue and at what you have typed in your sessions in this repository, and drafts issues for pefleet without private details. Nothing is filed before you have seen the exact text and said yes to it. It can run once a day, and leaves only drafts if nobody is there. [Feedback about pefleet](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#feedback-about-pefleet) says what it reads and how to set that up.
- With `PEFLEET_ERRAND_NEW_WORKER=1`, a goal that waits at a gate is watched also if its worker is gone. If a watcher finds something to fix, such as a merge conflict or a failed CI, a new worker starts for the errand, and you are notified. This is off by default, because such a worker may push. "If the worker is gone" in `docs/EXTENSIONS.md` says when none starts.
- `pefleet insights` names the three places where a goal waited for a person longest, at a gate or parked, with the time and whether it is still there. `--json` has all of them in `person.waits`.
- `pefleet insights` has a line `READY` about goals that have not started although nothing that they come `after` is left: how many there are, and how long such goals waited while all slots were taken. `--json` has this in `not_started`. The numbers "in line" never counted these goals, and now say "under way in line".

### Changed

- The shipped request `land.md` lets the worker also do what a person has added with `approve --tell` or `continue`. A change outside of the files with conflicts still needs a second look before it lands.
- pefleet starts fewer git processes. A round in which nothing happens, with goals that wait for their merge, starts less than half as many as before.
- `pefleet insights` shows what it measured also if too few goals moved to say what to change. With so few, causes of waiting that are too small for a line otherwise have one too. Before, it only said that it cannot tell.
- The example that [reviews a pull request of somebody else](https://github.com/kadoppe/pefleet/blob/main/docs/EXAMPLES.md#reviewing-a-pull-request-of-somebody-else) is easier to use. Its files are in [`examples/review-pr`](https://github.com/kadoppe/pefleet/tree/main/examples/review-pr) now. The agent also writes a summary for the author, and begins each comment with how much it matters. A check finds comments that GitHub would not take before you see them. A script sends the review for you, as a pending one that only you can see. It sends nothing if there are new commits, unless you want that, or if you have a pending review there already. If you have copied the example before, copy it again.
- The step `split` of `full-pr` makes smaller pull requests. The guide is now about 500 changed lines, and no longer 1000, but tests, generated files and documents do not count. A smaller change is split too if it mixes concerns. A change that only deletes, moves or replaces mechanically stays in one, and so does one without a part that is safe to release on its own. [Shipped pipelines and checks](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#shipped-pipelines-and-checks) says more.
- `pefleet run` ends with 0 after `pefleet stop`, and no longer with 130. So systemd with `Restart=on-failure`, or launchd with `SuccessfulExit` set to `false`, leaves it down. With launchd, this does not hold if a second `stop` had to cut off a busy daemon. After a signal from somebody else, such as Ctrl-C or `systemctl stop`, it is still 130. [Running a queue](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#the-daemon) says what that means for a service manager.
- While pefleet prepares a worktree, it is locked (`git worktree lock`), until everything is merged and copied. If a goal builds on several others, its branch appears only after the merge, so a `post-checkout` hook runs twice: first without a branch, then with it.
- If a `post-checkout` hook fails, the goal is parked as before, but `continue` no longer goes on with that worktree. It creates it again, and the hook has to succeed. If the hook has left files that git does not ignore, the reason asks you to delete the directory first.
- `adopt` refuses a worktree that pefleet has not finished.

### Fixed

- A goal no longer counts as being on another branch when it is done, only because a tag has the same name as its branch.
- In `pefleet top`, the panel QUEUE no longer writes over its right border when no goal is open. If the words need more room than it has, they take two lines. When every goal is done, the panel above says so, and no longer that all goals go on by themselves.
- An option that stands where the value of another one is missing is refused, as in `pefleet add a TEXT --base --first`. Before, the goal got the base `--first` and was not put first. Only `--agent-args` still takes a value that looks like an option. For a file whose name begins with `-`, write `./` before it.
- Names and other values from a pipeline are printed with their control characters escaped if `add`, `adopt`, `change`, `check` or the daemon finds something wrong with them. Such a name could change what the terminal shows, or look like another line.
- `adopt` no longer waits for ever if git does not answer about the repository of a goal, for example on a network disk. After 60 seconds for a question, it changes nothing and says so. `change` leaves out what the branch will start from then. `doctor` waits 10 seconds for such a question, and lists the repository among the things to look at yourself. The first question of every command, where its queue is, still has no limit.
- A goal goes on in its worktree although a tag has the same name as its branch. Before, it was parked with "the existing worktree is on another branch".
- A tracker of your own may answer without reading its whole standard input. Before, `pefleet issues` and `pefleet add --from` sometimes said "has no answer (exit code 1)" then, although the answer was good and the exit code was 0.
- A git that hangs while it creates or removes a worktree no longer holds up all goals for ever. After 30 minutes, it is stopped. A goal that was about to start is parked with the reason, and `continue` begins anew. The questions before that have a limit of 60 seconds.
- If pefleet is stopped or killed while it prepares a worktree, the next launch no longer takes that one as it is, without the merges or the copied files. pefleet makes it anew if nothing in it would be lost, and otherwise says what to do. The same holds for a worktree whose removal was cut off.

## 0.10.0 - 2026-12-14

### What you have to do

- If you have pipelines or files with steps of your own, take out every key that is not in the table under "Steps and gates" in the documentation, such as a comment. `add`, `adopt` and `change` refuse such a file now, and say which key it is. `pefleet check` does not look into these files. Goals that are in the queue already go on.
- If a script of yours names several goals in one `approve`, `accept`, `done`, `reset` or `rm`, give each goal a command of its own. Only the first one counted before, and now the command fails.
- If a script of yours gives `init`, `list`, `ls`, `check`, `doctor`, `next`, `gates`, `start`, `stop`, `tick`, `run`, `help` or `--version` any more words, take them out. They were ignored before, and now the command fails with exit code 1. An empty word, as from `"$ID"` without an ID, counts too.
- If you use `PEFLEET_WORKTREE_COPY` or `--copy`, look whether the branches that your goals start from ignore these paths. If one does not, for example because the line in `.gitignore` is not committed yet, the path is no longer copied, and the worker starts without it. `untracked file not copied` in the log names it. Commit the line if it belongs to the project, or add it to `.git/info/exclude` in your main checkout, which counts for every branch.
- If `git status` in a worktree of a goal shows a file that pefleet has copied there, such as `.env`, the worker can commit it. Add it to `.git/info/exclude` as well, and look whether it is in a commit already.
- If an adapter of yours already writes a `commit` into its verdicts, look at what it writes. It was ignored before, and counts now. It has to be the full name of the commit that was reviewed, or `null`. Any other verdict goes to `verdicts/ignored/`.

### Added

- [What stays stable](https://github.com/kadoppe/pefleet/blob/main/docs/STABILITY.md) is a new page. It says what your scripts, checks and pipelines can rely on in every version before 2.0, what is no break, and what can still change.
- Workers can run in [Orca](https://github.com/stablyai/orca), with `PEFLEET_BACKEND=orca` or `add --backend orca`. This is for Claude Code on macOS. You add the repository to Orca yourself, and `doctor` says what is missing. "Workers in Orca" in `docs/TERMINALS.md` says what to decide before you start Orca for the first time. If you quit Orca, the workers go on, and pefleet waits until it is back.
- A verdict file from a review tool can name the `commit` that was reviewed. It then counts only if the branch of the goal is still at that commit, so work that was added during the review does not pass with it. See "Gate verdicts from other tools" in the documentation.
- `docs/EXAMPLES.md` has a pipeline to copy that reviews a pull request of somebody else. The agent reads the change without checking it out, and you choose which of its comments you send to GitHub. It is for pull requests of people whom you trust, and nobody has tried it with a real agent yet.
- "What has been tested" in `docs/TERMINALS.md` has a table for the newest versions of each terminal and of Claude Code with which a real goal went well. `tests/real-run.sh` in the repository finds that out, and the maintainer runs it before a release.

### Changed

- `tick`, `run`, `start` and `tidy` refuse a queue with a value of the wrong type, such as `"timeout_min": "1h"`, as they refuse other problems of the queue. Before, they began, and no goal went on.
- `queue.problem` in `pefleet state` also says if a value in the queue is wrong or two goals have the same ID. The goals are there all the same then, and the exit code is 0. If the queue cannot be read at all, everything is as before.
- Every command refuses a word too many and an option that it does not know before it does anything, and shows its usage or the right command. `pefleet stop ID` used to stop the whole daemon, and `pefleet init --help` created a queue. Now `stop ID` names the commands that end a single goal.
- What is nothing but an option, such as `--force` or `-h`, is no longer taken for the text of `add`, `adopt`, `change --prompt`, `reject` and `continue`. `pefleet continue ID --force` used to send `--force` to the worker.
- `pefleet clean ID --force` no longer cleans up the goal before it refuses the rest.
- `approve`, `accept`, `done`, `reset` and `rm` refuse more words than one ID, change nothing then, and say what to use instead. `pefleet approve ID but rename it first` used to approve and to ignore the rest.
- `pefleet rm` refuses a goal that others name in `after`, and says how to change them first. Before, the others waited for ever, a running daemon could end with "nothing left to do", and rounds and `add` refused the queue.
- Workers in tmux no longer get variables that begin with `ORCA_`, as those describe the terminal in which pefleet was started.
- `clean` keeps the worktree of a goal if its worker still runs and pefleet does not know its place, for example because the start was interrupted. Before, it removed the worktree under that worker. This goes for all terminals.
- The keys of `pefleet insights --json` can still change. Up to now, the documentation said that they keep their meaning.
- A key of a step that pefleet does not know is refused. A misspelled one such as `"chekcs"` was accepted before, and its check never ran. If a goal in the queue has such a key, `pefleet check` and `pefleet doctor` give a hint, and the goal goes on.
- A `queue.json` with another `version` than 1 is refused by every command that reads it. No pefleet has written one so far. This keeps an older pefleet from misreading the queue of a newer one.
- `pefleet allow` refuses a version of the project's files if one of its pipelines has a key that pefleet does not know, and says which. Before, only `add` refused the pipeline, after everybody had allowed it. What you have allowed already stays in use.
- A text in the command can have at most 100,000 bytes, like one from a file. This holds for the prompt of `add`, `adopt` and `change`, the feedback of `reject` and the text of `continue`. Keep a longer one in a file, and let the text only name that file.

### Fixed

- A file that `PEFLEET_WORKTREE_COPY` or `--copy` names, such as `.env`, is copied only if git also ignores it in the new worktree. Before, only the `.gitignore` of the original checkout counted, so with a branch that has another one, the goal had uncommitted changes and the worker could commit a secret.
- A directory that is copied, also because of `.worktreeinclude`, has to be ignored itself there. Before, the rule `cache/*` was enough, although `!cache/.env` can take some of it back.
- A `.gitignore` with lines that begin with `!` is copied only within a directory that is ignored itself. Git could stop ignoring other copied files otherwise.
- Nothing is copied through a link that the branch has in place of a directory, because it could lead out of the worktree.
- If somebody edits `queue.json` while the daemon runs, and leaves a value of the wrong type or two goals with the same ID, you are notified once, with the goal and the key that are wrong, and the log has one entry. Before, all goals stood still, the daemon wrote some lines in every round, and nobody was told. `list`, `state` and `top` say it too, and still show the goals.
- The daemon goes on by itself after the repair, also with a goal that was being launched at that moment. Before, this goal stayed in `launching` until the next start of the daemon. The answer of a check or a watcher is no longer lost either.
- With jq 1.6, as in Ubuntu 22.04, checks and watchers no longer take an empty file or answer for a good one. `github/pr` could pass although a pull request was merged without the latest commits, and with `PEFLEET_GITHUB_CLOSE_STALE=1` it could close a pull request about which GitHub had said nothing. `github/ci` and `github/conflicts` stayed silent about a blank `prs.json`, and `split/check` gave a confusing reason for a blank `segments.json`.
- The text of `pefleet continue ID TEXT` is no longer lost if the worker is gone or the request does not arrive. pefleet keeps it in the queue, as `instructions`, until a worker has it: a new worker gets it with its request, and otherwise the next `continue` sends it again. If you give another text then, the worker gets both.
- If pefleet is killed while it applies a verdict from another tool, the next round takes the file up again. Before, it stayed in `verdicts/` under a hidden name, and the gate stayed shut. If another program has the number of the old process by now, the file waits until that program ends. Files that an earlier version has left there are taken up too. Those that were applied already or are for an earlier stop go to `verdicts/ignored/`.
- A git that hangs no longer holds up a round for ever at the questions that pefleet asks it. Each has a limit of 60 seconds now. Then the round goes on with the other goals, and the goal stays as it is until its timeout. Creating and removing a worktree still has no limit. If git hangs in the repository of the queue itself, the daemon stops and says so, as it does if git cannot tell whether the repository tracks the queue.
- If `git status` fails in a worktree, the work no longer counts as finished. Before, that looked like a worktree without changes.
- `github/pr` no longer asks GitHub about a branch without a name, for which GitHub answers with the pull requests of everybody. This could happen if `segments.json` was blank or named no branch, and during an errand the check could even pass that way. Such a file is now something for the worker to fix.
- `github/pr` and `github/screenshots` ask again later if the GitHub CLI succeeds but prints nothing. Until now, they told the worker that there was no pull request or no screenshot.
- With `PEFLEET_GITHUB_CLOSE_STALE=1`, an old draft no longer stays open for good if GitHub gives no answer about it once, or if the GitHub CLI prints a hint beside the answer, as it does when a coding agent calls it. If `prs.json` in the state directory of the goal cannot be read, the check now says so instead of forgetting the drafts in it.
- `github/pr` no longer replaces its list of pull requests with an empty one if jq is killed, and `github/screenshots` says so if that list is blank. If jq is killed, the checks and watchers for GitHub now say that they are broken, instead of finding a fault that is not there or missing one.
- `split/check` no longer fails when a fix after a split went only into the last segment, or into one in the middle and from there into the later ones. It still fails if a segment lacks commits of the one before it, or if something on the branch of the goal has never reached the last segment. New is that it names files whose changes got lost from the last segment later. See "Fixes after a split" in `docs/PIPELINES.md`.
- `pefleet list`, `pefleet tidy` and the log of the daemon no longer say that work is `not in main any more` or `not in main yet`, or that its branch is gone, when another pefleet has just cleaned up after that goal. The work was in `main` all the time. They also no longer say `not in main` or `it has no commits` only because git did not answer.
- If the branch of a goal that you have cleaned is merged while the same round cleans up after other goals, it is deleted, and no longer kept as not merged.
- If you remove a worktree by hand at the moment when pefleet does, that is no longer reported as `kept`.
- If `queue.json` cannot be read while the daemon runs, for example because a comma is missing after an edit or because a newer pefleet has written it, you are notified once, and the log has one entry. Before, the daemon wrote about 12 lines in every round and told nobody, while all goals stood still. It goes on by itself when the file is repaired. A file that is just being saved does not count.
- `pefleet continue ID go on` without quotes is refused, and the answer has the right command. It used to send only the first word to the worker, and nobody heard of the others. `add`, `adopt`, `change` and `reject` have always refused this, but as an unknown option. Now they show the right command too.
- If a request is too long for Herdr, the goal is parked with its size, the limit and what to do as the reason. If a request of more than 32 KiB does not arrive in another terminal, the reason names the size as a possible cause. It used to say only that pefleet cannot confirm that the prompt arrived.

## 0.9.0 - 2026-12-14

### What you have to do

- **pefleet now cleans up after finished goals by itself, also after those that are done already.** When a goal is done and its commits are in the branch they were meant for, the next round deletes its worktree **with the files that git ignores, such as build output or a local `.env`**, closes the worker's place with everything that is open in it, deletes its branch and removes it from the queue. A goal that you have cleaned with `clean` leaves the queue too. Its notes in `goals/<id>/` stay, with its entry in `goal.json`. Never deleted: a branch that is not merged, a worktree with uncommitted or untracked files, work that you took over with `adopt`, and anything on a remote. As long as the terminal does not answer, everything stays. **To turn it off, put `PEFLEET_TIDY=0` into `pefleet.conf` before you start the daemon with the new version.**
- **`run` goes on until local work is merged.** Before, it ended when all goals were done. If a script waits for its end, set `PEFLEET_WAIT_HUMAN=0`. Work that was squashed or rebased is not recognised: `pefleet clean ID` ends it. Worktrees with initialised submodules cannot be removed by git, so for those only `pefleet rm ID` does, as for goals whose repository is gone. Goals with a step that pushes do not keep it running.
- **A finished goal disappears from `queue.json`, `list` and `times`.** Programs that wait for the status `done` there should use `pefleet wait` or look for `goals/<id>/goal.json`. `--after` cannot name such a goal any more, and its ID can be used again only after `pefleet rm ID`, which deletes its notes.

### Added

- `--prompt-file FILE` reads a text from a file, or with `-` from the standard input, so that a long one need not be in the command. `pefleet add` and `pefleet adopt` take it in place of the prompt, `change` in place of `--prompt`, `reject` in place of the feedback, and `continue` in place of its text. A file that is missing, empty, not in UTF-8 or longer than 100,000 bytes is refused, and nothing changes.
- `pefleet change ID` changes a goal that is in the queue, without stopping the daemon: what it waits for (`--after`, `--not-after`), its prompt until it has started (`--prompt`), and its place (`--first`, `--ahead-of ID`). With `--pipeline NAME`, it gets the steps that it has not begun from a pipeline, for example after you have removed a step from that. The answer says whom it has passed, what it waits for now and what its branch will start from.
- `pefleet add` has `--first` and `--ahead-of ID` too.
- pefleet counts how often you have put other goals ahead of one that has not started. `pefleet list` shows it from the second time on, and `pefleet state` has it in `passed`.
- `check` and `doctor` give a hint if a simple line in `pefleet.conf` lacks quotes, such as `PEFLEET_WORKTREE_SETUP=npm ci`. bash then runs `ci`, and the setting has no effect. They do not find every such line, and `check` still ends with 0.
- `init` and `doctor` say if git does not ignore the queue and the logs, with the line for `.gitignore`. If you commit other files of that directory on purpose, they say nothing about those.
- `pefleet extension new NAME` creates a check that works at once, for you to change. `--watch` makes a watcher, and `--python` uses Python instead of bash.
- The page about checks and watchers, `docs/EXTENSIONS.md`, begins with a first check in three commands. New on it are the mistakes to avoid, how to use the extensions of somebody else, and what authors can rely on.
- `pefleet add ID PROMPT --from URL` says which issue a goal is about. pefleet notes that the issue is taken, and refuses a second goal from it unless you add `--again`, also after `rm`, `clean` and cleaning up. It also refuses an issue whose text comes from somebody who is not in `PEFLEET_TRACKER_PEOPLE`, unless somebody who is has accepted it. The worker, `list`, `gates` and `state` get the address. See "Goals from issues" in the documentation.
- `pefleet issues` shows the open issues that are accepted, and those that goals were made from.
- Both need a tracker, a new kind of extension. `tracker/github` comes with pefleet and only reads. Without `PEFLEET_TRACKER`, nothing changes, except that the objects of `gates` and `state` have a new key `from`, which is `null` then.
- `adopt --note TEXT` says what the person has to decide at the gate at which the goal is taken over. You get a notification, and `list`, `gates` and `pefleet state` show the text before the note of the gate until you approve or reject. `--park` is still only for work steps.
- Extensions get `PEFLEET_GOAL_REJECTED_BASES`: the goals that were rejected after this one had started from their work, each with a commit.
- The plugin for Claude Code has two more skills. Say "Set up pefleet here", and the agent looks at your repository and proposes a pipeline, a setup command, files to copy and rules, each with its reason. It writes only what you agree to. Say "Show me pefleet with a small goal", and it takes you from adding a goal to approving or rejecting it, and cleans up. Both need pefleet 0.7.0 or later. See "Skills for Claude Code" in `docs/OPERATING.md`.
- `pefleet tidy` cleans up once, by hand, and says for each finished goal that stays why it does. `list` says it too.
- `pefleet wait` reports the event `kept`: a goal whose work is merged cannot be cleaned up, for example because of an untracked file.
- `pefleet top --all` shows all your queues in one view, and `tab` shows one of them alone. pefleet knows a queue from the first start of its daemon with this version, which leaves a note in `~/.local/state/pefleet/queues`. So restart your daemons once. `pefleet state --all` prints the same queues as JSON. See "Several queues" in the documentation.
- `pefleet state` has `queue.call`, which says how to call pefleet for this queue.
- In `pefleet top`, `d` shows what the selected or opened goal has changed, in the pager that you have set for git. The view comes back when you close the pager.
- `pefleet top` also works in small terminals, from 40 columns and 8 lines on. Below 110 x 38, it shows words instead of curves.
- In `pefleet top`, select a goal with the arrow keys and press enter to see why it needs you, how long each step took, what to type to let it go on, and how to see its worker and its changes. `?` shows all keys.
- `pefleet top` respects `NO_COLOR`. It uses plain characters with `--ascii`, and by itself if the terminal cannot show the others in one column.
- `pefleet state` says for each goal what you can type to let it go on (`commands`), the command that shows its worker (`look` in `worker`), and the one that shows its changes (`diff`).

### Changed

- `pefleet reject ID -` refuses feedback that is not text in UTF-8, has nothing but blanks, or is longer than 100,000 bytes. It used to replace what it could not read.
- `-` alone is no prompt any more for `add`, `adopt` and `change`, and no text for `continue`. They name the option for the standard input instead. `--prompt-file=FILE` in one word is refused too, because an option and its value are two words.
- The `note` of a gate can contain the placeholders of the prompt files, so `"note": "read {{state}}/design.md"` says where the file is. `list`, `gates`, `state`, `top` and notifications show the note with the values, and `queue.json` keeps it as you wrote it. A placeholder without a value, and braces that name none, are shown as they are.
- The gates of the shipped pipelines say where the design is (`full-pr` and `full-trunk`), and on which branch an approval puts the work (`full-trunk` and `quick-trunk`). Goals that are in the queue already keep their old notes.
- `pefleet wait` no longer ends because of a command of the same Claude Code session. What `approve`, `accept`, `continue`, `adopt` or another command has decided and printed is left out there. What happens later is told, and so is everything that a person or another agent does. `wait --json` still prints everything. So that nobody else passes for that session, checks, watchers, setup commands and `PEFLEET_NOTIFY` no longer get `CLAUDE_CODE_SESSION_ID`. See "Letting an agent look after the queue" in the documentation.
- For a goal at a gate whose worker is at a dialog during an errand, the first call of `wait` and its event `timeout` say `dialog` and no longer `gate`, as `pefleet state` does. Nobody can approve that gate before the errand has ended.
- `clean` takes a goal out of the queue with the next round, unless `PEFLEET_TIDY=0` is set. Its branch stays if it is not merged.
- `clean` closes the place of the worker before it removes the worktree. If the terminal does not answer or does not close the place, or if another agent is in that place in Herdr, it fails and the worktree stays. Workers that were taken over keep running as before, so it does not ask the terminal about them.
- `rm` also deletes the notes of a goal that has left the queue.

### Fixed

- A prompt of a goal or a text for `continue` that begins with `!` or `/` reaches the worker as text. Claude Code ran a request with `!` as a shell command, with the rules of pefleet in it, and the goal was parked. Every request now begins with the line `This is a request from pefleet.`
- pefleet no longer offers `accept` without a warning where it would land rejected work. If a goal has started from another one with `--after ID@STEP` and that one is rejected later, `list` and the notification say so at each gate of the goal. If it gets to `land` all the same, the reason names the rejected commits and the `reject` command to use. This works for rejections from this version on.
- The time that the machine was asleep no longer counts as silence of a worker, and neither for the timeout of a goal, the wait at a dialog, or the time limit of a check. After a laptop had slept, pefleet nudged workers with which nothing was wrong, and parked their goals the second time. The daemon notices the sleep and says in the log how long it was. One that was started after the sleep cannot know of it.
- `clean` no longer deletes untracked files if `status.showUntrackedFiles` is `no`, nor changes in files that are marked `skip-worktree` or `assume-unchanged`, nor another worktree inside an ignored directory. It keeps such a worktree and says why.
- `reset` while a worktree is being removed no longer makes the goal forget the worktree that it gets after that.

## 0.8.0 - 2026-12-14

### What you have to do

- **A check or watcher with `# pefleet-needs:` no longer runs if something in that line is missing.** It counts as broken, so a check parks the goal, and a condition leaves the gate to you. Before, only `doctor` read the line. `pefleet doctor` says what is missing. If your program finds what it needs outside of the `PATH` of pefleet, take that out of the line. The same goes for anything other than names with blanks between them, whole paths and `pefleet>=VERSION`.
- **Let the program in `PEFLEET_NOTIFY` end with 0 when all went well.** The log now warns you about any other exit code.

### Added

- Each release has a package for Ubuntu 22.04 and 24.04 and Debian 13, for arm64 and amd64: `sudo apt install ./pefleet_<version>_<arch>.deb`. It does not update itself, because there is no apt repository. To update, install the package of the new version, then run `pefleet stop` and `pefleet start`. See "Install" in the documentation.
- A check or watcher can name the version of pefleet that it needs: `# pefleet-needs: jq pefleet>=0.7`.
- `pefleet insights` looks at a period, by default the last 24 hours, and shows what goals under way waited for, which step had it, and how full the slots were. Where the answer is known, it suggests a change: drop a step that a later one repeats, let the last step begin beyond the limit, or raise the limit or leave it. `--json` is for agents and other programs. See "Finding the bottleneck" in `docs/REPORTS.md`.
- `.pefleet/history.jsonl` says with which `PEFLEET_PLACES` a daemon began.
- A goal that is parked in `land` so that you look again no longer has to keep all others from landing. With `"gate_again_min": 10` in the step, it goes back to the gate before it if nobody looks within 10 minutes, and gives up its resources. `list` says what to look at, and `approve` also approves what the worker has added. No shipped pipeline has the key. An older version ignores it. See "Back to the gate" in `docs/PIPELINES.md`.
- `pefleet gates` has the key `look`: why a goal has come back to its gate, or `null`.
- The log has a warning when a notification may not have reached you, because the program for it is missing, fails or takes longer than 5 seconds, or because Herdr says that it has shown nothing. Before, a goal on a machine without a desktop waited and nobody was told. The warning comes once for each reason until the daemon is restarted. `PEFLEET_NOTIFY` can name a program that reaches you.
- `pefleet doctor` says if the program is missing with which the terminal shows notifications: Herdr, or `osascript` and `notify-send` for Rex and tmux.
- Several goals can hold the same resource at a time: `PEFLEET_PLACES="suite=2"` lets two goals run all tests at the same moment. Use it for what your machine can bear, not for things that exist once, such as a port or a database. Without the setting, nothing changes. An older daemon ignores it, so restart yours.
- `pefleet state` prints everything about the queue as one JSON object: the goals with what each waits for, which goals it holds up and what its worker is doing, what most goals wait for, and the last hours from `.pefleet/history.jsonl`. It is for programs that show a queue. What the workers run is only in there with `--work`. See "The whole queue for other programs" in the documentation.
- Forms for bugs and ideas on GitHub, and `SECURITY.md`, which says how to report a vulnerability privately, and what counts as one in a program that starts agents.
- `pefleet top` shows the queue on the whole screen and keeps up with it: the workers, what needs you, who waits for what, and the last hours or days. It only looks and changes nothing. It also shows what the workers run, unless you give `--no-text`. See "The queue on the whole screen" in the documentation.
- `pefleet top --from FILE` shows a queue from a file with what `pefleet state` has printed.
- pefleet reads `.worktreeinclude`, as Claude Code and other tools do: a file at the top of the repository that names ignored files, such as `.env.local`, for each new worktree. It has the syntax of `.gitignore`. Nothing is copied because of it until you have allowed it with `pefleet allow`, and no work stops until then. `PEFLEET_WORKTREE_COPY` and `--copy` add to it. See "Copying untracked files" in the documentation.

### Changed

- A goal is no longer parked at once when its worker asks for an approval or an answer. You get a notification, and the goal is parked only if the dialog is still there after 3 minutes. Claude Code refuses some commands by itself after 2 minutes, and the worker then goes on. If you answer in time, you do not need `continue`. `PEFLEET_DIALOG_SECS` sets another limit, and `0` parks at once as before. A dialog at the start of a worker, or in front of the next request, still parks the goal at once.
- `list` shows `at a dialog for 1m20s`, and `wait` has a new event, `dialog`. `pefleet top` marks such a goal with `?`.
- `pefleet doctor` asks Claude Code whether you are logged in (`claude auth status`). If not, this is among the things that stop every goal, and `doctor` ends with 1. An API key or another provider counts as a login. If it cannot tell, for example because Claude Code is older than 2.1.325, it tells you to look yourself, as before.
- If an agent in tmux has not reported in time, the reason of the parked goal also names the first-run screen and the login of Claude Code, not only the question about trusting the directory.
- `add`, `adopt` and `check` refuse a goal with a check, watcher or condition that is not executable, and say how to repair it. Before, the goal was parked after the worker had done its work. Goals that are in the queue already go on.
- The message about a broken check or watcher names the file and where its output is. If the program wrote no errors, it quotes the standard output. `no such file` says where pefleet has looked, and a program that took too long names the setting for its limit.
- The README is short now, and the reference is in `docs/`, a page for each subject. Old links into the README lead to its table of pages.
- A goal whose `backend` names a terminal that does not exist no longer stops `run`, `start` and `tick` for the whole queue. It is parked when its turn comes, and the others go on. If it is running already, it stays as it is until you repair the name or it times out, and `continue` refuses meanwhile, so that no second agent starts beside its worker. `add`, `adopt` and `check` refuse such a name as before, with another message: `there is no terminal called ...`.

### Fixed

- If you move or remove `.pefleet` while the daemon runs, what the daemon still writes to its log and its history no longer creates the directory again.
- On Herdr, pefleet no longer types a request into the shell of a worker whose agent ends right after its start. Herdr can call such an agent ready while it is still starting, and the shell then ran every line of the request as a command. pefleet now types only if the agent is in the foreground and reads its terminal. It asks `ps` and `stty` for that, and types nothing if they do not work.
- If the agent of a worker has ended, the reason for the park says so and has its last words, such as an error about an argument. Before, it said that the prompt was sent twice, or only `timeout`.
- If the queue cannot be written, for example because the disk is full, the goals go on by themselves once it can be. Until now, a goal that was being launched at that moment stayed `launching`, and kept its slot and its resources. You are notified once, and the log says it once and not in every round.
- If pefleet cannot remove its lock of the queue, for example on a full disk, it tries again. Until now, the lock stayed without an owner, and no goal went on until a person removed it.
- When an errand did not fix a problem, `list` shows only the first line of the request, and no longer nearly the whole text. That is in `queue.json` now, as `request` under `watching`.

## 0.7.0 - 2026-12-14

### What you have to do

- **If you have an Intel Mac, build pefleet from source from now on.** There are no more archives for Intel Macs, and `brew install` ends there with a message that says so. `cargo build --release` should still work, but nobody tests it there. [The README](README.md#install) has the steps. An installed 0.6.0 goes on working, and a current Homebrew leaves it alone in `brew upgrade`. If you have an older version, you can still get the archive of 0.6.0 from the [releases](https://github.com/kadoppe/pefleet/releases/tag/v0.6.0). Nothing changes for Macs with Apple silicon and for Linux.
- **Restart the daemon after the update** before you let a gate open by itself. An older one does not ask conditions.
- **If a program of yours reads `pefleet gates`,** for example an adapter for a review tool, and you let gates open by themselves, let it leave out goals whose `conditions.state` is `due` or `asking`. `examples/verdict-adapter.sh` shows how. Without `approve_if` in a pipeline, nothing changes.
- **Goals start in another order,** also with your own pipelines. No goal takes a resource any more that a goal ahead of it needs, see "Who goes first" in the README. A goal under way can therefore become `waiting` between two steps to let another one pass.
- **Scripts that read `pefleet next` or `(ready)` in `pefleet list`** get fewer goals. `next` leaves out goals that have to let another one pass. `(ready)` now means that the next round starts the goal. Where only a slot is missing, `list` shows `slot`, and where a goal ahead needs the resource, `turn:ID`.
- **To let approved goals land without waiting for a slot,** restart the daemon. Goals that are in the queue already have a copy of their steps: stop the daemon, add `"past_limit": true` to their step `land` in `queue.json`, run `pefleet check`, and start it again. Copies of the shipped pipelines and pipelines of your own need the key too. Without it, they go on working as before, apart from the order.
- **A `PEFLEET_NOTIFY` that takes longer than 5 seconds is cut off.** If yours can take longer, let it do its work in the background. What it leaves running there goes on.
- **The directory of your queue must not become part of the repository while the daemon runs either.** If a pull or the landing of a goal does that, the daemon starts nothing more with the files in it, sends one notification and ends. The goals wait. `pefleet check` says what you can do. After that, look into the directory, and start the daemon again.

### Added

- A project can bring rules, prompts, pipelines, checks, a setup and some settings for everybody, in `.pefleet-project` on its base branch. pefleet uses them only after you have looked at them with `pefleet allow`, and goes on with that version until you allow another one. If a project adds the directory, `add`, `start` and other commands that start work stop until you have decided. `PEFLEET_PROJECT=0` ignores it. See "Sharing with a team" in the README.
- `pefleet start` runs the daemon in the background, so it no longer needs a window. It goes on when you close the terminal. `run` still runs it in the foreground.
- `list` says on the standard error if no daemon runs although there is something to do. The table stays the same.
- The log says where pefleet crashed, and when the daemon was stopped. Before, the place of a crash was only on the screen, and the end nowhere.
- `pefleet extension run` tries a check or a watcher without a goal, and says what pefleet would do with its answer. With `--goal`, it uses the worktree of a goal and a copy of its state directory. Nothing in pefleet changes, but the program itself runs for real.
- A check or watcher that changes something can say so: `# pefleet-changes: sends a mail`. `extension run` then refuses it without `--for-real`. `trunk/land` and `github/pr` have this line. If you have your own copy of one of them, add it.
- The lines `# pefleet-needs:` and `# pefleet-changes:` may be indented, and the blank after `#` may be missing.
- **A gate can open by itself** if conditions of your choice agree: `"approve_if": ["gate/docs"]`. In every other case it waits for you as before. No shipped pipeline uses this. Read "Gates that open by themselves" in the README first: it begins with what can go wrong, and it is no protection against a hostile agent.
- Two conditions come with pefleet. `gate/docs` agrees if only documents have changed, and `gate/small` if only a few lines have. Name the paths that you always want to see in `PEFLEET_GATE_PROTECTED`. You can also write conditions of your own.
- `add --ask-person`, `adopt --ask-person` and `pefleet ask-person <id>... | --all` keep all gates of a goal for you. `PEFLEET_APPROVE_IF=0` does so for everything.
- `pefleet opened` shows which gates have opened without you, also for goals that you have removed since. There is no notification for them. `wait` has the new event `opened`.
- Checks get `PEFLEET_STEP_APPROVED_BY`, which says whether a person, a verdict or conditions opened the last gate. After conditions, `trunk/land` asks you about every resolved conflict that does more than keep what both sides did.
- pefleet keeps a history of all goals, also of removed ones, in `.pefleet/history.jsonl`. No command shows it yet. It begins with this version, so restart the daemon after the update. What an older daemon does is missing there.
- The last step of a pipeline can have `past_limit`. It then begins although `PEFLEET_MAX_PARALLEL` goals run already, and before other goals. `land` in `full-trunk` and `quick-trunk` has it, so an approved goal lands as soon as `suite` and `land` are free.
- A plugin for Claude Code with two skills, for the agent that you talk to: `add-goals` turns a wish into goals, and `operate` looks after a queue. Install it with `claude plugin install pefleet --marketplace https://github.com/kadoppe/pefleet.git`.
- Workers can run in tmux 3.2 or later, with Claude Code 2.1.335 or later: `PEFLEET_BACKEND=tmux`, or `add --backend tmux` for one goal. Herdr stays the default. Restart the daemon after the update: an older one parks such goals.
- `pefleet times --tokens` shows the tokens that goals have used, with those of subagents, and with an ID for each step. New input, input written to the cache, input from the cache and output are apart, and `--json` also keeps the models apart. The numbers are a lower bound: what Claude Code does for itself, such as titles and parts of the compaction, is not in its transcript. Restart the daemon after the update. Goals that are under way now are incomplete.
- `pefleet urgent ID` puts a goal first. It comes before all others in line, and one such goal at a time also starts although `PEFLEET_MAX_PARALLEL` goals run already. The command says what the goal still waits for. `--off` takes the mark back, and it ends when the goal is done. Restart the daemon after the update, because an older one ignores the mark.

### Changed

- You can close the Herdr pane in which you started the daemon with `pefleet start`. It should also work to start it outside of Herdr, but that has never been tried. If you use a named session of Herdr, set `HERDR_SESSION` there.
- `stop` waits until the daemon has ended, for up to 10 seconds. You can use `start` right after it.
- The daemon ends before its next round if `.pefleet` has been removed, moved or replaced. Before, it went on where nobody could find it, next to a new one.
- `wait` names `pefleet start` when no daemon runs.
- The request of the step `land` tells the worker that approved work needs no further review, and that what it notices after the tests goes into its notes. Other goals had to wait for such reviews, and for another run of all tests after them.
- A terminal that does not answer does not count as a worker that is gone any more. The goal stays as it is and no second agent starts in its worktree, until the terminal answers or the goal times out. `continue` refuses meanwhile, and a launch parks its goal. Before, one failed call was enough to park a goal, and `continue` could then start an agent beside the one that still ran.
- A call to the terminal that hangs does not hold up the other goals for good. It is cut off after 5 seconds, or after 2 minutes if it starts something or types a request.
- The daemon waits while another git command changes the main checkout, such as a pull or a `git commit -a` whose editor is open. After a minute, it tells you.
- `pefleet stop` works without `PEFLEET_HOME` if your `.pefleet` is part of the repository, unless git tracks `daemon.pid` or `daemon.lock` in it or the directory itself as a link or a submodule.
- The first `pefleet wait` says on the standard error that it shows what waits already, and that from now on `wait` ends only when something new happens.

### Fixed

- A daemon that was killed no longer counts as running when another program has got its process number. `stop` would have ended that program. This does not hold yet for a daemon of 0.6.0 or older. If `start` says that such a daemon runs and it does not, remove the file that it names.
- A busy worker whose model takes long to answer no longer counts as stalled after `PEFLEET_STALL_SECS`, 5 minutes by default. It may wait as long as for a command, `PEFLEET_STALL_COMMAND_SECS`, and `list` says `waiting for the model`. This needs Claude Code 2.1.300 or later.

## 0.6.0 - 2026-12-13

### What you have to do

- **A `.pefleet` that is part of the repository is no longer used.** pefleet runs programs from this directory, so with every clone and pull, somebody else could have chosen what runs on your machine. If git tracks anything in it, every command now stops and says what you can do. The same goes for a directory that `git config pefleet.home` names. If `.pefleet/` is in your `.gitignore` and you never added a file of it with force, nothing changes. Otherwise, choose one of these:
  - Keep your queue elsewhere: stop the daemon, move or copy the directory out of the repository, and name the new place with `git config pefleet.home DIR`.
  - Take it out of git with the command in the message, put `.pefleet/` into `.gitignore`, and commit both. Your files stay for now, but make a copy first: git overwrites and deletes them when you switch to an older branch that still has them and back. It also deletes the files of others when they pull this commit.
  - Go on as before, from the top of the main checkout: `PEFLEET_HOME=/path/to/.pefleet pefleet ...`. Read what is in the directory first, and again when a pull has changed it.
- **If a daemon is running during the update** and your `.pefleet` is tracked, `pefleet stop` needs `PEFLEET_HOME` as well.
- **This is the last version for Intel Macs.** Later ones come only for Macs with Apple silicon and for Linux. This version goes on working on an Intel Mac, and you can build later ones yourself, untested.

### Added

- `pefleet doctor` says what is missing for a goal to run here, and how to repair it: the terminal, the agent, git, something to start from, the programs that checks need, settings and queue. It changes nothing and ends with 1 if something would stop a goal. `init` names it in a second line of its output.
- A check or watcher can name the programs it needs for `doctor`: `# pefleet-needs: jq gh`.
- `pefleet orchestrate` starts the session of Claude Code in which you talk about the queue, or resumes it. The session and its tab have a name that you can find, such as `pefleet: my-project`, and there is one for each queue.

## 0.5.0 - 2026-12-13

### What you have to do

- **A check must not commit any more**, because its answer stands for the commit at which the checks began. If you have one that does, let the worker make the commit. Otherwise its goal is parked.
- **The pipelines have new names.** `overnight` is now `full-pr`, and `quick` is now `quick-pr`. The old names no longer work, so change scripts and aliases that use them. Goals that are already in the queue are not affected. Restart the daemon after the update: while an old one runs, `add` still sees the old names.
- **`quick-pr` ends with a gate.** Its pull request is watched for conflicts and failed checks like those of `full-pr`, and the goal is done only when you approve it. Goals that wait for it with `--after` wait for that too, and the daemon keeps running until then.
- **A `.pefleet` in a subdirectory or in another worktree is no longer used by itself.** If you run pefleet at the top of the main checkout, or with `PEFLEET_HOME`, your queue stays where it is. Otherwise pefleet uses the one in the main checkout, and says so if there is another in the current directory or above it. If there is none in the main checkout, every command then stops and names the ways to go on: `git config pefleet.home sub/.pefleet` for the whole repository, or `PEFLEET_HOME`.
- **In a bare repository, and in a linked worktree of one with `--separate-git-dir`,** set `git config pefleet.home` to an absolute path.
- **A goal that you add without `--cwd` starts at the top of the main checkout,** and from what is checked out there, also if you are in a subdirectory or another worktree. For a subdirectory, use `--cwd .`. With `PEFLEET_WORKTREE=0`, the worker changes the files of the main checkout.
- **Relative paths in settings and in the `cwd` of old goals** start at the main checkout, which matters if your `.pefleet` is in a subdirectory.
- **`check` prints `OK: ` and the directory with the state,** no longer only `OK`.

### Added

- One queue for the whole repository, from every subdirectory and worktree. Another place can be set with `git config pefleet.home`. A wrapper script that only finds the place is no longer needed, and one that sets `PEFLEET_HOME` goes on working.
- A setup command gets `PEFLEET_HOME`, also if it is not set in the environment.
- The pipelines `full-trunk` and `quick-trunk`, for work without pull requests. They run all tests before you review, and after your approval they put the work on your local branch. They never push. The README says what happens to your checkout.
- The checks `suite/ran`, `trunk/merged` and `trunk/land`, which these pipelines use.
- Checks get `PEFLEET_GOAL_TARGET`, `PEFLEET_GOAL_STATUS` and `PEFLEET_STEP_COMMIT`.
- If a check passes and prints something, the first line goes to the log.
- `add` and `adopt` name the pipelines that exist if they do not know the one you asked for.
- `done`, `reset` and `reject` warn when they free resources while the worker of the goal is still busy.
- `pefleet times` shows how long goals have spent working, waiting for their turn, parked, at gates and on errands. With an ID, it does so for each step. `--json` is for other programs. Restart the daemon after the update: the times of goals that an older one moves are incomplete, and so are those of goals that are under way now.
- `list` says how long a goal has been waiting at a gate.
- `pefleet wait` ends as soon as something needs attention, such as a goal at a gate, a parked one or a daemon that is gone, and prints what is new since the last call. With it, an agent that looks after a queue needs no script that follows the log. `--json` is for other programs.

### Changed

- The request that comes with pefleet for the step `impl` asks the worker to run only the affected tests while it works, and everything once at the end. This one and the one for `verify` also ask it not to prove more than somebody needs to know.
- The answer of a check counts only if the branch and the worktree are still at the commit at which the checks began. Otherwise the checks begin again in the next round, and the third time the goal is parked.
- After a check that cannot tell yet (exit code 30), the next round asks only this check again, and not the ones before it.
- `done` and `reset` during a check still take effect at once, but the goal keeps its resources and does not start again until the program of the check has ended. Until then, `rm`, `clean`, `continue` and `accept` refuse the goal.
- `accept` refuses a goal whose step has checks while another goal holds the resources of that step. This can happen only with `PEFLEET_PARK_HOLDS=0`.
- A worker that asks for a human decision while its result is checked stops the goal, even if the check passes.
- If pefleet is killed while a check runs, the next one waits until the check has ended, and then runs it again. Before, both could run at the same time.

### Fixed

- Commands in messages, such as `Stop with: pefleet stop`, begin with `PEFLEET_HOME=...` if that is set. They work when you copy them.
- What a relative `--cwd` of `add` means no longer depends on where the daemon was started.
- `help` works with a broken `pefleet.conf`.
- A goal that moves on to a gate with `hold` no longer takes resources that another goal has by now. This could happen after a gate without `hold`, or after `accept` with `PEFLEET_PARK_HOLDS=0`. It now stops at the gate without them, and the log, the notification and `list` say so.
- A goal with `after: ["a@step"]` no longer starts from a commit from before a rejection, if `a` was sent back and then marked as `done` before it reached the step again. It starts from the end of the branch of `a`.
- A goal that has no branch to aim at when its worktree is created, for example because of a detached HEAD, no longer gets one at a later step from whatever is checked out by then.
- `--after` and `--resources` add up when they are repeated. Until now the last one silently replaced the others, so `add c "…" --after a --after b` waited only for `b`. Any other option of `add`, `adopt` and `reject` that takes one value is refused if it is given twice.
- `clean` no longer removes a worktree whose `HEAD` is detached at a commit that no branch, remote-tracking branch or tag contains. That commit was lost before.
- `clean` finishes its work if pefleet ended in the middle of an earlier one. Before, it refused every time, because the worktree was already gone, and the worker's place was never closed.

## 0.4.0 - 2026-12-13

pefleet is a program in Rust now, and the bash script `pefleet.sh` is gone. Commands, settings, `queue.json` and everything else in `.pefleet` work as before.

### Changing over from `pefleet.sh`

1. Install pefleet. The README says how. Run `pefleet list` in the directory where you run pefleet. If it says `invalid`, followed by the name of a setting, repair that one first: a setting that has to be a number and is none, such as `PEFLEET_STALL_SECS=5m`, now stops every command.
2. Run `pefleet stop` there. It stops the daemon of `pefleet.sh` too. Workers go on, and the queue stays as it is.
3. Run `pefleet run` there. It goes on with the same `.pefleet`, with goals in any state. If it says `already running`, the old daemon is still finishing the setup or the launch of a goal. Try again a little later.

Also look at these:

- **Whatever calls or links `pefleet.sh` by its path breaks:** aliases, scripts, scheduled jobs, adapters for verdicts. Let them call `pefleet`. There is no script with the old name that passes calls on.
- Do not go on using an old copy of `pefleet.sh` on the same queue. It can take away a lock that is in use, and a change to the queue is then lost.
- `pefleet.conf` runs in a process of its own. Variables count as before, and exported ones reach the programs that pefleet calls. Functions, `cd`, `umask` and traps no longer have an effect on pefleet, and what the file prints goes to the standard error.
- Programs that pefleet calls, such as `git`, get no terminal and no standard input. A git hook or a signature that asks for something in the terminal cannot work there.
- `.pefleet/snapshots` is not used any more. You can delete it once the old daemon has ended.

### Added

- Installation with Homebrew, and archives for macOS and Linux.
- `pefleet --version`.

### Changed

- pefleet itself no longer needs jq. The checks and watchers that come with it still do.
- A running daemon keeps the prompts, pipelines, checks and watchers that came with pefleet as they were when it started, in `.pefleet/shipped`. An update no longer disturbs it, and an edit of the shipped files does not reach it. Your own files in `.pefleet` are still read when they are needed.
- A queue that cannot be read, or that has a value of the wrong type, stops nearly every command with a message that names the place. `check` reports it too.
- A missing argument or value is explained, in place of an error message of bash.
- `*` in the arguments for the agent is no longer replaced by file names.
- `stop` and Ctrl-C end a setup that is running. The next `run` parks the goal, and `continue` runs the setup again. Before, `stop` took effect only after the setup and the launch.
- The first Ctrl-C lets a prompt that is being sent arrive. A second one ends pefleet at once.
- The lines with "crashed" in the log name the reason.

### Fixed

- `done` and `reset` during the launch of a goal are no longer overwritten by the result of the launch.
- `add` no longer says `Added` if the queue could not be written.
- Two processes that find the lock of a dead one at the same moment no longer take it from each other.
- A verdict stays where it is while the queue cannot be read or written. It used to end up in `verdicts/ignored/`.
- A check, watcher or setup that was cut off because pefleet was told to stop no longer counts as failed.
- The log no longer reports a crash if a goal was only parked because its next step could not begin.

## 0.3.0 - 2026-12-13

Restart the daemon after the update. An old one does not know the new keys in the queue.

### Added

- Watchers look after a goal that waits at a gate, or is done and not cleaned up yet. If they find something to fix, the worker gets an errand, and the goal goes on waiting. See `watch` and `watch_checks` for gates, `PEFLEET_WATCH_SECS` and `PEFLEET_MAX_ERRANDS`.
- The watchers `github/conflicts` and `github/ci`, for pull requests with conflicts or failed checks. The gate of the pipeline `overnight` uses both.
- `adopt` takes over work that was started without pefleet, with its branch, worktree and running agent.

### Changed

- The daemon keeps running while a done goal is watched. `clean` ends that.
- The check `github/pr` accepts pull requests that you have closed during an errand.
- A goal keeps its worktree as long as that exists, even if the setting for the place changes.

## 0.2.1 - 2026-12-13

### Changed

- Herdr lists the workspaces of workers under their repository.

## 0.2.0 - 2026-12-13

The first version with a number.

### Added

- Goals with dependencies and resources, each in its own git worktree, with a worker in Herdr or Rex.
- Steps and gates, with `approve`, `reject`, and verdicts from other tools.
- Pipelines, with `overnight` and `quick` to begin with. Requests from prompt files, and rules for every step.
- Checks that decide whether a step is complete. Four come with pefleet: for reviews, splits, pull requests and screenshots.
- Detection of workers that stall, also while a command or another agent runs in the background.

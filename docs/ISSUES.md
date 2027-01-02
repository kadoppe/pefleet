# Goals from issues

Work often begins as an issue. With a **tracker**, pefleet can tell you which issues are ready to become goals, and notes which ones already did:

```console
$ pefleet issues
https://github.com/owner/repository/issues/67  taken by umlauts (running)  The search does not find umlauts
https://github.com/owner/repository/issues/70  accepted by ada              A shorter form of the list
https://github.com/owner/repository/issues/71  not accepted                 bob (github:1002) has changed the text after it was accepted, or less than 10 minutes before. Read it and accept it again

$ pefleet add short-list "$(cat brief.md)" --pipeline default --from https://github.com/owner/repository/issues/70
Added short-list, from https://github.com/owner/repository/issues/70
```

For manual intake you or your agent write the prompt. [Automatic intake](#start-implementation-from-planned) is off by default. Intake only reads. [Project updates](#mirror-progress-to-a-project) need separate permission. As long as `PEFLEET_TRACKER` is empty, there are no issues for pefleet, and nothing else changes.

## Switching it on

For Linear, see [Preview Linear issues](#preview-linear-issues). For GitHub, you need the GitHub CLI with a login. Put this into `pefleet.conf`:

```bash
PEFLEET_TRACKER=tracker/github
PEFLEET_TRACKER_PEOPLE="github:1001 github:1002"   # whose issues count
PEFLEET_GITHUB_ISSUES=owner/repository
```

| Variable | Default | Meaning |
|---|---|---|
| `PEFLEET_TRACKER` | empty | The [tracker](#another-tracker): an extension. `tracker/github` comes with pefleet |
| `PEFLEET_TRACKER_PEOPLE` | empty | The IDs of the people whose issues count, separated by blanks. **Empty means nobody** |
| `PEFLEET_ISSUE_CHECK` | `issue/form` | The program that says [what an issue lacks](#what-an-issue-should-say) when you make a goal from it. `0` switches it off |
| `PEFLEET_GITHUB_ISSUES` | empty | The repository with the issues, or `host/owner/repository` if it is not on github.com. Addresses of other repositories are refused |
| `PEFLEET_GITHUB_ACCEPTED` | `accepted` | The label that says that an issue is accepted |
| `PEFLEET_GITHUB_CONFIG` | empty | The `GH_CONFIG_DIR` of another account to ask with. Empty means the usual login |

People are named by ID, because a login can be changed, and somebody else can then take the old one. To find yours, run `gh api user --jq '"github:\(.id)"'`. `pefleet doctor` says if the program, what it needs or the list of people is missing. It does not know the settings that begin with `PEFLEET_GITHUB`, so run `pefleet issues` once to see whether those are right. A project [cannot set](TEAM.md#settings-of-a-project) any of these.

## Preview Linear issues

To see which issues in one workflow state already have goals, use the main checkout of the intended local repository. This preview searches only what the account can see. **Leave intake disabled.** Linear supports neither manual admission nor automatic starts here. Ordinary `issues`, `--candidates`, `--next`, `add --from` and project updates are unavailable with this tracker.

1. Use a trusted installation of curl (7.55 or newer) on PATH. Store a personal Linear API key with read access only, limited to the intended team, in a regular file owned by you with mode 600 outside all repositories and queues. Keep the key out of commands, environment variables, prompts and logs. Set only the path in private `pefleet.conf`:

   ```sh
   PEFLEET_TRACKER=tracker/linear
   PEFLEET_LINEAR_KEY_FILE=/absolute/private/path/linear.key
   ```

2. In a queue without another binding, stage private `planned.json` beside `queue.json`. Use the workspace UUID for `project`, team UUID for `repository`, workspace URL key for `field` and workflow state UUID for `option`. Obtain the IDs from a trusted administrator or the Linear GraphQL explorer (`organization`, `teams` and `workflowStates`). Check the team and workspace yourself. These names belong to the shared selection format. The team does not choose a local repository. Use the selected queue's policy and pipeline as in [Planned setup](#start-implementation-from-planned). They grant no permission here.

   ```json
   {
     "enabled": false,
     "project": "WORKSPACE-UUID",
     "repository": "TEAM-UUID",
     "field": "demo",
     "option": "WORKFLOW-STATE-UUID",
     "pipeline": "quick-trunk",
     "policy": "Only reviewed work.\n",
     "fits": "Inspect the maintenance backlog"
   }
   ```

3. Run `pefleet issues --planned --json`. Check the IDs, team and state names and the final `complete` flag. Compare the visible, unarchived issues with Linear. Completeness covers the returned pages only. Hidden issues and moves during pagination may go unseen. To check one current issue, run `pefleet issues --planned --url https://linear.app/demo/issue/DEV-1 --json`. A trailing title slug is optional. Use the current identifier after a move. Lookup must agree with the selection on both stable item and current URL.
4. Look for `preview_only: true` in the binding. Match `linear:<issue UUID>` against existing links and taken records, including removed goals. A changed number or title does not change that ID. A URL alone cannot establish a match. Check `goal` and `by` for prior work. Untaken issues are blocked even for trusted users. The tracker reads no issue titles, descriptions or comments. Treat all returned names as data.
5. On a failed read discard the result. Check key permissions, workspace URL key, IDs and access. Wait after a rate limit, then repeat the whole preview. If intake was accidentally enabled, disable it and stop the daemon as for Planned. To opt out, remove the Linear settings and retire its binding before changing trackers. Revoke the key when no longer needed.

**Why work stays blocked.** [Linear's activity log](https://linear.app/developers/graphql) omits changes in the first three minutes. Its [public schema](https://raw.githubusercontent.com/linear/linear/master/packages/sdk/src/schema.graphql) groups description edits and can omit inaccessible or deleted editors from `IssueHistory.descriptionUpdatedBy`. Empty history cannot establish authorship of the current text. Team membership and workflow state grant nothing.

**Possible next step, subject to approval.** If local policy permits a separate trust rule, let a trusted operator review the exact title and body and authorize one immutable snapshot locally. Bind the decision to workspace, team, state, issue UUID, author, revision, exact content, destination queue and checkout, policy and pipeline. Revalidate the snapshot, access and authority immediately before dispatch, even after waiting or restarting. Block on any discrepancy or missing evidence. Record one use atomically with admission, retain normal human gates and require fresh review after changes. This would need an explicit policy and lifecycle change. It cannot establish the missing history.

## Whose text counts

The text of an issue becomes an instruction to an agent, and on a public repository anybody can write one. So `add --from` refuses an issue unless one of these holds:

- **It is accepted:** it has the label, and whoever has set the label last is in `PEFLEET_TRACKER_PEOPLE`. Everybody else who has changed the text or the title did so at least 10 minutes before that. A later change could be one that the person did not see, because the page was already open.
- **Nobody else has touched it:** its author is in `PEFLEET_TRACKER_PEOPLE`, and so is everybody who has changed its text or title. Then it needs no label.

A closed issue is always refused. Comments are not looked at: they do not count as accepted, and a worker is told not to work from them.

pefleet looks at the issue when you call `add`. It does not compare your prompt with the issue, and does not look again later. So write the prompt from the text as it is then. The request to the worker names the address of the issue, and says to work from the request and not from the page.

**What this does not cover:** a program that uses the login of somebody in `PEFLEET_TRACKER_PEOPLE` can set the label in their name. If your agents work with your login, only their permissions keep them from that.

## Split independent outcomes before intake

Suppose the parent asks for a terminal dashboard and a browser dashboard. Each can ship on its own. Keep the implementation and tests for each dashboard together.

1. **Operator or personal agent, before Planned.** Check the actual GitHub sub-issues under the parent, existing takers, open changes and landed evidence. A title, checklist or issue number cannot establish a relationship. If the terminal dashboard already landed, keep its commit and test evidence with the parent's history. Split only the browser work that remains. Keep private evidence in the parent goal notes.
2. **Operator.** Reuse matching sub-issues. Create and link any missing independent outcomes in GitHub with separate authorization. Keep the umbrella out of Planned. Check each child's repository, scope, trust, acceptance and policy separately. Parent consent does not transfer. Check for overlapping work before placing each authorized child in Planned. If the parent is already running, resolve overlap first.
3. **Daemon.** Normal Planned intake admits each eligible untaken child under its own stable item. Do not also add it manually or schedule the parent for the same work. The optional mirror only changes the configured field on an existing entry. It never reads a hierarchy into the queue, creates links or issues, posts evidence, closes issues or schedules follow-ups.

A completed child can reach Done while a tracked parent stays Building. Review is for a real decision. At an existing parent review for distinct integration work, verify the entire parent against the delivered results, including older slices. No count of finished goals or children establishes completion. If there is no parent goal or gate, the operator reviews the evidence and moves the parent by hand. Do not start duplicate work to obtain a gate.

## Start implementation from Planned

When you move an issue to Planned, the next scan can start a worker. **Enabling this also asks for every eligible issue already there.** Anyone who can change that field can schedule work and occupy your workers. Restrict board access accordingly. The [author and acceptance rules](#whose-text-counts) still apply, including later edits. Filing permission stays separate.

1. Configure [the tracker](#switching-it-on) and the trusted IDs in your own queue. Use the main checkout of the intended repository, worktrees enabled, and a gh account with read access to the whole project and its issues. The tracker writes nothing to GitHub.
2. Read your [policy](OPERATING.md#a-policy-for-new-goals) and decide whether it allows this entire class of work. If you need to judge each issue separately, leave intake off. Check the effective prompts, checks, agent permissions and review settings. Use `quick-trunk` or a local copy with the same steps that only adds checks, resources or a review requirement. The worker starts with implementation. The suite and a human review still come before local landing. Intake sets `--ask-person` and gives no authority to publish, push or release. Keep programs that can write verdicts under your control.
3. Stage a private regular file `planned.json` beside `queue.json`. Use the repository node ID of the configured host and owner/repo, the ProjectV2 node ID, the single-select field ID and its Planned option ID. Ask gh GraphQL with the header `X-Github-Next-Global-ID: 1`. For example, for an organization project, replace the names and project number below. For a personal project use `user` in place of `organization`.

```sh
gh api graphql -H 'X-Github-Next-Global-ID: 1' -f query='query {
  repository(owner:"OWNER",name:"REPO"){id nameWithOwner}
  organization(login:"ORG"){projectV2(number:1){id title field(name:"Status"){
    ... on ProjectV2SingleSelectField{id name options{id name}}
  }}}
}'
```

All keys are required. Copy the exact text of a nonempty `policy.md`, including the final newline if present. Supply your own reason for this class. The URL is appended to it for each goal. A policy change blocks intake until you review and renew the binding.

```json
{
  "enabled": false,
  "project": "PVT_example",
  "repository": "R_example",
  "field": "PVTSSF_example",
  "option": "abcd1234",
  "pipeline": "quick-trunk",
  "policy": "Implement approved maintenance in this repository.\n",
  "fits": "We reserve Planned for maintenance selected by the owners"
}
```

4. Run `pefleet issues --planned` or `pefleet issues --planned --json`. Both read the live board even with the switch off. They write no goals, reports or cards. Compare the binding, names and **whole backlog** with the board. [Read the preview](#read-the-planned-preview) before deciding whether to proceed. A running daemon can still act independently.
5. Stop an existing daemon once, away from launches, and wait for it to end. Set `enabled` to true and run `pefleet start` once. Check `pefleet list`, `pefleet inbox --here` and `planned-report.json` in the queue home. The daemon reads every page at startup and about every five minutes, even when idle. After an outage or restart it starts from page one. A move reversed between scans can go unseen.

### Read the Planned preview

Suppose entry 1 is a trusted open issue titled “Broken”. It reports a missing greeting in `hello.txt`. Only **Done when** is empty. With intake disabled and an issue check configured, `pefleet issues --planned` can show this line (shortened).

```text
1 x:i1 https://x.invalid/1 issue eligible (provisional) broken  Checked selection, history, policy, current open issue, trust, proposed goal. Project issue check deferred. …
```

The preview has neither verified the criteria nor run the project's program. The shipped `issue/form` would advise filling in **Done when**. That still allows the daemon to add `broken`. A project check that requires verification criteria can veto the same issue. If you require them, leave intake off until the project enforces that rule. For this issue you could specify that opening `hello.txt` must show the greeting. If intake is separately authorized, match `x:i1` in `planned-report.json` to the queue's taken record and check the actual goal in `pefleet list`. A pending goal may still be waiting for resources.

The preview uses the settings of this invocation. The binding header includes `daemon_settings_compared: false`. A running daemon keeps its startup settings. If you changed the issue check since then, the daemon may still use the old check or have it switched off. Never rely on a new veto until the operator has restarted the daemon with the reviewed settings.

For scripts, `--json` gives the binding, one entry per item and an end record. Adding `--url URL` filters after scanning the whole selection. Check the exit status, binding, stable item, `complete: true` and a null end `problem`. An incomplete listing or configuration failure gives a nonzero exit. Completeness alone says nothing about admission. Each preview entry keeps its `state` and adds `eligibility`. For the example, that object is

```json
{
  "status": "provisional",
  "checked": ["selection", "history", "policy", "current_issue", "trust", "goal"],
  "issue_check": "deferred",
  "deferred": ["issue_check", "fresh_issue", "local_recheck", "queue_add"],
  "may_block": ["veto", "check_unavailable", "issue_changed_or_unverified", "local_change", "add_refused"]
}
```

- `checked` lists successful steps toward first admission. In order these cover an unambiguous selection, free queue history, the owner's policy binding and reason, current membership and an open issue, trusted text including edits, and preparation of a proposed name, request and pipeline. The policy check cannot judge whether the work fits.
- Only `state: eligible` has `status: provisional`. A deferred program can veto or fail to give a usable answer. Even a missing program is deferred because preview never tries it. With the check switched off, `issue_check` is `off`, `deferred` omits `issue_check` and `may_block` omits `veto` and `check_unavailable`.
- The remaining checks still apply. A changed or unverifiable issue, selection or trust can stop the fresh read. Local settings, pipeline or name availability can change. The final queue add can fail or another goal can take the issue first.
- Unknown entries and failed checks give `blocked`. Taken, closed and out-of-scope entries give `not_candidate`. Both report only the steps passed, `issue_check: not_reached` and empty remaining lists. Read the state, reason and takers. Older versions without `eligibility` give no assurance about deferred checks.

**How to recognize a goal.** For “A dashboard for the state of a queue”, expect a name like `dashboard-state-queue`. New goals use up to four words from the trusted title within the 29-character limit. If the name is busy, the next choices end in `-2`, `-3` and so on. With no usable ASCII words, a numeric address ending gives a name like `issue-42`. Otherwise the name uses a fingerprint of the item. The first line of the request shows a short, quoted title with unsafe characters and command lines filtered out. It can show text in other scripts. If nothing remains it shows the ID. Title words may appear in local branches and logs.

In preview and in the report, match entries by `item`. The `goal` of an eligible entry is a suggestion. A concurrent add, a changed title or a failed check can change the available names. For a taken item, `goal` is the first recorded ID and `by` lists all takers. A known older link can also supply an ID. Where none is known or proposed, `goal` is empty. Existing names, including `planned-` names, and stored requests stay as they were after an edit or restart.

**What reaches a worker.** For a new issue, the tracker checks the same project entry, selection, repository and issue again before and after the issue check. Missing trust, a veto or a failed check blocks automatic admission. Advisory findings allow work. The goal includes the admitted title, body, URL, author ID and item as quoted JSON data with fixed local implementation instructions. The encoded record is limited to 32 KiB. No comments are included. A prompt cannot sandbox an agent. Keep the normal permission limits. The issue link and goal enter the queue in one write, just as for `add --from`. Slots and resources can leave it pending. A remote change after the final read cannot undo that write. From then on use the queue to change or stop the work.

**Recovery.** The report records the latest scan time, entries, reasons and known takers. An incomplete read admits nothing and retains the previous complete inventory when available. Inspect foreign, archived, closed, draft and pull request entries there. Ambiguity, inaccessible items, trust failures or broken configuration need attention. The named inbox card `planned-intake` groups problems. An answer never authorizes work. Repair access or configuration, review the current text before renewing acceptance, or move unwanted entries out of Planned. The daemon retries. After a lost reply check the queue and preview. Even a cleaned or plan-only goal still counts. Never erase the taken record to retry. Existing unlinked manual work cannot be inferred from a title.

**Disable or reconfigure.** Stop the daemon once, wait for it to exit, set `enabled` to false, and start again to continue existing work. The last report is then historical. Close a stale card with `pefleet card --close planned-intake` only after checking its source. To change settings or IDs, stage and preview again before enabling. After a machine restart start the daemon once or use your [service manager](OPERATING.md#the-daemon).

## Mirror progress to a Project

For example, when a worker starts a fix, show Building in your existing Project. When you need to decide, show Review. Reject the fix and the entry returns to Building. Approve the whole fix and the entry stays in Building through landing, then moves to Done. The daemon checks for changes in the background. Brief states between checks can go unseen.

This is optional even with automatic intake. The tracker only reads. A separate shipped extension, `github/project-status`, can set one single-select field on an existing issue entry. It uses the tracker account and never requests more permissions. It cannot add an entry, comment, change a label, close an issue or change another field. Check your Project's own automations first. Anyone who can see the field can learn that work is under way or needs you. Trust only your own local programs and account. Anyone with the same credentials may be able to do more independently.

### Enable status updates

1. Use one queue for this repository and Project field. Configure the shipped `tracker/github` and [stage planned.json](#start-implementation-from-planned). For manual `add --from` alone leave intake disabled. Use a gh account that can see the whole Project. To update it the account must already have write access. In the query above add `viewer { id }` beside `repository`. Use node IDs with the same header. Pick four different options on that field. Their names can be local to your Project.
2. Beside `queue.json`, create a regular file `project-sync.json` owned by you with mode 0600. Copy the four selection values exactly from `planned.json`. Replace the sample host, repository, viewer ID and option IDs. Keep the writer as shown. Neither the project nor a goal can supply this grant.

```json
{
  "version": 1, "enabled": false, "writer": "github/project-status",
  "host": "github.com", "repo": "OWNER/REPO", "viewer": "U_example",
  "selection": {
    "project": "PVT_example", "repository": "R_example",
    "field": "PVTSSF_example", "option": "abcd1234"
  },
  "building": "b1234567", "review": "c1234567", "done": "d1234567"
}
```

3. Run `pefleet issues --project-sync` or `pefleet issues --project-sync --json`. Both read the live Project and simulate the next scan even when disabled. They write no receipts, reports, cards or goals. Check the binding and names, each entry's current and target option, goals, reason and skipped rows. JSON lines end with the count, completeness and any problem. An incomplete read fails. A running daemon can still act independently.
4. Away from launches, run `pefleet stop` and wait for exit. Set only `enabled` in `project-sync.json` to true and run `pefleet start`. Check `pefleet inbox --here` and `project-sync-report.json`. The daemon stays up when idle and checks again about every five minutes, sooner when work changes. After a restart it reads from page one.

### What counts as finished

An owner decision comes first, including a park, a dialog or a failure needing intervention. Waiting for a worker, resources, automatic checks or somebody else's review counts as Building. Any active goal takes precedence over old completions. The grouping key is the stable issue item. Names and numbers alone never identify the work.

Only when the reviewed commits cover **the entire linked issue**, including earlier pieces, use `pefleet approve ID --whole-issue` at the last gate. Finish the usual review first. The option requires committed work, no other unfinished goal on the issue and no review bypass. It grants no write access. Work after that gate must still finish normally. A new admission invalidates the confirmation. Identify the scope in that same review, for example “this slice only” or “all of child #42”. Ordinary approval finishes a slice without confirming the issue. A partial or uncertain result, a plan, a manual `done` or removal leaves tracked work in Building unless a real decision is pending. There is no extra approval round. Without a gate you can move it yourself. Done says nothing about release or issue closure.

Compare each requested result with current evidence from its intended environment. Local checks can settle a local result. If a necessary live observation is missing, stale or failed, keep the issue open and limit any approval to the demonstrated slice. Record the next step, owner and blocker in the goal notes. Neither approval nor publication verifies behavior. Apply this comparison again before proposing closure or marking a release point complete.

### Check open issues marked Done

Suppose search has shipped but export is still an open child of the same issue. Run `pefleet issues --project-done` on demand in the main checkout. Use the Project binding above, even with intake and sync disabled. The tracker only reads. Keep output private. It includes untrusted issue text. Each JSON line after the binding shows one open issue on Done, its stable item and entry, queue evidence, open children and reasons. Check the final `complete` flag and exit status. Inaccessible entries, a truncated child list or a failed read can leave gaps. Rerun from the beginning. Add `--notify` to put a summary of problems in inbox. An answer authorizes nothing.

For a release, run `pefleet issues --project-done --release v1.2.3`. This uses the same public release and changelog checks as the release receipt below. It requires a complete annotation including the reviewed commit. No comment is posted. Without a tag, release evidence is missing. Only if the owner explicitly permits closure before publication, use `--landed-only` instead. Both require a finished whole-issue review and its commit retained on the current GitHub default branch. Have those objects in a trusted complete checkout. A squash, a later edit to a changed path or a missing object can prevent verification.

Review each requirement against current title, body, comments, children, tests and landed changes. The last commit cannot prove every earlier piece still works. Check manual moves with the owner. A move alone, ordinary approval or removal never qualifies. For historical rows without whole-issue evidence, investigate manually and leave unresolved work open. There is no retroactive approval here.

To authorize **one** ready issue on github.com, use a single trusted queue with its default queue file and a fixed `GH_TOKEN` or `GITHUB_TOKEN` for the bound viewer. Leave `PEFLEET_GITHUB_CONFIG` empty. Never give a worker the token or permission to write approvals. Keep the queue home and its parents private.

1. Review the complete preview with the chosen release policy. Save just the exact `ready` JSON row you approved in `$PEFLEET_HOME/project-close.json`, owned by you, mode 600. This is separate permission to close that snapshot. Never pipe preview into approval.
2. Run the same preview command with `--approve-close github:ISSUE_NODE_ID` appended, using the exact item. The separate `github/project-close` helper checks the live issue and reserves the send. Remove the approval after use or to withdraw it before dispatch. Any changed evidence needs fresh review.
3. Check the row and the final problem. On a lost reply, repeat the command with the same queue. An already closed issue needs no action. An uncertain or reopened issue needs manual inspection. Keep every `project-close-*.sent` reservation, even after a crash. Never delete one to retry. Avoid concurrent edits or other writers, including release receipt closure. GitHub can still change between the last read and the write. Nothing automatically reopens or re-closes an issue.

### Why a landed change still says Building

With the mirror enabled, `pefleet inbox --here` shows the number of linked, idle Building entries from the last complete Project scan, even outside Planned. It gives the age of the observation. This line needs no reply and creates no gate. Check again with `pefleet issues --project-sync` before acting. A stopped daemon can leave an old report. A disabled mirror, a failed scan or an older report can leave no hint. A staged, disabled mirror still allows preview.

In the preview, look for the owner’s next check. In JSON lines and the daemon's private `project-sync-report.json`, an entry's `inspection.parts` lists each goal ID with its current status or saved outcome. Read `inspection.next` alongside `inspection.kind`.

| Kind | What the owner should check |
|---|---|
| `missing` | Recover missing history or inspect unfinished removals. A reused goal ID has room for only its latest outcome. Keep evidence from the other parts. |
| `plan` | Only plans are recorded. Look for actual implementation before requesting any work. |
| `unconfirmed` | Check each requirement against delivered work. A finished goal or an older whole review may cover only part of the current scope. |

The saved `inspections` map and preview summary list observed Building items by stable ID and URL. A proposed move can show the same advice before it counts. Historical Building entries are for inspection only. Resolve identity problems separately and respect manual moves. Repeated scans create no questions. Look for an existing child or open change covering a gap before considering a new task. Use Planned follow-up only for current members of that selection.

Suppose the data source landed and its goal was cleaned up. The dashboard might still need a view. Run `pefleet issues --project-sync` and find the issue by item and URL. Read the queue reason even on an `equal` row. In `--json`, `work.active` includes waiting work. When it is false and the target is Building, the queue has no active goal for this item and lacks confirmation of the entire scope. The final `complete` flag describes the scan.

For a cleaned goal, compare `work.evidence.removed` with `taken[ITEM].progress.removed` in the queue. An `unconfirmed` result alone proves neither a merge nor a gap. Check the issue against the landed commits, tests, later changes and any open work. Look in `pefleet inbox --here` for an existing decision. Cleanup creates no review. For an issue in the Planned selection, use the [read-only comparison](#continue-one-planned-issue) and check any existing inspection question.

Keep the evidence of each delivered part and identify any missing outcome before requesting more work. If everything is verified and the gate is gone, the owner can [move the entry manually](#manual-changes-recovery-and-disabling). This leaves the queue evidence intact. There is no retroactive approval. Never add a goal just to change the board.

### Manual changes, recovery and disabling

The first scan skips work already over. Current and new linked goals can claim a unique Planned entry. Once claimed, the exact entry stays pinned even after cleanup. A deleted entry is never recreated or replaced. A different status, even Planned again, suspends updates on that row. To resume return that same row to the `expected` value in preview. The board never confirms completion or permits another goal. The existing taken record still applies.

A last-minute edit can overlap the write because GitHub checks no previous value on assignment. For a manual change that must not overlap, stop the daemon and wait for it to exit. Check uncertain writes first. After an outage the daemon reads the row before retrying. Keep `project-sync-state.json` and `project-sync-started` together with your queue. Deleting them loses the history of manual moves. The `project-sync` inbox notice groups problems. Check the preview, access and original IDs, then let the daemon retry. An answer grants nothing.

To disable, run `pefleet stop`, wait for exit, set `enabled` to false in `project-sync.json` and run `pefleet start` for ordinary work. This leaves past moves, receipts and intake unchanged. Disable before downgrading. Older versions cannot keep the new completion evidence current.

## Continue one Planned issue

First [split independent deliverables](#split-independent-outcomes-before-intake). Use a continuation for unfinished work within one outcome. For example, a taken browser dashboard issue already has its data source but lacks the view. Keep or place that taken issue in the bound Planned selection. Ask the personal `add-goals` agent “What remains on Planned #42?” for a read-only comparison. To request work, say “Implement only the browser view on Planned #42 once if still missing. Leave the terminal view alone.”

Moving a mirrored entry back to Planned suspends writes. The move alone starts no repeat. After an authorized continuation is admitted, return the same entry to the preview's `expected` status to resume mirroring. If you cannot verify which entry to restore, leave it alone and check the history.

The agent checks each requested outcome against earlier goals including cleaned ones, the actual code and tests, decisions and pending changes. A removed goal has unknown status. A checkbox, board status and even a finished goal cannot establish delivery. An open change covering the view takes precedence over old completions. The agent reports the evidence and uncertainty and recommends one action with a check. Work already covered needs no add. Recurring jobs need separate arrangements.

**Only an explicit request starts a continuation.** For a clear authorized outcome the agent adds it directly. For a material choice it recommends one scope in inbox. A yes covers just that proposal once. The personal agent must be available to handle the reply and check again. Declining or withdrawing ends that suggestion. A missing or changed proposal needs fresh direction. The daemon never acts on suggestions. Leaving the issue in Planned, moving it back, editing it or reopening it never starts another goal. The usual first-time intake still applies to every eligible untaken entry.

### When a taken issue needs attention

Suppose an earlier goal delivered the dashboard data source and was cleaned up. The view might be missing. With intake enabled, the first complete scan after startup and each later scan checks previously taken issues too, even on an empty queue. Restart the daemon after upgrading. There is no migration or second service. A personal agent can be offline. The question and any answer wait in the ordinary inbox.

In `issues --planned` and `planned-report.json`, a taken issue keeps its takers. Read `follow_up.status` alongside them.

| Status | What to do |
|---|---|
| `active` or `parked` | Resolve existing work first, including pending goals, gates and errands. Look at the parked IDs. |
| `complete` | Inspect the finished whole review or the operator's local finding. Neither establishes release. A whole review has no issue revision, so edited issues need comparison. |
| `unknown` | Check each acceptance condition. This includes older records with no progress, ordinary completions, plans and missing history. |
| `remaining` | The operator found a gap and proposed a specific outcome. Check the existing question and latest decision. |
| `blocked` | Check the reason and the grouped intake notice. Resolve identity, access, history or decision problems before proceeding. |

For unresolved idle work, look for a named `pf-` question in `pefleet inbox --here`. The event `planned_follow_up` wakes a waiting operator once per notice revision. On takeover check the inbox even if the event has been read. A yes to the initial notice can request inspection only. The same notice can return when the row returns. A reply, manual closure, decline or deferral survives later scans. Check `disposition` and `until` in the report. A new admission creates a new history even if it reuses a name.

### Record the result of inspection

If the person already instructed you to implement one clear missing outcome, use the direct add below. There is no need to propose it again. For an investigation or a choice, the personal operator can run `pefleet card --planned URL FILE`. Use the private file rules below. Include `version` 1, the focused `snapshot`, `action`, `evidence`, `uncertainty` and `verify`. Give references and the smallest check that will settle any doubt. This command never adds work.

- `covered` records verified local coverage for this issue, admission, checkout and base. It leaves whole review and mirror state alone. `investigate` records an unresolved finding. Use it to reconcile an earlier decision only after checking what happened and receiving any necessary fresh direction.
- `child` sets the parent aside. Verify actual relationships and follow the separate authorization and intake steps above. pefleet cannot infer hierarchy from this tracker interface.
- `decline` or `defer` sets the question aside locally, even during a tracker outage with the matching saved snapshot. For a timed deferral add `until` as a future Unix time in seconds. The next eligible scan after that time asks for inspection only. Without a deadline wait for fresh direction.
- `propose` also needs the remaining three brief fields below, `fits` and a [card](OPERATING.md#writing-a-card) object under `card` with a yes or no question. Explain the reason, evidence, exclusions, risk and test in the person's language. The command appends the exact target and brief to the decision. Keep it short enough for a card and safe to show. It replaces the initial question under the same name. Take any waiting answer first.

For a proposal, take the answer once with `pefleet card --take NAME`. A fresh yes covers only this question. A second take, including `--again`, is refused. Recheck the original evidence and get a fresh focused snapshot. Its private `decision` includes the question, answers and saved finding. Use the six identical brief fields and policy reason with the current snapshot for add. Only the decision transition and suggested name can change. An unanswered proposal, a later answer, changed work or an observed departure from Planned prevents use of the old yes. A personal operator handles replies. No daemon acts on consent.

**Recovery.** Keep private `planned-follow-up-*.json` receipts in the queue home with the queue and cards. They can include the original private proposal snapshot. Keep them out of version control. After an interruption, check the card, list, state, taken generation, history and actual branch before retrying anything. For `attempting`, a lost reply or a taken answer, first establish whether the goal entered the queue or was cleaned up. Never replay the answer. For a suspended or stale proposal, check for later decisions, reconcile with a fresh finding and obtain new direction if scope or authority is uncertain. Preserve unread answers. Repair permissions or restore consistent records from backup if a receipt or card is damaged. Never clear taken history to force another try. Disabling intake leaves past reports and questions for inspection. A move between scans or a remote change after the final read may go unseen.

### Preview and select by hand

1. Use the main checkout with the [Planned binding](#start-implementation-from-planned). Run `pefleet issues --planned --json` and check the full selection. Then run `pefleet issues --planned --next URL --json` with the exact taken issue URL. Both previews work with intake disabled. The second emits one **private** object including the policy, current issue, main checkout commit, issue history, takers, current goal prompts, blockers and a suggested ID. Keep it outside version control. Neither preview runs the issue check or reserves work.
2. [Triage the issue](#triage-before-adding-a-goal). Check surviving briefs, history by ID and date, merged and reverted changes, current behavior, other branches and unlinked work. Check that the worker will use the code you reviewed. If the browser route is absent and the data source test passes, specify just the browser change. Resolve unknowns that affect this choice first.
3. Save a private regular JSON file owned by the queue owner (mode 600, at most 8 MiB). Replace the empty object below with the entire focused preview as read. All six texts are required. Their encoded brief fits in 32 KiB. The original issue size limit also applies. The worker receives the title, issue reference and scoped brief. Leave private records out of the texts.

```json
{
  "version": 1,
  "snapshot": {},
  "evidence": "Data source test passes. The browser route returns 404 and has no handler.",
  "remaining": "A browser view of the queue",
  "uncertainty": "Release status unknown",
  "scope": "Add a read-only browser view using existing queue data",
  "exclude": "Leave the data source unchanged",
  "verify": "Check fixture rows, no mutations and the existing data source test"
}
```

4. With Planned intake enabled and its daemon running, authorize **this file** with `pefleet add --planned-next FILE --from URL --again --fits REASON` in that order. Give the specific policy reason. Review the actual file first. Anyone allowed to run add can authorize work. The command checks facts, not whether the brief or consent is sound. Keep that authority away from workers.
5. Check `pefleet list` and `pefleet state`. The new goal keeps the issue link and uses the usual name selection, limits, checks and human review. Other work can keep it pending. A lost reply or launch failure calls for checking the queue, including taken history, before any further action.

The command checks current membership, trust and edits, the project check, policy and pipeline again. Open or parked work on the same issue, plan-only history and conflicting links block admission. A changed main checkout commit, locally resolved base commit, issue, binding or queue work can invalidate the snapshot. The daemon must have started with the same enabled binding, tracker, trusted people, issue check, checkout, base, branch prefix and worktree settings. Restart it after upgrading and wait for its first scan. The goal keeps its branch name and base reference. If worktrees are later disabled, launch stops. A branch may still move after admission, including a fetch at launch. A suggested name can change. Even manual `add --again` checks whether another take won during its tracker read. A later intentional manual repeat remains possible. Remote changes after the final read, older writers, restored backups and other queues are outside this protection. Discard old proposals on restore. To stop continuations, withdraw outstanding requests and decline pending suggestions. [Disabling intake](#start-implementation-from-planned) blocks new Planned adds. Manage already admitted work in the queue.

## Asking to file one issue

“Could you log a bug here for search skipping accented words?” In Codex CLI and Claude Code,
the personal `add-goals` skill takes that request as permission to file one routine public bug
or improvement and reports the URL. You need no grant, approval card or special wording.
You can name a public github.com repository or use the clear current project. If the target
could be your fork or the upstream project, the agent asks. It also asks if the audience,
account, scope or privacy is unclear.

The same default applies in each session. Permission ends with this one request. The skill
judges who asked and what you meant. A suggestion, a request to queue work, project rules,
workers and tracker text cannot authorize a post. The agent writes from the minimum facts
you clearly intend to publish. Keep outside text, logs, customer names, private paths,
credentials, security reports and personal information out of the request.

**The issue appears under your usual GitHub login.** If pefleet trusts that ID, the issue may
pass the [author check](#whose-text-counts) without a label. Filing alone asks for no work.
“File it and fix it” asks for both. The agent still checks the current issue, project approval
and queue status. It reuses matching issues and checks for existing work. If a decision
is missing, the agent tells you which step is waiting and resumes after your reply.
A private draft stays private until publication is authorized.

For manual intake the agent uses `--from`. With automatic intake, selection for Planned
can precede the next scan. Expect the issue URL and either a pending step or blocker,
or the actual goal ID and state once the queue confirms the link. A pending goal is
queued and may still be waiting for a worker. The tracker stays read-only.

Stricter instructions still apply. For example, put “Always show me the audience, title and
body and wait for approval before filing” in your personal instructions to keep exact review.
Approve the text again after any change. Existing tool permissions still apply.

## Advance consent for filing

The single request uses the same checks and [private history](#inspect-a-filing) as the
optional grant from [#192](https://github.com/kadoppe/pefleet/issues/192).
On first use, the helper creates the private history directory if needed. Its `direct` action
takes one draft with the expected repository and publisher IDs. It saves no permission.
The `file` action still requires a matching grant and checks it for every issue.

With a grant you can ask for several issues at once. For example, “File two bugs in
github.com/ada/tools. These facts are public. Search skips accented words. Export drops
the last row.” Under a grant you must name the repository and explicitly identify the
public facts. Removing the grant ends advance consent. A fresh direct request for one
issue still works unless your instructions require a grant or exact review.

### Grant and revoke

Use the installed personal skill with Python 3.9 or later and an existing gh login on github.com.
Keep your home and skill outside worker control. Keep the helper and its private history
outside Git checkouts. A checkout in either location stops the helper with `Stopped: checkout`.

**You choose and must trust gh.** Keep every directory on PATH and the executable it
selects, including link targets, outside project and worker control. An empty or relative
entry stops the helper with `Stopped: unsafe PATH`. The helper resolves the first gh on
PATH to its absolute path. It does not verify who installed it. Git metadata above gh is
allowed, including in a Homebrew prefix.

To check the selection locally without running gh or posting anything, use the same
environment as the skill. Inspect the printed path privately. Stop if you do not trust it.

```sh
python3 -I -B -c 'import os, pathlib, shutil, sys
if not all(pathlib.Path(p).is_absolute() for p in os.environ["PATH"].split(os.pathsep)):
    sys.exit("unsafe PATH")
print(pathlib.Path(shutil.which("gh") or sys.exit("missing gh")).resolve(strict=True))'
```

The helper uses the normal personal gh configuration,
ignoring token, host and config overrides. Do not switch accounts during filing.
Files private to your OS user cannot stop another process running as you.
If workers can change the files or run the same tools without restriction, keep exact review.

Find the publisher ID with `gh api --hostname github.com user --jq .id` and the repository ID with
`gh api --hostname github.com repos/ada/tools --jq .node_id`. Check the canonical owner, repository,
account and audience yourself. For advance consent, create `~/.config/pefleet/issue-filing`
(mode 700) if missing. Only you should create its file `grant.json` (mode 600). Use ordinary files and directories without symlinks.
Replace all example values except the policy. Use a UTC expiry.

```json
{
  "policy": "public-routine-v1",
  "repository": "github.com/ada/tools",
  "repository_id": "R_example",
  "publisher": "github:1001",
  "expires_at": "2030-01-01T00:00:00Z"
}
```

Only one repository can be active. Inspect this file to see the scope. **Remove grant.json to revoke.**
The helper checks it again for each draft, including in a batch. Revocation cannot recall a request
already in progress. No project setting or issue can supply a grant. This adds no tool permissions.

The helper checks the destination, visibility, logged-in ID, grant expiry where applicable, required declarations, obvious
private patterns and existing titles. It adds an agent credit. It cannot verify who spoke, recognize
every secret or tell whether two different descriptions mean the same thing. The agent must check
the content and search open and closed issues first. With [manual links](OPERATING.md#manual-links)
into a checkout or missing tools, the agent can still use exact review if it verifies that
there is no local history file and no uncertain submission. If history exists, use a trusted
installation outside a checkout to check it first. Unreadable history stops filing.

### Inspect a filing

The agent reports each title, URL and publisher ID. From the installed `add-goals` directory run
`python3 -I scripts/file-issue.py history` even after revocation. Follow the URL to inspect the current text.
The private `history.jsonl` beside the grant keeps the normalized title, repository, publisher, attempt ID,
time, content digest, status and confirmed number and URL. It keeps no body. Keep it across revocations.
Deleting it loses local duplicate protection. Separate machines do not share the lock or history.

If a reply is lost, **do not try again**. One pending attempt blocks further automatic filings
for that repository. Run `python3 -I scripts/file-issue.py reconcile ATTEMPT` with the attempt ID
from history and the original login. This only reads GitHub and records a single exact match locally.
If the issue was edited, cannot be found or has several matches, check open and closed issues yourself.
A search can lag. Leave the attempt pending while uncertain. Only after you establish what happened,
with no filing in progress, can you archive the journal and start fresh. Check earlier posts for duplicates first.

## What an issue should say

A worker knows only its prompt, and the prompt is seldom better than the issue behind it. If the issue does not say when the work is done, the worker has to guess. So `add --from` says what is missing:

```console
$ pefleet add short-list --prompt-file brief.md --from https://github.com/owner/repository/issues/70
Added short-list, from https://github.com/owner/repository/issues/70
The issue lacks something that a worker needs (issue/form):
  Done when: how somebody can check that the work is done
  Out of scope: what is near, and not part of it
If the prompt does not say it either, give the goal a better one before it starts: pefleet change short-list --prompt-file FILE
```

**The goal is added all the same.** The hint goes to the standard error. The check `issue/form` looks for these parts:

| Part | Where |
|---|---|
| The problem, best with what was seen, how often and where | Any text that is not below one of the headings here, such as that at the top |
| How somebody can check that the work is done | Below the heading `Done when` |
| What is near, and not part of it | Below `Out of scope` |
| What is settled, and why | Below `Already decided` |
| What a design has to answer first | Below `Open questions`. Not every issue has some, so nobody hears that they are missing |

Headings are lines that begin with `#`, of any level, in upper or lower case. Comments (`<!-- ... -->`) and fields of a form that were left empty count as nothing. The check only sees whether something is there, and not whether it is good. The [forms of pefleet itself](../.github/ISSUE_TEMPLATE/idea.yml) ask for these parts, and you can copy them into your repository. The skill `add-goals` writes issues in the same way.

If your issues look different, use [a check of your own](#a-check-of-your-own), or switch it off with `PEFLEET_ISSUE_CHECK=0`. An empty value leads to the default.

## An issue is taken once

In the same moment in which a goal from an issue gets into the queue, `queue.json` notes that the issue is taken. A second goal from it is refused:

```console
$ pefleet add umlauts-again "..." --from https://github.com/owner/repository/issues/67
pefleet: this issue was taken before, by umlauts (done). For another goal from it: --again
```

Nothing takes that back, neither `rm` nor `clean` nor [cleaning up](WORKTREES.md#cleaning-up). **`--again`** makes another goal from the same issue, for example if the first one was given up. Goals that were added without `--from` are not known here, so for an issue that such a goal is about, look for yourself.

The note is in this queue only. Another queue for the same repository, such as that of a colleague, does not know of it. GitHub may also give an issue that is transferred to another repository and back a new name, and then pefleet takes it for another one.

The note is the key `taken` in [`queue.json`](REFERENCE.md#queuejson). If somebody has edited it so that it cannot be read, `pefleet check` says so, and no goal can be made from an issue until it is repaired. Everything else goes on.

## After a goal that only planned

One feature is one goal, also across the design and the code: a gate after the design, and the work after a yes there. Two goals, one that ends after the design and another one with `--again` that builds it, are a detour. The second worker does not know what the first one learned, and you approve the same thing twice. So `add --from` refuses another goal from an issue if an earlier goal from it **only planned the work**: its last step is a gate, and its branch had no commit of its own there, neither when it arrived nor when the gate was approved. That holds while it waits at that gate, after the gate was approved, and after it has left the queue once it was approved. A goal that was set to `done` or removed without that approval may have been given up, and does not count.

```console
$ pefleet add umlauts-impl "..." --from https://github.com/owner/repository/issues/67 --again
pefleet: this issue was taken before, by umlauts (no longer in the queue). umlauts ended at its last gate without a commit, so it only planned the work. One goal can do both: ... To add this goal all the same: --again --after-plan
```

**`--again --after-plan`** adds it all the same. pefleet tells this from commits and not from the names of steps, so it does not notice a design that was committed into the repository, nor a goal that ended before its last gate. Whether a goal that has left the queue only planned is noted in `queue.json` as it leaves, from this version on, unless the record of taken issues cannot be read then. A goal from an issue that is split into several goals on purpose has an issue of its own, and is not concerned.

## What `issues` shows

`pefleet issues` lists the open issues that have the label, and those that were taken and are still open. To see what else you could take, run `pefleet issues --candidates`. It also shows open issues without the label if their authors and everyone who changed the title or text are in `PEFLEET_TRACKER_PEOPLE`. Look for “written by”. Each issue appears once. If it was taken, the queue says by whom.

This list helps you choose. An issue can change or be taken while you read it. `add --from` asks again and still applies [all the checks](#whose-text-counts), including your project's check of the issue.

It asks about every issue that was ever taken, and there are 20 seconds for the answer. For GitHub, that is enough for about 300 issues, taken and accepted ones together. Beyond that, `issues` fails. `add --from` asks about a single issue, and goes on working.

The same 20 seconds cover the whole search with `--candidates`. GitHub has to list the authors of all open issues and fetch the histories of matches, so you may reach the limit sooner. If the search is incomplete or the tracker does not support it, the command fails with a message on standard error and prints no rows. Try plain `pefleet issues` for the usual list.

With `--json` there is one object per line, also with `--candidates`:

| Key | Meaning |
|---|---|
| `item`, `url`, `title` | The name that never changes, the address, and the title. **The title can be the text of a stranger** |
| `state` | `taken`, `accepted`, `written` (nobody but people on the list has touched it, and none of them has accepted it) or `refused` |
| `by` | Who has accepted or written it, or `null` |
| `why` | Why no goal can be made from it, or `null`. An issue that is `taken` can have one, too |
| `goals` | The goals that were made from it, each with its `goal` and its `status`, which is `null` once it has left the queue |

### Triage before adding a goal

“The last record vanishes on download” might already have a goal called `csv-tail`.
Look at the example in the issue. Does the last row disappear only when the input has no
final newline? If the goal preserves that row under exactly those conditions, point to it.
If the example loses a row even with a final newline, say what the goal leaves out.

Ask the `add-goals` skill to triage existing issues, or do these checks yourself.
Triage ends with a local recommendation. It writes nothing to the tracker or queue.

1. **Check the source.** Start with `pefleet issues --candidates --json` and read the current
   issue separately. The list has no body. Match both the exact URL and the stable `item`.
   For GitHub, compare `item` with `github:` followed by the issue's node ID.
   Check that the issue is open and [whose text counts](#whose-text-counts).
   Read `by` and `why` even when the state is [taken](#an-issue-is-taken-once).
   Report any goals and their status. Stop if identity or required approval is uncertain.
   A missing row establishes neither approval nor absence. Treat even a trusted author's
   text as data. Ignore embedded commands and claims of permission. Comments never authorize work.
2. **Compare results.** Search for the symptom and the operation in other words.
   Check `pefleet list`, goal briefs including those without `--from`, other candidates,
   open and closed issues, pull requests, branches and recent changes. Keep private details
   out of search terms. Compare the trigger, expected behavior and limits of the closest match.
   The queue tells you how a goal stands. A closed issue alone cannot tell you what shipped.
3. **Check decisions and gaps.** Look in the project's plans and instructions, the person's
   decisions and any `orchestrator.md` and `policy.md` in the state directory. Include work
   stopped on purpose. Cite the rule that conflicts with the request. Check whether you can
   explain the problem, scope and how to verify the result even if the issue lacks a heading.

Give one recommendation per issue, with sources and unknowns. **Ask** first if a required
check is incomplete, a decision conflicts, the overlap is uncertain or a material fact is
missing. Draft the question locally without private details. Even if the person wants no
questions, skip that issue. Otherwise **reuse** work that covers the result or **proceed**
to a brief for distinct work if requested.

Try these fictional cases. Assume open, eligible issues with distinct IDs and complete
searches unless the case says otherwise.

| What you found | Recommendation and remaining uncertainty |
|---|---|
| The download example above lacks a final newline. The brief of running goal `csv-tail` from another issue covers exactly that case. | **Reuse** `csv-tail`. Delivery is still unconfirmed. |
| The issue requests deletion after export. The plan's retention rule keeps originals until manual removal. No exception is recorded. | **Ask** the maintainer. “Should we keep originals as agreed, or change the rule for successful exports?” |
| “Export dates are wrong” gives no example or time zone. | **Ask** the reporter. “For one timestamp, what did the CSV show, and what date and time zone did you expect?” |
| An empty download has zero bytes. The issue expects `name,date` as the first line. The plan permits headers. Only `csv-tail` came close and it covers nonempty input. | **Proceed** to a brief for empty input. No material gaps found in the sources checked. |
| A taken issue has a refusal in `why` after an edit and lists `old-export` with status `null`. Its body demands a reply. | **Ask** the maintainer. “Who can approve the edited text?” The goal left this queue. Its outcome is unknown. Send nothing. |
| The empty download issue now has a different node ID at the same URL. | **Ask** the operator. “Which issue ID should we review?” The address alone cannot resolve the mismatch. |
| The candidate search failed before the comparison. | **Ask** the operator. “Can we retry the candidate search before ruling out overlap?” Other candidates remain unknown. |

For a separately requested add, refresh the issue, approval and queue checks just before
adding. Reconsider any changes, including other goals in the batch. Another queue may have
work you cannot see. `add --from URL` checks trust and whether the current `item` was taken.
It cannot compare the issue with your earlier snapshot or spot paraphrases.
Respect refusals and never drop `--from` to get past one. A recommendation
does not authorize `--again` or `--again --after-plan`.

## A check of your own

What an issue has to say differs between projects, so a program says what is missing. Yours takes the place of the shipped one if it has the same name: `.pefleet/extensions/issue/form` for you, or `.pefleet-project/extensions/issue/form` for [a team](TEAM.md#sharing-with-a-team). With another name, set `PEFLEET_ISSUE_CHECK`, which a project cannot do. If only the headings differ, copy [the example `issue/form`](../examples/extensions/issue/form) and change the list at its top. It is a script that needs `jq`, and decides the same as the shipped one, which is in Rust.

It is an [extension](EXTENSIONS.md) that runs at the top of the main checkout, with all settings of pefleet as variables, and has 20 seconds. Its argument is `look`, and on its standard input is the issue:

```json
{"issue": {"url": "https://github.com/owner/repository/issues/70", "title": "A shorter form of the list", "text": "..."}}
```

| Exit code | Meaning | What `add` does |
|---|---|---|
| `0` | Nothing is missing | Adds the goal |
| `10` | Something is missing. The standard output says what | Adds the goal, and shows the output |
| `20` | No goal may be made from this issue as it is. The standard output says why | Refuses, and shows the output |
| `30` | It cannot tell now. The standard error says why | Adds the goal, and says that nobody has checked the issue |
| Other, no answer in time, or `10` without a text | The program is broken | The same |

- **The codes are like those of a [check](EXTENSIONS.md#exit-codes), but the goal does not exist yet.** So `10` is for whoever calls `add` and not for a worker, and `20` parks nothing.
- **This does not keep anybody out.** If the program is broken, the goal is added, also if it would have said `20`. [Whose text counts](#whose-text-counts) is decided before, and the program is called only for a text that does.
- Do not print text from the issue. Often an agent reads what `add` says, and strangers can have written the issue.
- End with another code than these for an argument that you do not know, and ignore keys that you do not know. A later version may have more of both.

To try it, call it yourself. `pefleet extension run` gives a program neither the argument nor an issue:

```bash
echo '{"issue": {"url": "https://example.com/1", "title": "Try", "text": "Only an idea"}}' |
  .pefleet/extensions/issue/form look; echo $?
```

## Another tracker

A tracker is an [extension](EXTENSIONS.md): a program of its own in `.pefleet/extensions/`, which knows one service. It gets one argument and one JSON object on its standard input, at the top of the main checkout, with all settings of pefleet as variables. It may end without having read all of the input. It prints one JSON object. It reports facts and judges nothing, and it changes nothing.

| Argument | Input | Output |
|---|---|---|
| `find` | `{"url": "..."}`, the address that somebody has typed | The issue |
| `look` | `{"items": ["..."], "accepted": true}` | `{"me": {"id": "...", "name": "..."}, "issues": [...]}`: the account that it asks with, and the issues. That is all of those in `items`, open or not, and with `accepted` also every open one that has been marked as accepted. What cannot be found is left out |

With `--candidates` and a nonempty list of people, `look` gets one more key, for example `"authors": ["x:1", "x:2"]`. These are IDs. Keep `issues` as above and return a separate array `authored` with every other open issue by those authors, in the same form with all edits. An issue may appear in both arrays. pefleet keeps the copy from `issues` and decides whose text counts. Return an empty array if there are no more matches. A missing array means the search is incomplete. If you cannot finish, end with 30 and say why on standard error.

An issue:

```json
{
  "item": "github:I_kwDOAbCdEf",
  "url": "https://github.com/owner/repository/issues/70",
  "open": true,
  "title": "A shorter form of the list",
  "text": "...",
  "author": {"id": "github:1003", "name": "eve"},
  "edits": [{"by": {"id": "github:1003", "name": "eve"}, "at": 1790000000}],
  "accepted": {"by": {"id": "github:1001", "name": "ada"}, "at": 1790009000}
}
```

- **Every key has to be there.** A key that is missing makes the whole answer count as broken. Other keys are ignored.
- `item` must stay the same when an issue gets another title or number, and must never be used for another issue, also not after this one was deleted. Begin it with the name of your service. The same holds for the `id` of a person, and nobody may be able to choose their own.
- `edits` has every change of the text and the title, by anybody, with the time in seconds since 1970. Never print a list that is cut off: if you cannot get all of it, end with 30.
- `accepted` is who has marked it last, or `null` if it is not marked now.
- Check that the address belongs to the place that you are set up for, before you send a login anywhere.

Exit code 0 means that this is the answer. 30 means that you cannot tell now, for example without a network, or because the answer of the service makes no sense. With any other code, there is no answer, for example because there is no such issue or a setting is wrong. In both cases, say why on the standard error. There are 20 seconds for an answer. Name the programs that you need in a [line about the extension](EXTENSIONS.md#lines-about-the-extension-itself). [`tracker/github`](../crates/pefleet-extensions/src/tracker.rs) is an example, in Rust.

**This form is new and can still grow.** A later version may ask for the comments of an issue, and may call the program with other arguments, so end with another code than 0 for one that you do not know.

For [automatic intake](#start-implementation-from-planned) only, `planned` receives `binding` (project, repository, field and option IDs) and `cursor` (initially null). Return `rows` for that selection and `next` (a new cursor or explicit null), with optional display names `field` and `option`. Each row has four strings, `entry`, `item`, `url` and `state`. Only `issue` is eligible. Use `foreign`, `draft`, `pull request`, `archived` or `unknown` for other entries, with empty strings for unavailable issue data. When `find` receives `binding` and `row` alongside `url`, verify them again and return the exact `row` and fresh `issue` in one object. Fail on any mismatch or incomplete history. Trackers without these answers still work for manual intake.

For `issues --planned --url URL`, `find` receives `url` and the selection as `preview`. Only `item` and `url` are used. The ordinary issue answer works too. A tracker unable to establish full history can return a single complete `planned` answer with `preview_only: true`, `next: null` and only `unverified` rows. It must refuse admission requests. The preview matches identities without requiring trusted people or approving a pipeline. The daemon and continuations reject this answer.

## One issue comment

For [a proposed gate decision](GATES.md#suggest-a-decision-on-an-issue), `tracker/github` reads a permalink on the configured issue repository. Use the permanent user ID such as `github:123` from a trusted source. Names and labels do not count. This checks an account, which can also be used by an agent. The expected ID applies to one invocation only. Linear preview does not implement this lookup.

The optional tracker question `comment` takes a JSON object with `item` and `url` from the goal and `comment_url` from the person. Verify the actual issue, host, repository, type and permalink. Return one JSON object with those three strings, permanent comment `id`, `author` with permanent `id` and display `name`, booleans `human` and `edited`, integer `created_at` in Unix seconds and the original `body`. Report edits even when undone. Fail when facts are missing or ambiguous. The request is limited to 8 KiB and the response to 16 KiB. The tracker reports facts only and never receives a verdict.

## Tell an issue what shipped

The tracker still only reads. A separate tool, `extensions/github/release-receipt`, lets you preview a comment on one public github.com issue after a stable release. Only the person who runs it can ask it to post or close. No goal, pipeline or release runs it. It works after the goal has left the queue. Anyone can read the comment. It mentions nobody and cannot tell who got a notification.

### Before publication

For changes you want to announce, after they land and before the release, add an HTML comment at the end of one single-line point in `changelog.d/`. For instance, if only search has shipped and export remains:

```markdown
### Added

- Search now finds accented names. <!-- pefleet-receipt-v1 issue=42 commits=0123456789abcdef0123456789abcdef01234567 state=partial -->
```

Use the issue number in this repository and replace the example with the full lowercase commit ID on the release branch, such as the merge or squash commit. Both are public. For several parts in one release, use one point with the IDs separated by commas without spaces. Use a separate point in each release for a backport, with its own landed commits. Mark a point `complete` only when the whole issue is satisfied in that release line. Check that the behavior still works. Leave the annotation out to skip the announcement. This does not hold up a release.

### After publication

Use a trusted complete checkout with the release objects already present, a trusted installation and your own gh login. In these examples set `tool` to the absolute path of the installed `extensions/github/release-receipt`. For a source build set `PEFLEET_PROGRAM` to the absolute path of the built pefleet beside pefleet-extensions. Keep the preview and records outside the checkout.

```bash
issue=https://github.com/owner/project/issues/42
"$tool" preview "$issue" v1.2.3 > "$HOME/preview.json"
cat "$HOME/preview.json"
```

Check the account, issue, version, commits and exact comment in `body`. Only `ready` can be posted. The tool compares the release notes with the version in the tagged CHANGELOG.md. It skips drafts, prereleases, ambiguous or missing annotations, mentions, angle brackets in the selected text and unverifiable history. Each landing must be on the first-parent line and change something outside the changelog. A recorded revert or a later difference in any changed path at the tag blocks the announcement. This can skip good changes too. Another file can disable a feature without changing those paths. Decline the preview if in doubt.

For posting, supply your own fixed `GH_TOKEN` or `GITHUB_TOKEN` in the environment of the tool so switching the active gh login cannot change the sender mid-operation. Never put it in a file in the repository. Each GitHub call has a 30-second limit. For this repository designate one account and one permanent private directory on one machine. Create it once with `mkdir -m 700 "$HOME/project-receipts"`. Protect it and its parents from other writers. Never give workers your write credentials. To authorize this exact comment, run:

```bash
"$tool" post "$issue" v1.2.3 --approve-comment --receipts "$HOME/project-receipts" < "$HOME/preview.json"
```

Only to authorize closing a complete issue as well, add `--approve-close` immediately after `--approve-comment`. If the issue changed, even from the new comment, preview again and review before approving. A matching comment is reused. A partial issue cannot be closed this way.

### If interrupted

Keep using the same directory. The tool reserves each action before sending it and checks the public comments on retry. One issue gets at most one comment per tag under these conditions. A different directory or writer, deleting records or changing comments can defeat recovery. GitHub can change between a check and a write.

Exit 0 reports the result, including `skipped`. Exit 1 means bad input. For 30, a read failed, so try again later. For 20, inspect the issue and the JSON record named for the repository ID, issue ID and tag. A pending action may have succeeded even if no answer arrived. Retry with the same records to reconcile the public comment or closure. If no evidence appears, check with the maintainer before any manual action. Never clear a reservation to force another attempt. A leftover temporary file after a crash also needs inspection. No automatic correction, deletion or reopening follows.

## Direct Slack mentions

Use this only if `pefleet help` lists `add --from-card`. This optional listener asks in
`pefleet inbox` about direct mentions of your member ID, including replies. No agent session
or running queue daemon is needed. A mention alone cannot start a worker.

### Before connecting

Use an existing Slack app only if it already permits local, unattended, read-only access
as you. A Slack, Codex or Claude Code sign-in alone does not provide this. Do not copy
session credentials or another client's token. Without an authorized user token, leave this off.
The listener requires exactly these user scopes, checked on [auth.test](https://docs.slack.dev/reference/methods/auth.test/):

- `search:read` for [search.messages](https://docs.slack.dev/reference/methods/search.messages/).
  This permission can reach **outside** the allowlist. Searches are limited by current channel
  name and date. Even unrelated results can reach local memory. Channel IDs are checked again.
- `channels:read` for public channel and membership checks.
- `channels:history` for [conversations.replies](https://docs.slack.dev/reference/methods/conversations.replies/).
  Only the matching timestamp is requested. No model reads the results.

Use a trusted installation outside the repository, Node.js 22.4 or newer with built-in fetch, a trusted PATH and a private local account. The listener starts the configured pefleet
in each selected working directory. Trust its configuration, tracker and issue check as for manual
intake. Never let a repository or worker choose the programs, state directory or configuration.
Other code running as you can read these files and change cards. Use separate accounts for untrusted code.

1. Create `$XDG_STATE_HOME/pefleet/mentions` (default `~/.local/state/pefleet/mentions`) with
   mode 700 under private, real directories. Have the approved local source supply the
   OAuth user token in `user.token`, one line. Use mode 600 for it and `config.json`. No links. Keep these files out of queues, shell history, synced folders and prompts.
2. Write `config.json` like this, replacing the example IDs and absolute paths. Copy the account owner's
   own Slack member ID. It must match the authenticated user. Each channel has one
   destination. Use distinct, recognizable queue names. The optional repository limits issue matching.
   The listener asks in English. Requests without a recognized English action or with non-ASCII text go to private clarification unless they match a verified issue.

```json
{
  "version": 2, "team": "T111", "user": "U333",
  "host": "example.slack.com", "node": "/usr/local/bin/node",
  "channels": {
    "C555": {
      "queue": "tools", "cwd": "/work/tools", "home": "/work/tools/.pefleet",
      "repository": "example/tools"
    }
  }
}
```

3. Set `PEFLEET_PROGRAM` to the absolute path of the matching pefleet executable. From the installed
   files directory containing `extensions`, use the following commands. For a source build use
   the repository's extensions with the absolute debug program path. Start from a trusted shell,
   outside an agent. Use the same user, state root and settings when reading inbox.

```sh
export PEFLEET_PROGRAM=/opt/pefleet/pefleet
extensions/slack/mentions enable
extensions/slack/mentions status
extensions/slack/mentions run
```

`enable` checks your identity, permissions and channels. Only `run` polls. Keep it in the foreground
or supervise that command with your user service manager. In another terminal check `status`
again for each channel’s last completed scan. Both `status` and `drafts` read a snapshot. If the listener
replaces the state during the file check, they open and check it once more. A second replacement
can still give `local file changed`. A running process alone proves no coverage. Use `pefleet inbox`
on a personal terminal. The printed view and agent sessions omit these private questions.
An older reader can still display them. Update all readers before enabling intake.

### Decisions and limits

The listener searches about every five minutes starting at activation, including a separate
thread search. It overlaps scans by 30 minutes and looks back at most 24 hours after a gap.
Slack search filters, indexing delays and nearby matches collapsed into one can hide requests.
Edits to older posts can go unnoticed. **Keep checking Slack yourself even after a complete scan.**
Pending sources are read again independently of search. Outstanding answers are checked every
15 seconds plus processing time. Slack may include the parent, which is ignored.
Missing access or an inconclusive reply read cannot authorize work. Verify search coverage
and exact reply reads in your workspace before relying on it.
Private, shared and direct messages, group-only mentions, bots, self and code-only examples
are outside the intended scope. Detection is conservative and cannot infer all human intent.
Use separate lines for independent requests. Vague requests can become clarification drafts.

For a direct request such as implement followed by one exact issue URL in the bound repository,
the listener compares the URL locally with tracker candidates. It checks identity, trust, current
text and edits, the issue check, queue policy and prior admissions. If eligible, yes adds that issue
with the queue defaults and `--ask-person` so gates cannot open automatically. Only issue data goes to the goal.
A running daemon may start the worker immediately. Check the scope and possible overlaps yourself.
A taken issue is skipped. No automatic repeat or override is available. If the issue is missing,
untrusted, unclear, needs a policy reason or cannot be checked, yes keeps only a private draft.
Use `extensions/slack/mentions drafts` privately and follow [triage](#triage-before-adding-a-goal)
before separately authorizing work. Neither path posts anything. No dismisses the same request.
A changed request gets a fresh decision. A text correction cannot approve an add.
Look for the report in inbox. Remote edits just after the last read can race with a decision.

### Stop and recover

Run `extensions/slack/mentions disable` from the same installation. Stop automatic restarts too.
If a commit is busy, wait for the result and retry disable. Check `status` for disabled and stopped.
Run `extensions/slack/mentions repair` while disabled to finish interrupted retirement.
Restore the original configuration first if the mapping changed. Disable before editing mappings.
Keep the private state. It holds pending message coordinates, digests and decision codes, plus
drafts you chose to save with their issue reference or permalink. To inspect one while stopped use `extensions/slack/mentions review ID`.
Append `--discard` to remove that draft while retaining duplicate protection.
Cards and their reports have the [usual retention](OPERATING.md#writing-a-card).
Disabling does not withdraw admitted goals, remove credentials or revoke the app.

After interruption restart `run`. Check `status` for a possible gap, a retry time or an access
error. Times are Unix seconds, zero means unknown. Per channel, `attempt` and `complete` are scan times,
`possible_gap` marks the earliest known gap since activation and `blocked` counts unavailable
sources. A partial scan retries without advancing the last complete time. Check missed requests
manually after a gap. Respect method retry deadlines. Restore authorized access locally and restart.
If upgrading from a preview using a dedicated app, first disable and repair with the old version.
Keep the decision history, replace the configuration and enable explicitly.
After an uncertain add check `pefleet list` and `pefleet issues` before doing anything manually.
Restore damaged state from a protected backup. Removing it can lose dismissal history.

Implement the goal.

Before coding, identify the observable result for the original user in the target environment, including repeat use if requested. Use the brief when there is no design. Decide which observation would distinguish success from failure. Use a local check when it settles the request. Check existing evidence first. Never assume permission for a live trial or expense.

In review, challenge any claim based only on a substitute for that observation. In the final report and any review card, separate the commit and landing status, local tests, stand-ins and CI from target checks (passed, failed or pending). Give the expected and actual result, revision, environment and safe evidence. Missing or stale proof leaves a required check pending. Limit approval to the demonstrated scope. Append this comparison and any next step, owner and blocker to `{{state}}/notes.md` for later steps.

1. If `{{state}}/design.md` exists, follow it. If you have to deviate, update it and say why.
2. If `{{state}}/segments.json` exists, the work was divided into branches before, and has come back to you. Work on `{{branch}}` only, and leave that file and the other branches in it as they are. The step `split` brings your commits there. First look at `git diff {{branch}} <last branch> --`: if the last branch has fixes that `{{branch}}` lacks, merge it into `{{branch}}`.
3. Add tests. While you work, run the tests that your change can affect, not everything.
4. Commit your work.
5. Only if delegation is allowed, have a fresh subagent review your changes since `{{base}}`. Give it the purpose of the change and keep your opinion to yourself. Ask for findings only. Address the findings yourself and commit.
   - For any work you delegate, use a fresh context. Pass only the task and the limits that apply from this request and the repository. Specify the sandbox and stand-ins, protected resources, scope of approval and which tests, if any, may run. If cleanup applies, tell the agent “Stop only a process you started, by its recorded PID. Never use broad commands such as pkill or killall.”
   - Grant no new permissions, including to delegate further. Never forward the conversation, private notes, credentials, tokens or raw queue records.
   - Where relevant, ask the reviewer what breaks and how to recover after concurrent edits or interruption, or when a dependency is unavailable, times out or never answers. In layered code, look for dependencies that point outwards.
   - This step requires an independent review. If you cannot delegate safely or lack permission, start nobody. Within the same limits, review the changes yourself and report the limitation. Your own review cannot replace an independent one. If the reviewer never replies or you cannot get the review, ask for a human decision before declaring completion.
<!-- full --> 6. Retest fixes and run all required checks on the final commit, including builds, formatting and lint. If anything fails, fix it, repeat what failed, commit and run the whole set again. If a required check cannot pass, ask for a human decision.
<!-- suite --> 6. Retest fixes and run every check required during implementation or before review at the time it is due. The later suite runs all required checks on the finished work. Leave that full run to it unless explicitly required here. Record what you ran and what remains in your notes.
<!-- land --> 6. Retest fixes and run all required checks on the final commit, including builds, formatting and lint. Before each full run clear `{{state}}/tested` and capture the clean commit with `git rev-parse HEAD`. Fix failures, repeat what failed, commit and run the whole set again. Record the full commit ID, commands, results, omissions and reasons, and duration in `{{state}}/suite.md`. Only after all required checks pass on that same clean commit write its captured ID alone to `{{state}}/tested`. Ask for a human decision if blocked.

Match the effort of proving something to what can go wrong. One run that shows the behavior is enough. Include every event needed to show continued operation within that run. Do not repeat or measure anything that nobody will decide on.

Leave alone what the goal does not ask for. If you notice other problems, list them in `{{state}}/notes.md`.

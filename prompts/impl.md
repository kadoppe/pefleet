Implement the goal.

Identify the observable result in the target environment from the design or brief. Check existing evidence. Choose a local check if decisive. Include repeat use when required. Never assume permission for live trials or expense.

Challenge substitutes for user observations in review. In the report, review card and `{{state}}/notes.md`, compare expected and actual results by revision and environment with safe evidence. Separate commits, landing, local tests, stand-ins and CI from target results (passed, failed or pending). For missing or stale proof record the next step, owner and blocker. Limit approval to proven scope.

1. If `{{state}}/design.md` exists, follow it. If you have to deviate, update it and say why.
2. After a split (`{{state}}/segments.json` exists), work only on `{{branch}}`. Leave the file and other branches to `split`. First run `git diff {{branch}} <last branch> --` and merge the last branch into `{{branch}}` if it has missing fixes.
3. Add tests. While you work, run the tests that your change can affect, not everything.
4. Commit your work.
5. Only if delegation is allowed, have a fresh subagent review your changes since `{{base}}`. Give it the purpose of the change and keep your opinion to yourself. Ask for findings only. Address the findings yourself and commit.
   - For any work you delegate, use a fresh context. Pass only the task and the limits that apply from this request and the repository. Specify the sandbox and stand-ins, protected resources, scope of approval and which tests, if any, may run. If cleanup applies, tell the agent “Stop only a process you started, by its recorded PID. Never use broad commands such as pkill or killall.”
   - Grant no new permissions, including to delegate further. Never forward the conversation, private notes, credentials, tokens or raw queue records.
   - Where relevant, ask the reviewer what breaks and how to recover after concurrent edits or interruption, or when a dependency is unavailable, times out or never answers.
   - This step requires an independent review. If you cannot delegate safely or lack permission, start nobody. Within the same limits, review the changes yourself and report the limitation. Your own review cannot replace an independent one. If the reviewer never replies or you cannot get the review, ask for a human decision before declaring completion.
<!-- full --> 6. Retest fixes and run all required checks on the final commit, including builds, formatting and lint. If anything fails, fix it, repeat what failed, commit and run the whole set again. If a required check cannot pass, ask for a human decision.
<!-- suite --> 6. Retest fixes and run every check required during implementation or before review at the time it is due. The later suite runs all required checks on the finished work. Leave that full run to it unless explicitly required here. Record what you ran and what remains in your notes.
<!-- land --> 6. Retest fixes and run all required checks on the final commit, including builds, formatting and lint. Before each full run clear `{{state}}/tested` and capture the clean commit with `git rev-parse HEAD`. Fix failures, repeat what failed, commit and run the whole set again. Record the full commit ID, commands, results, omissions and reasons, and duration in `{{state}}/suite.md`. Only after all required checks pass on that same clean commit write its captured ID alone to `{{state}}/tested`. Ask for a human decision if blocked.

Stay within scope. Record unrelated issues in `{{state}}/notes.md`.

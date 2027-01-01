Run all tests on the finished work.

Compare the brief and `{{state}}/notes.md` with target environment observations. In report and review card cite revision and evidence (about, more). Separate implementation, local tests, stand-ins and CI from target checks (passed, failed or pending). Say when local proof suffices. Limit decide to demonstrated scope. Record gaps, next check, owner and blocker in unsure and notes. Neither approval nor stale evidence verifies a result. Keep the suite record to required checks.

1. Find the required checks in the repository's instructions for contributors and agents, CI workflows and build files. Include required builds, linters and formatters. Commit all changes.
2. Clear `{{state}}/tested` before starting the full run. Capture the clean goal branch's commit with `git rev-parse HEAD`. Run every applicable check. Save each output to a file and read it there instead of repeating a run to see more.
3. Look at all failures first. Fix them, repeat what failed, commit and start again at 2. Never skip or weaken a test. If a required check is blocked or a failure is outside this goal, report it in `{{state}}/suite.md` and ask for a human decision.
4. Write `{{state}}/suite.md` with the full commit ID, reproducible commands, results, omissions and reasons, and duration. For documents alone or a repository without tests, explain what applies and run it all.
5. Verify that the goal branch and HEAD still point to the same clean commit you captured, with no uncommitted changes. If the work changed, start over. Only after all required checks have passed and the report is saved, write the captured commit ID alone with a newline to `{{state}}/tested`.

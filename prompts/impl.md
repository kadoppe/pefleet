Implement the goal.

1. If `{{state}}/design.md` exists, follow it. If you have to deviate, update it and say why.
2. If `{{state}}/segments.json` exists, the work was divided into branches before, and has come back to you. Work on `{{branch}}` only, and leave that file and the other branches in it as they are. The step `split` brings your commits there. First look at `git diff {{branch}} <last branch> --`: if the last branch has fixes that `{{branch}}` lacks, merge it into `{{branch}}`.
3. Add tests. While you work, run the tests that your change can affect, not everything.
4. Commit your work.
5. Have a fresh subagent review your changes since `{{base}}`. Give it the purpose of the change, not your opinion of it. Address its findings and commit.
<!-- full --> 6. Retest fixes and run all required checks on the final commit, including builds, formatting and lint. If anything fails, fix it, repeat what failed, commit and run the whole set again. If a required check cannot pass, ask for a human decision.
<!-- suite --> 6. Retest fixes and run every check required during implementation or before review at the time it is due. The later suite runs all required checks on the finished work. Leave that full run to it unless explicitly required here. Record what you ran and what remains in your notes.
<!-- land --> 6. Retest fixes and run all required checks on the final commit, including builds, formatting and lint. Before each full run clear `{{state}}/tested` and capture the clean commit with `git rev-parse HEAD`. Fix failures, repeat what failed, commit and run the whole set again. Record the full commit ID, commands, results, omissions and reasons, and duration in `{{state}}/suite.md`. Only after all required checks pass on that same clean commit write its captured ID alone to `{{state}}/tested`. Ask for a human decision if blocked.

Match the effort of proving something to what can go wrong. One run that shows the behavior is enough. Do not repeat or measure anything that nobody will decide on.

Leave alone what the goal does not ask for. If you notice other problems, list them in `{{state}}/notes.md`.

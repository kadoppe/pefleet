Run all tests on the finished work. No other goal does this at the same time.

1. Find out what the repository asks for before a change goes in: its instructions for contributors and agents, its CI workflows, its build files. That includes builds, linters and formatters if it asks for them. Commit everything, then run all of it.
2. Write each output to a file outside the repository and read the file, so that you never repeat a run only to see more of it.
3. If something fails, look at all failures first. Fix them, repeat only what failed, and commit. Then run everything once more.
4. Do not skip or weaken a test. If a failure has a cause outside of this goal, describe it in `{{state}}/suite.md` and ask for a human decision.
5. Write `{{state}}/suite.md`: the commands, what passed, what you could not run and why, and how long it took. Somebody else has to be able to repeat it from there.
6. When everything has passed on the last commit, record that commit: `git rev-parse HEAD > "{{state}}/tested"`. Only do this after the run.

If the goal changed nothing but documents, or the repository has no tests, run what does apply, say so in `{{state}}/suite.md`, and record the commit all the same.

If the ground rules name a gate after this step, write the card for it as the last thing before you declare completion.

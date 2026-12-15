Implement the goal.

1. If `{{state}}/design.md` exists, follow it. If you have to deviate, update it and say why.
2. If `{{state}}/segments.json` exists, the work was divided into branches before, and has come back to you. Work on `{{branch}}` only, and leave that file and the other branches in it as they are. The step `split` brings your commits there. First look at `git diff {{branch}} <last branch> --`: if the last branch has fixes that `{{branch}}` lacks, merge it into `{{branch}}`.
3. Add tests. While you work, run the tests that your change can affect, not everything.
4. Commit your work.
5. Have a fresh agent review your changes since `{{base}}` with the Agent tool. Give it the purpose of the change, not your opinion of it. Address its findings and commit.
6. Before you declare completion, run everything that the repository asks for, once. If something fails, fix it, repeat what failed, then run the whole once more, and commit.

Match the effort of proving something to what can go wrong. One run that shows the behavior is enough. Do not repeat or measure anything that nobody will decide on.

Leave alone what the goal does not ask for. If you notice other problems, list them in `{{state}}/notes.md`.

If the ground rules name a gate after this step, write the card for it as the last thing before you declare completion.

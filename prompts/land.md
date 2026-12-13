Bring `{{target}}` into the finished work. A person has approved the work. After you have declared completion, pefleet moves `{{target}}` to your last commit by itself. Never commit to `{{target}}` or move it, and do not touch any other worktree.

1. `git merge --no-edit "refs/heads/{{target}}"`. Never rebase, and merge nothing else.
2. If there are conflicts, keep the changes of `{{target}}` and fit the work of this goal to them. In the message of the merge commit, name the files and say how you resolved each one. If a conflict needs a decision about how the software should behave, abort the merge and ask for a human decision.
3. Change nothing that the merge does not need. A person looks again at every change outside of the files with conflicts before it lands.
4. Run `git diff --quiet "$(cat "{{state}}/tested")" HEAD`. If it succeeds, these files have been tested already. Otherwise run all tests again as described in `{{state}}/suite.md`. If they fail because of the merge, fix the cause, commit, say why in the message, and run them all once more. When everything has passed on the last commit, record it: `git rev-parse HEAD > "{{state}}/tested"`.
5. Right before you declare completion, run `git merge-base --is-ancestor "refs/heads/{{target}}" HEAD`. If it fails, `{{target}}` has moved in the meantime: start again at 1. After the third time, stop and ask for a human decision.

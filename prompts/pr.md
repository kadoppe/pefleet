Read the brief and available `{{state}}/notes.md`. In the final report, review card and any proposal to skip a PR, compare the requested result with observations in the target environment. Cite the revision and distinguish branch, landing, local checks, simulations and CI from target checks (passed, failed or pending). Say when local proof suffices. A waiver leaves skipped checks unverified. Give the next action, owner and blocker for gaps. Append the evidence to the notes and include only safe details in any PR description.

If the ground rules offer `--no-pr` and the goal needs no pull request of its own, follow those instructions first. After submitting that proposal, declare completion and stop here.

Open draft pull requests. If the ground rules name the pull request of this goal, open none: push its branch, and follow them.

The branches are in `{{state}}/segments.json`. If there is no such file, there is one branch, `{{branch}}`, and its pull request goes to `{{target}}`. For each branch, in order:

1. Push it. Never force a push.
2. Create a draft with `gh pr create --draft --base <base> --head <branch>`. If there already is an open pull request for the branch, update its description and its base (`gh pr edit --base`) instead. If its pull request was merged and the branch has new commits, open another one.
3. Follow the template of the repository if it has one. Otherwise describe the purpose, the approach, and what a reviewer should look at. Say why it is safe to release on its own.
4. If a person has to do something before this may be merged, such as a setting, an account or a step in production, or if something else has to be in production first, write it into `{{state}}/before-merge.md`, one line for each, with the pull request that it is about if there are several. Their order among each other needs no line. What has to be done after the merge goes into `{{state}}/after-merge.md`. If there is nothing, write no file. Say both in the description too. A decision about the work itself is nothing to do before the merge. If one is still open, open no pull request, and ask for a human decision.
5. If it builds on another pull request, link that one at the top and say that it has to be merged first.

Do not mark anything as ready for review, and do not merge.

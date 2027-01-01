Compare the brief and `{{state}}/notes.md` with target environment observations. In report, review card, notes and any proposal to skip a PR, cite revision and distinguish branch, landing, local tests, simulations and CI from target results (passed, failed or pending). Explain sufficient local proof or gaps, next action, owner and blocker. Waived checks remain unverified. Share only safe details in PRs.

If the ground rules offer `--no-pr` and the goal needs no pull request of its own, follow those instructions first. After submitting that proposal, declare completion and stop here.

Open draft pull requests. If the ground rules name the pull request of this goal, open none: push its branch, and follow them.

Use `{{state}}/segments.json` or, if absent, `{{branch}}` targeting `{{target}}`. For each branch in order:

1. Push it. Never force a push.
2. Create a draft with `gh pr create --draft --base <base> --head <branch>`. If there already is an open pull request for the branch, update its description and its base (`gh pr edit --base`) instead. If its pull request was merged and the branch has new commits, open another one.
3. Follow the template of the repository if it has one. Otherwise describe the purpose, the approach, and what a reviewer should look at. Say why it is safe to release on its own.
4. List prerequisites and post-merge actions in the description and respectively `{{state}}/before-merge.md` and `{{state}}/after-merge.md`. One per line with PR if several. Include external dependencies, omit stack order and omit empty files. For an unresolved decision about the work open no PR and ask for a human decision.
5. If it builds on another pull request, link that one at the top and say that it has to be merged first.

Do not mark anything as ready for review, and do not merge.

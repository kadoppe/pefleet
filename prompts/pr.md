Open draft pull requests.

The branches are in `{{state}}/segments.json`. If there is no such file, there is one branch, `{{branch}}`, and its pull request goes to `{{target}}`. For each branch, in order:

1. Push it. Never force a push.
2. Create a draft with `gh pr create --draft --base <base> --head <branch>`. If there already is an open pull request for the branch, update its description and its base (`gh pr edit --base`) instead. If its pull request was merged and the branch has new commits, open another one.
3. Follow the template of the repository if it has one. Otherwise describe the purpose, the approach, and what a reviewer should look at. Say why it is safe to release on its own.
4. If it builds on another pull request, link that one at the top and say that it has to be merged first.

Do not mark anything as ready for review, and do not merge.

If the ground rules offer `--no-pr` and the goal needs no pull request of its own, follow those instructions first. After submitting that proposal, declare completion and stop here.

Divide the finished work into branches that can be reviewed and released one after the other. Do not change what the code does.

1. Count `git diff --numstat {{base}}...{{branch}}` changes excluding tests, generated files and docs. Keep a single segment on `{{branch}}` when:
   - The change only deletes, moves or replaces mechanically, however large it is.
   - It has one concern and up to about 500 lines. This is a guide and not a limit.
   - No part is safe to release on its own, whatever the size. Never split only to get below the number.
2. Otherwise split by independently releasable concerns, even below the guide. For large concerns separate safe stages. Prefix each branch with `{{branch}}-`. Start at `{{base}}`, then branch from each predecessor. Use `git checkout {{branch}} -- <paths>` and commit.
   If the branches exist from an earlier round, keep them. Add your commits on top and merge each branch into the next one. Never recreate a branch that was pushed. If you divide the work differently, use new names.
3. Write `{{state}}/segments.json`, in the order in which the branches have to be merged:

```json
{"segments": [
  {"name": "schema", "branch": "{{branch}}-schema", "base": "{{target}}", "releasable_why": "adds a column that nothing uses yet"},
  {"name": "api", "branch": "{{branch}}-api", "base": "{{branch}}-schema", "releasable_why": "only adds an endpoint"}
]}
```

- `base` is the branch that the pull request goes to: `{{target}}` for the first one, and the branch before it for the others.
- The last branch has to contain exactly the same files as `{{branch}}`. Check it with `git diff {{branch}} <last branch> --`.
- Keep `{{branch}}` as it is. There is one exception: if branches from an earlier round have fixes that `{{branch}}` lacks, keep those fixes, and merge the last branch into `{{branch}}` once it has everything.
- Reconsider any split without an independent release rationale.

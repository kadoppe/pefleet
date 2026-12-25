If the ground rules offer `--no-pr` and the goal needs no pull request of its own, follow those instructions first. After submitting that proposal, declare completion and stop here.

Divide the finished work into branches that can be reviewed and released one after the other. Do not change what the code does.

1. Estimate the size: add up the changed lines in `git diff --numstat {{base}}...{{branch}}`, without tests, generated files and documents. Use a single segment with the branch `{{branch}}` in these cases:
   - The change only deletes, moves or replaces mechanically, however large it is.
   - It has one concern and up to about 500 lines. This is a guide and not a limit.
   - No part is safe to release on its own, whatever the size. Never split only to get below the number.
2. Otherwise, also with fewer lines if two or more concerns are mixed, find parts that are safe to release on their own, by concern, or within one concern that is too large, for example a schema change before the code that uses it. Create the branches with names that start with `{{branch}}-`. Start the first one from `{{base}}` and each further one from the branch before it. Take over the files with `git checkout {{branch}} -- <paths>` and commit.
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
- If you cannot say why a part is safe to release on its own, divide the work differently, or not at all.

Divide the finished work into branches that can be reviewed and released one after the other. Do not change what the code does.

1. Look at the size with `git diff --shortstat {{base}}...{{branch}}`. Up to about 1000 changed lines, do not split: use a single segment with the branch `{{branch}}`.
2. Otherwise find parts that are safe to release on their own, for example a schema change before the code that uses it. Create the branches with names that start with `{{branch}}-`. Start the first one from `{{base}}` and each further one from the branch before it. Take over the files with `git checkout {{branch}} -- <paths>` and commit.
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
- If you cannot say why a part is safe to release on its own, divide the work differently.

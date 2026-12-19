### Fixed

- `github/screenshots` no longer counts the files that a goal's branch gets by merging the branch it is meant for, such as `main` or `origin/main`. It compares from where the branch has left that branch, as the page of a pull request does, so a goal that only stays current is not asked for a screenshot. A goal on top of another one is still compared from where it started.

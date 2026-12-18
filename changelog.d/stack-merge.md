### Fixed

- `github/merge` merges a pull request that GitHub treats as part of a stack. GitHub refuses the usual merge for those, so it asks for the asynchronous merge and waits until the pull request is merged. If that takes longer than about 50 seconds, it ends with `30`, and the next call with the same permission says `0` once the pull request is merged. It still deletes no branch. This was tried only with a stand-in for GitHub.

### Changed

- `github/mergeable` no longer refuses a pull request in a stack on GitHub. It lists the open pull requests above the next one with the permissions that they would need, also as `above` with `--json`. The skill `operate` merges a stack one after the other with those permissions, after one yes of the person.

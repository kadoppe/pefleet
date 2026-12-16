### Changed

- Every request tells the worker what to do if a skill, a command or a file that it was told to use is not there: ask you if the result depends on it, and otherwise go on and say what was missing and what it used in its place. So a goal can now stop where its worker took something else before and did not say so. If a step or a rule of yours says itself what to do then, that counts. See [What a worker reads](https://github.com/kadoppe/pefleet/blob/main/docs/PIPELINES.md#what-a-worker-reads).

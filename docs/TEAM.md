# Sharing pefleet with a team

## Sharing with a team

A repository can bring rules, checks and settings for everybody who works on it with pefleet. Put them into `.pefleet-project` at its top, and commit them:

```
.pefleet-project/
  settings.conf      NAME=value
  setup              an executable that prepares a new worktree
  rules/             all.md, <step>.md
  prompts/  pipelines/  extensions/
```

All of these are optional, and work like those in `$PEFLEET_HOME`. A check can use other files in the directory through `$(dirname "$0")`, but should not write there: pefleet stops if its copy is not what you have allowed.

This directory cannot have [notes for the agent that looks after the queue](OPERATING.md#notes-for-the-agent-that-looks-after-the-queue). That agent may approve and push, and takes them for the words of the person it works for.

A [`.worktreeinclude`](WORKTREES.md#copying-untracked-files) beside this directory is treated like a part of it: `pefleet allow` shows both, and you allow both at once. Only if a project has that file alone, no work stops before you have allowed it.

**The directory counts as it is committed on the base branch** (`PEFLEET_BASE`). Until you have allowed a version that names one, that is `HEAD` of the main checkout, unless you have set it yourself. And pefleet uses only a copy of it that you have allowed, because these files are programs that run on your machine, and instructions to agents that may run without permission checks. So a clone, a pull, another branch and the commit of a worker change nothing by themselves.

**These files can also let gates open without you.** A pipeline of the project can have [`approve_if`](GATES.md#gates-that-open-by-themselves), and the project can bring the conditions. Look for that before you agree. `PEFLEET_APPROVE_IF=0` in your own `pefleet.conf` switches it off, and a project cannot set that. Nor can it set what the [shipped conditions](GATES.md#shipped-conditions) count as a document, as small or as protected, so everybody says that for themselves. But it can set `PEFLEET_BASE`, and with it a branch that they compare with.

```bash
pefleet allow
```

This shows all files the first time, and what is new later, with a summary at the end. A line that is too long for the terminal goes on in the next one after a `~`. Then it asks. If you agree, pefleet keeps a copy in `$PEFLEET_HOME/project`.

- **Nothing allowed yet:** `add`, `adopt`, `start`, `run`, `tick`, `continue`, `accept` and `change --pipeline` stop and say so. `doctor` names it among the things that stop a goal, and the other commands only mention it.
- **New in the team?** With the [skills for Claude Code](OPERATING.md#skills-for-claude-code), say "Show me pefleet with a small goal". The agent goes through these files with you first.
- **A new version on the base branch:** pefleet goes on with the one that you have allowed, and mentions the new one. A running daemon sends one notification for it.
- **A running daemon keeps the version with which it was started.** After `allow`, use `stop` and then `start`. The workers stay.
- **If git cannot tell,** for example because the base branch is missing, pefleet goes on with what you have allowed and says so.
- **To work without all this,** set `PEFLEET_PROJECT=0` in your `pefleet.conf`.
- **Without a terminal,** `allow` only shows the files and prints the command that allows exactly this version, such as `pefleet allow 5fe98feb313d4a91c1bff658c4fb284115b3bf43`. With `.worktreeinclude`, a version has two such numbers with a `+` in between. An agent that looks after your queue can ask you and then run it. Nothing can prove that it asked.
- **To try something that is not merged yet,** put it into your own `.pefleet`.

### What wins

Yours comes first, then what the project brings, then what comes with pefleet.

| | |
|---|---|
| Prompts, pipelines, checks and watchers | The first file with the name counts |
| Rules | All are sent: those of the project, then yours. If both have some, the request says that yours count where they contradict |
| Files to copy | All are copied: those that `.worktreeinclude` names, and yours |
| Setup | `add --setup`, then your `PEFLEET_WORKTREE_SETUP`, also if it is empty, then the file `setup` |
| Settings | `pefleet.conf` and the environment, then the project, then the default. A setting that you have left empty leads to the default |

So everybody can replace a check of the team on their own machine. What has to hold for everybody belongs into CI. `pefleet check` lists what of yours takes the place of something of the project.

What counts if a prompt, a rule and the other parts of a request contradict each other is in [What a worker reads](PIPELINES.md#what-a-worker-reads).

### Settings of a project

`settings.conf` is not a script. Each line is `NAME=value`, and the value is taken as it is, without quotes, variables or commands. A comment needs a line of its own that begins with `#`.

```
# Where goals start from
PEFLEET_BASE=origin/main
PEFLEET_TIMEOUT_MIN=120
PEFLEET_GITHUB_CI_IGNORE=^(preview|nightly)
```

A project can set only these:

- `PEFLEET_BASE`, `PEFLEET_TIMEOUT_MIN`, `PEFLEET_SETUP_TIMEOUT_SECS`, `PEFLEET_EXTENSION_TIMEOUT_SECS`
- for the [checks and watchers that come with pefleet](PIPELINES.md#shipped-pipelines-and-checks): `PEFLEET_REVIEW_AGENT`, `PEFLEET_SCREENSHOT_PATHS`, `PEFLEET_SCREENSHOT_IGNORE`, `PEFLEET_GITHUB_CI_IGNORE`, `PEFLEET_GITHUB_CLOSE_STALE`

It cannot choose the agent or its arguments, the terminal, or the programs that pefleet calls. A version that sets anything else cannot be allowed, and neither can one with a `PEFLEET_BASE` that your repository does not have. If the branch has another name there, set `PEFLEET_BASE` in your `pefleet.conf`. A version is also refused if one of its pipelines has a [key that pefleet does not know](PIPELINES.md#steps-and-gates). If that key needs a newer pefleet, update. The same goes for a pipeline that names a [base](PIPELINES.md#on-top-of-a-shipped-pipeline): what everybody runs would then change with the pefleet of each person, so a pipeline of the project lists all of its steps.

### What `allow` does not cover

- **What a check or the setup calls in the worktree.** If a check runs `make test`, the worker can change the Makefile. What a worker must not change belongs into `.pefleet-project`.
- **A worker that wants to get around it.** Nothing confines a worker, not even [`PEFLEET_SANDBOX`](REFERENCE.md#trying-things-in-a-sandbox). One without permission checks can write to `$PEFLEET_HOME`, or run `pefleet allow`. This only keeps its normal work, such as edits, commits and merges, from changing its own checks.
- **Other files of the repository that programs read by themselves,** such as `.claude/`.
- **Files that match a pattern later.** `.env*` also copies the `.env.production` of next month. And `.gitignore`, which nobody has to allow, decides with the patterns what is copied. The one of the branch that a goal starts from [has to ignore it too](WORKTREES.md#copying-untracked-files).

### Moving over

1. Copy what everybody needs from your `.pefleet` to `.pefleet-project`: rules, prompts, pipelines and `extensions/`. Save the setup as an executable file `setup`, and write the shared settings to `settings.conf`. Take out what is only true on your machine. Make sure that `.pefleet/` is in `.gitignore`, and merge this like any other change.
2. Pull, so that your main checkout has the directory. Then use `pefleet stop` and `pefleet allow`.
3. Delete your own copies of what is shared now. Otherwise they go on winning. `pefleet check` lists them. Then use `pefleet start`.

Goals in the queue go on, as long as the names of the files stay the same. Everybody needs a version of pefleet that knows `.pefleet-project`. An older one ignores it without a word.

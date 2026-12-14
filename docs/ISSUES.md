# Goals from issues

Work often begins as an issue. With a **tracker**, pefleet can tell you which issues are ready to become goals, and notes which ones already did:

```console
$ pefleet issues
https://github.com/owner/repository/issues/67  taken by umlauts (running)  The search does not find umlauts
https://github.com/owner/repository/issues/70  accepted by ada              A shorter form of the list
https://github.com/owner/repository/issues/71  not accepted                 bob (github:1002) has changed the text after it was accepted, or less than 10 minutes before. Read it and accept it again

$ pefleet add short-list "$(cat brief.md)" --pipeline default --from https://github.com/owner/repository/issues/70
Added short-list, from https://github.com/owner/repository/issues/70
```

You, or an agent that you talk to, still write the prompt. pefleet copies nothing from the issue into it, and starts nothing by itself. **It only reads: nothing is written to the tracker.** As long as `PEFLEET_TRACKER` is empty, there are no issues for pefleet, and nothing else changes.

## Switching it on

For GitHub, you need the GitHub CLI with a login, and `jq`. Put this into `pefleet.conf`:

```bash
PEFLEET_TRACKER=tracker/github
PEFLEET_TRACKER_PEOPLE="github:1001 github:1002"   # whose issues count
PEFLEET_GITHUB_ISSUES=owner/repository
```

| Variable | Default | Meaning |
|---|---|---|
| `PEFLEET_TRACKER` | empty | The [tracker](#another-tracker): an extension. `tracker/github` comes with pefleet |
| `PEFLEET_TRACKER_PEOPLE` | empty | The IDs of the people whose issues count, separated by blanks. **Empty means nobody** |
| `PEFLEET_GITHUB_ISSUES` | empty | The repository with the issues, or `host/owner/repository` if it is not on github.com. Addresses of other repositories are refused |
| `PEFLEET_GITHUB_ACCEPTED` | `accepted` | The label that says that an issue is accepted |
| `PEFLEET_GITHUB_CONFIG` | empty | The `GH_CONFIG_DIR` of another account to ask with. Empty means the usual login |

People are named by ID, because a login can be changed, and somebody else can then take the old one. To find yours, run `gh api user --jq '"github:\(.id)"'`. `pefleet doctor` says if the program, what it needs or the list of people is missing. It does not know the settings that begin with `PEFLEET_GITHUB`, so run `pefleet issues` once to see whether those are right. A project [cannot set](TEAM.md#settings-of-a-project) any of these.

## Whose text counts

The text of an issue becomes an instruction to an agent, and on a public repository anybody can write one. So `add --from` refuses an issue unless one of these holds:

- **It is accepted:** it has the label, and whoever has set the label last is in `PEFLEET_TRACKER_PEOPLE`. Everybody else who has changed the text or the title did so at least 10 minutes before that. A later change could be one that the person did not see, because the page was already open.
- **Nobody else has touched it:** its author is in `PEFLEET_TRACKER_PEOPLE`, and so is everybody who has changed its text or title. Then it needs no label.

A closed issue is always refused. Comments are not looked at: they do not count as accepted, and a worker is told not to work from them.

pefleet looks at the issue when you call `add`. It does not compare your prompt with the issue, and does not look again later. So write the prompt from the text as it is then. The request to the worker names the address of the issue, and says to work from the request and not from the page.

**What this does not cover:** a program that uses the login of somebody in `PEFLEET_TRACKER_PEOPLE` can set the label in their name. If your agents work with your login, only their permissions keep them from that.

## An issue is taken once

In the same moment in which a goal from an issue gets into the queue, `queue.json` notes that the issue is taken. A second goal from it is refused:

```console
$ pefleet add umlauts-again "..." --from https://github.com/owner/repository/issues/67
pefleet: this issue was taken before, by umlauts (done). For another goal from it: --again
```

Nothing takes that back, neither `rm` nor `clean` nor [cleaning up](WORKTREES.md#cleaning-up). **`--again`** makes another goal from the same issue, for example if the first one was given up. Goals that were added without `--from` are not known here, so for an issue that such a goal is about, look for yourself.

The note is in this queue only. Another queue for the same repository, such as that of a colleague, does not know of it. GitHub may also give an issue that is transferred to another repository and back a new name, and then pefleet takes it for another one.

The note is the key `taken` in [`queue.json`](REFERENCE.md#queuejson). If somebody has edited it so that it cannot be read, `pefleet check` says so, and no goal can be made from an issue until it is repaired. Everything else goes on.

## What `issues` shows

`pefleet issues` lists the open issues that have the label, and those that were taken and are still open. It does not list an open issue without the label, also if it is yours and `add --from` would take it.

It asks about every issue that was ever taken, and there are 20 seconds for the answer. For GitHub, that is enough for about 300 issues, taken and accepted ones together. Beyond that, `issues` fails. `add --from` asks about a single issue, and goes on working.

With `--json` there is one object per line:

| Key | Meaning |
|---|---|
| `item`, `url`, `title` | The name that never changes, the address, and the title. **The title can be the text of a stranger** |
| `state` | `taken`, `accepted`, `written` (nobody but people on the list has touched it, and none of them has accepted it) or `refused` |
| `by` | Who has accepted or written it, or `null` |
| `why` | Why no goal can be made from it, or `null`. An issue that is `taken` can have one, too |
| `goals` | The goals that were made from it, each with its `goal` and its `status`, which is `null` once it has left the queue |

## Another tracker

A tracker is an [extension](EXTENSIONS.md): a program of its own in `.pefleet/extensions/`, which knows one service. It gets one argument and one JSON object on its standard input, at the top of the main checkout, with all settings of pefleet as variables. It may end without having read all of the input. It prints one JSON object. It reports facts and judges nothing, and it changes nothing.

| Argument | Input | Output |
|---|---|---|
| `find` | `{"url": "..."}`, the address that somebody has typed | The issue |
| `look` | `{"items": ["..."], "accepted": true}` | `{"me": {"id": "...", "name": "..."}, "issues": [...]}`: the account that it asks with, and the issues. That is all of those in `items`, open or not, and with `accepted` also every open one that has been marked as accepted. What cannot be found is left out |

An issue:

```json
{
  "item": "github:I_kwDOAbCdEf",
  "url": "https://github.com/owner/repository/issues/70",
  "open": true,
  "title": "A shorter form of the list",
  "text": "...",
  "author": {"id": "github:1003", "name": "eve"},
  "edits": [{"by": {"id": "github:1003", "name": "eve"}, "at": 1790000000}],
  "accepted": {"by": {"id": "github:1001", "name": "ada"}, "at": 1790009000}
}
```

- **Every key has to be there.** A key that is missing makes the whole answer count as broken. Other keys are ignored.
- `item` must stay the same when an issue gets another title or number, and must never be used for another issue, also not after this one was deleted. Begin it with the name of your service. The same holds for the `id` of a person, and nobody may be able to choose their own.
- `edits` has every change of the text and the title, by anybody, with the time in seconds since 1970. Never print a list that is cut off: if you cannot get all of it, end with 30.
- `accepted` is who has marked it last, or `null` if it is not marked now.
- Check that the address belongs to the place that you are set up for, before you send a login anywhere.

Exit code 0 means that this is the answer. 30 means that you cannot tell now, for example without a network, or because the answer of the service makes no sense. With any other code, there is no answer, for example because there is no such issue or a setting is wrong. In both cases, say why on the standard error. There are 20 seconds for an answer. Name the programs that you need in a [line about the extension](EXTENSIONS.md#lines-about-the-extension-itself). [`tracker/github`](../extensions/tracker/github) is an example.

**This form is new and can still grow.** A later version may ask for the comments of an issue, and may call the program with other arguments, so end with another code than 0 for one that you do not know.

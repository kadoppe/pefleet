---
name: learn
description: "Show a person how pefleet works with one small, real goal in their repository, from adding it to approving or rejecting the result, and clean up afterwards. Use when the person is new to pefleet and wants to try it, learn it or see how it works. Also in a team that has set it up already. Not for real work in the queue, and not for a worker that pefleet has started."
---

# Learn pefleet with one small goal

## Before you begin

1. If asked to end with `PEFLEET_DONE`, follow the worker request. Leave this skill and the queue alone.
2. **Before asking for a decision**, even before a goal exists, read [the card rules](../operate/cards.md) and check for an existing card. Repeat for pending decisions when you switch skills, resume or receive a reply. If unavailable, stop and report the decision and blocker.
3. Run `pefleet help`. If missing, explain pefleet and point to “Install” in README. Never substitute your own agents. Without `wait` offer “Updating” first. Updates affect all repositories and running daemons need a restart. Get consent before installing or updating.
4. Run `pefleet check` for STATE. Advice alone changes nothing. Before proposing `pefleet init`, check for wrappers or existing queues. Get consent and exclude `.pefleet/` from Git.
5. Use only commands and options in help. Match `pefleet --version` to `https://github.com/kadoppe/pefleet/raw/v<version>/README.md` and its Documentation. Use main only for background.
6. Use the person's language and listed names like `pefleet:learn`. Skip unsolicited suggestions already made or declined.

## For this skill

- **This skill needs pefleet 0.7.0.** If `pefleet help` does not list `doctor`, `allow` and `start`, say so and offer the update as above. Do not replace a missing command with steps of your own.
- Explain unfamiliar terms as needed.

## 1. Is everything ready?

1. **Git has to ignore the queue,** before you run `pefleet init` or `pefleet allow`, which write to it. `git check-ignore -q .pefleet/queue.json` fails if it does not. Then propose the line `.pefleet/` in `.git/info/exclude` (`git rev-parse --git-path info/exclude` has the path, also in a worktree), which changes no file of the repository. If editing is refused, give them the line to add themselves, and go on when it is there.
2. Run `pefleet doctor`. What would stop a goal comes first.
   - **No terminal for the workers, or another one than the person uses:** do what "The machine" in the skill `setup` says, and come back here.
   - **The project has files that are not allowed yet.** This is usual for somebody who joins a team. Run `pefleet allow`, which only shows them if there is no terminal. Sum them up: programs that will run on this machine, instructions for agents, ignored files that are copied, and any `approve_if`, with which a gate opens without a person. Ask. After a yes, which counts for this version only, run exactly the command that it has printed.
   - For anything else, use the repair that it names.
3. Look for `PEFLEET_WORKTREE=0` in `STATE/pefleet.conf` and, with `printenv`, in the environment. Workers would then change the files of the person directly, and nothing below would be true. Do not go on here, and offer the throwaway repository of "Quick start" in the README.
4. Run `pefleet list`. **If there are other goals, the daemon would start them too.** Say which, and ask whether that is all right, and whether another session looks after this queue. If they do not want these goals to start, offer the throwaway repository. If a daemon is running already, which `doctor` says at its end, a goal starts as soon as it is added.
5. Keep what `git status --short`, `git worktree list` and `git branch` say now, to compare at the end.

## 2. Say what a worker may do

Do this before you add anything, in the language of the person and not only as a link:

> **A worker is an agent running on your machine as you.** Claude Code is the default. A worker can use your files, credentials and network as far as its own permissions allow. Its worktree keeps changes apart. pefleet adds no sandbox. Only you answer dialogs in the worker's terminal. For Claude Code, pefleet may allow `pefleet card` and, in newer versions, writing the goal's `notes.md` outside the repository. Check `/permissions` there. Codex workers use their own sandbox and approval settings. Choosing the agent you talk to changes none of this.

Look for `PEFLEET_AGENT_ARGS` and `PEFLEET_AGENT_KIND` in `STATE/pefleet.conf` and, with `printenv`, in the environment. Name what is set, because the first can switch off what the text says about asking, and with the second a worker may be another agent. A daemon that runs already may have been started with other values. Say that you change no permission unless they ask for it.

## 3. Choose the goal

Look for two or three, show them, and recommend one. It should be

- useful enough to keep, and done in a few minutes
- a change in one or two files that can be read in two minutes
- possible without network, secrets, new packages or the running application
- in no file with uncommitted changes, and not in work that somebody has begun on another branch. The worker starts from a commit and does not see what is uncommitted

If none fits, offer the throwaway repository in the README “Quick start”.

## 4. Add it

Show the person the text of the goal and these two steps. If the project has a pipeline, say that this goal does not use it, because here approving should only end the goal.

```json
[
  { "name": "work", "prompt": "Do what the goal says, and nothing else. Run the tests that it can affect, if there are any. Commit your work." },
  { "name": "look", "type": "gate", "note": "read the difference, then approve or reject" }
]
```

Say that nothing is pushed: pefleet does not do it, and it tells the worker not to. That is an instruction and no lock. As in this session, the worker sends what it reads to its model.

If the daemon is running, include the immediate start in the decision to add the goal. Otherwise ask separately about starting the daemon. With permission to add, write the steps to `STATE/learn-steps.json`, and add the goal with `pefleet add --steps-file` and an ID such as `first-goal`. If that ID or the branch `pefleet/first-goal` is taken, use another one. One paragraph without headings is enough for such a goal, and can be passed in single quotes if there is no single quote in it. Otherwise write it to a file in the temporary directory of your session, or elsewhere outside the repository, and pass `--prompt-file FILE` in place of the text if `pefleet help` lists that, or else `"$(cat FILE)"`. If `STATE/policy.md` exists and `pefleet help` lists `--fits`, say so when you ask, and add `--fits 'a goal for learning pefleet, removed afterwards'`. Then run `pefleet doctor` again.

## 5. Start and watch

1. If the daemon is stopped and permission to start it is missing, wait. Run `pefleet next`. If it names another goal that the person does not know about, ask again. Then run `pefleet start`. If `doctor` says that it has to be started inside a pane of Herdr, and this session is in none, ask the person to run it there.
2. Run `pefleet list` once, and explain the line of the goal. Say where the worker can be watched, and suggest a look. It depends on the terminal, see "Terminals and agents", "Workers in tmux" and "Workers in Orca" in the documentation.
3. Wait as the skill `operate` says, with one `pefleet wait` at a time. If another session looks after this queue, as the person has said, leave `wait` to that one, and ask the person to tell you when the notification comes.

What can happen on the way:

- **The worker asks for something.** This is what permissions look like in practice. Say where it is. The person answers there, and you never do.
- **The goal is parked,** which means that it waits because something is wrong. Explain the reason that `list` gives. If the setup has failed, its output is in `STATE/setup`. Repair the setting with the person, restart the daemon if `pefleet.conf` has changed, and use `pefleet continue`. For everything else, call the skill `operate` and read its [parked.md](../operate/parked.md).

## 6. At the gate

1. Show the difference. `pefleet gates` has the branch, and `base_commit` of the goal in `STATE/queue.json` is where it began. Keep the commit that `git rev-parse <branch>` prints, and show `git diff <base_commit> <that commit>`. Say in two sentences what has changed, and whether you would take it.
2. Explain the three answers, and ask for one:
   - **Approve:** here this only ends the goal, and no branch of theirs moves. Say what it does in the pipeline for real work in this repository.
   - **Reject with a sentence:** the same worker goes on with that, and the goal comes back to this gate. Recommend it if something can be better, and not for practice.
   - **Throw it away.**
3. **Their answer is about the commit that you have shown.** If the branch is at another one by now, show what is new and ask again. Otherwise do what they say: `pefleet approve ID`, or `pefleet reject ID "the sentence"`, after which you wait again and come back to 1.

## 7. Keep it or not, and clean up

Show what you are going to do. Separate a decision to merge from permission to delete or clean up. **Keep this order.** After `rm`, pefleet no longer knows the worktree and the worker. Only if `pefleet help` lists `rm <id> [--keep]` does `rm` end them too, and `clean` before it does no harm.

| | To keep the work | To throw it away |
|---|---|---|
| 1. End the goal | It is approved | `pefleet done ID`, if it is not approved |
| 2. Remove the worktree, and close the worker | `pefleet clean ID` | `pefleet clean ID` |
| 3. The branch | Merge the commit that they have seen into the branch that is checked out, and delete the branch with `git branch -d`. Or leave it, if work goes through pull requests here: pushing it is up to the person | `git branch -D BRANCH` |
| 4. Remove the goal from the queue | `pefleet rm ID` | `pefleet rm ID` |

- **Before a merge:** name the branch that is checked out when you ask. If it is not the one from which the goal started, or `git log --oneline HEAD..BRANCH` has commits that they have not seen, do not merge. Leave the branch and say why.
- **If the merge stops at a conflict,** use `git merge --abort`, leave the branch, and say so. Do not resolve it here.
- If `clean` keeps the worktree, say why, and do not go on before that is settled.
- Then remove `STATE/learn-steps.json`, and the directory `<repository>.worktrees` with `rmdir`, which refuses if anything is in it. If permission is refused, give them the command.
- The daemon ends by itself when nothing is left to do. If other goals are there, leave it running.

Compare with what you kept in section 1, and show that. Say what stays: `.pefleet/` with the queue and the log, which git ignores, the line for that if you have added one, and the commit or the branch if they wanted it.

## 8. For every day

End with no more than this:

- "Let pefleet do ..." in this session adds goals, and "How is the queue?" looks after them.
- `pefleet list` shows them.
- `pefleet approve ID` and `pefleet reject ID "why"` answer at a gate.

Name the pipeline for real work in this repository. If that is not settled, offer the skill `setup`.

When interpreting insights, distinguish time waiting on a condition from the person's time. Where available, subtract `parked_condition_secs` from `parked_secs`. Named question durations belong to cards and can overlap goal time. Do not add the two totals.

For recurring waits and card timing in `insights --json`, see [What slows them down](../operate/slow.md).

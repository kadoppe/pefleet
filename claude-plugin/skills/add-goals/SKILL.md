---
name: add-goals
description: Turn a wish into goals for pefleet and add them to its queue. Use when the person wants work done by pefleet or by several agents in parallel, wants to queue, plan or split work for it, or asks whether something is worth a goal. Not for a worker that pefleet has started, and not for doing the work yourself.
---

# Add goals to the queue of pefleet

A worker gets only the text that you write. It does not know this conversation, and it takes every condition literally. So the work here is to decide and to write well, not to type the command.

## Before you begin

1. **Are you a worker?** If your request tells you to end with a line that begins with `PEFLEET_DONE`, pefleet has started you for one goal. Do that request, and leave the queue alone. This skill is not for you.
2. Run `pefleet help`.
   - **There is no such command:** say what pefleet does and that it is missing, and point to "Install" in the README. Install it only after a yes. Do not imitate it with agents of your own.
   - **The list has no `wait`:** this pefleet is older than 0.5.0, too old for this skill. Say so, and offer the update as in "Updating" in the documentation. Ask first, because it concerns every repository on this machine that uses pefleet, and daemons that run go on with the old version until they are restarted.
3. Run `pefleet check`. It prints the directory with the state, called STATE here. If there is no queue, ask whether to create one with `pefleet init`. `.pefleet/` then has to be in `.gitignore`.
4. **Do not guess commands and options.** `pefleet help` has them. The rest is in the documentation of the installed version. Find the sections of its README with `curl -sfL https://github.com/kadoppe/pefleet/raw/v<version>/README.md | grep -n '^#'`, with the number from `pefleet --version`, and print the one you need with `sed -n` in place of `grep`. If it is not among them, the table below "Documentation" there says which file in `docs/` has it. Fetch that file in the same way. If there is none for that version, take `main` in place of `v<version>`.
5. Talk to the person in the language that they use.

## 1. Does it fit?

- **Look for what has been decided before:** the instructions for agents in the repository, its documents about plans, its issues, `pefleet list`, and what the person has said. You are looking for priorities, and for work that was stopped on purpose.
- **If the wish contradicts a decision, say so before you add anything, also if the wish is the person's own.** They may have forgotten it. Quote the decision, say where it is, and ask what counts now.
- **Is pefleet the right tool?** It is, for work that keeps an agent busy for a while, for several pieces at once, and for work that should stop for a review. It is not for one small change, for a question, or for something that needs the person all the time. Say so then, and offer to do it directly.

## 2. Check the facts

- Is it still needed? Look at the code, the recent commits, and the open branches and pull requests, also those of other people. If it is about a bug, is the bug still there?
- Is everything that it builds on committed? A goal starts from a commit and does not see uncommitted changes. "Starting point" in the documentation says from which one.
- Keep what you found. It goes into the brief as a fact, so that the worker does not have to find it again. Mark what you only assume.

## 3. Cut the work into goals

One goal is one result that a person can look at and accept or refuse by itself. Split by result, not by layer or by file. If one half cannot be judged without the other, it is one goal.

| Between two goals | Use |
|---|---|
| Nothing | Nothing. They run at the same time |
| B needs the finished result of A | `after` A |
| B needs only what A has ready after one of its steps, and can live with later changes of A | `after` `A@STEP`, with the step that comes **after** that one. It means that A has arrived there. For the result of `design`, that is the next step |
| Both rewrite the same files | `after`, so that the second starts from the result of the first. Or make it one goal |
| They must not run at the same time, because both use the same database, port or device | `resources`, with a name for that thing |

`after` is not for importance: a goal that waits for no reason makes everything slower. A few conflicting lines are no reason either, and `resources` do not prevent conflicts: the second goal still starts without the work of the first.

If `pefleet help` lists `focus`:

**Give each goal the theme that its subject belongs to,** with `--theme`. `pefleet focus` shows the themes that there are. Take one of them if it fits. Make up a new one only if several goals will share it, and leave it out if none fits. A theme says what a goal is about, not how important it is: never choose one because it is in focus.

If the person says that something has to come first, ask whether they mean this goal or everything of this kind:

- **This goal:** use `--first`. If the answer says that others go first all the same because of the focus, tell the person, and change neither the theme nor the focus for that by yourself.
- **Everything of this kind:** propose a focus, and set it only after a yes.

## 4. Choose a pipeline

Look in `STATE/pipelines` first. What the person has put there was made for this project. For the others, see "Shipped pipelines and checks" in the documentation, and ask two questions:

- **How does it begin?** With a design, if there are several good ways or a mistake is hard to take back. Otherwise with the implementation.
- **Where does it end?** In a pull request or on the local branch. Take what this repository does.

A pipeline need not have a gate where you expect one. If a person has to read the design before any code is written, see that there is a gate after it, or write steps of your own. **Without a pipeline or steps there is no gate at all.** That is only for work that nobody has to look at first.

**For a trial or a small investigation,** where the person only says in the end whether to keep it, write steps that end with a gate, and mark that gate with `"quick_decision": true`. Then it does not wait behind long reviews. Do so only if the table of keys in "Steps and gates" in the documentation of the installed version has it, because older versions refuse it.

## 5. Write the brief

Leave out what would be empty.

```text
# <The result in one line>

<Why, and for whom.>

## Result
<What is different afterwards, as somebody would notice it.>

## Known
<Facts that you checked, with paths. Decisions already made, with the reason.>

## Open
<What the worker decides by itself, and what it has to ask about.>

## Enough proof
<What to check, how, and how often. What a later step does.>

## Not part of this
<What is near and tempting.>
```

- Describe the result, not each edit. Give the reason for every limit, so that the worker can decide a case that you did not think of.
- Avoid "as fast as possible", "in all cases" and "make sure that". A worker can spend hours on them.
- Write in the language of the project's own documents.

## 6. Say how much proof is enough

This is where vague briefs cost the most. A worker that reads "no slower than now" may measure a difference of one second again and again.

- For each condition, ask **what somebody would decide differently if it were not met.** If nothing, it is no condition. Leave it out.
- **A number comes with the difference that does not matter.** Not "the import must not get slower", but: "Time the import of the sample file once before and once after. Up to 20 % slower is fine. If it is more, say so in your notes and go on."
- Name the way to check, and how often. Once is the rule.
- Leave out what a later step, another goal or CI checks, and say who does it.
- Match it to the damage. A wrong label costs a minute, lost data does not.

## 7. Show them, then add them

1. **Show the goals before you add any:** for each the ID, the result in one line, the pipeline, what it waits for, how it is checked, and what you assumed. Offer the whole briefs. If a daemon is running, a goal can start as soon as it is added, so this is the moment for corrections. If `pefleet help` lists `focus`, also say the theme of each goal, and which goals will wait behind the focus.
2. If the person has asked for no questions, add what is clear. Leave out what contradicts a decision, and report both.
3. Add them, the ones that others wait for first. Write each brief to a file in the temporary directory of your session, or elsewhere outside the repository, with your tool for files and not with a command, so that quotes, `$` and backticks stay as they are. pefleet reads it once, so the file can go afterwards.

   If `pefleet help` lists `--prompt-file`:

   ```bash
   pefleet add ID --prompt-file FILE --pipeline NAME
   ```

   Otherwise this pefleet takes the brief only in the command, and Claude Code may ask the person about that:

   ```bash
   pefleet add ID "$(cat FILE)" --pipeline NAME
   ```

   If a goal is about an issue, and `pefleet help` knows `--from`, add `--from URL`. Then pefleet notes that the issue is taken, and refuses one that nobody who counts has written or accepted. That needs a setting: if pefleet says that it knows no tracker, leave `--from` out. **If it refuses the issue, do not add the goal without `--from` instead.** Say why it was refused, and let the person decide. Use `--again`, and the label that accepts an issue, only if the person says so. `pefleet issues` shows what is accepted or taken.

4. Run `pefleet check` and `pefleet list`, and compare them with what you have shown.
5. Say whether the goals will start by themselves: `pefleet wait --timeout-min 0` says whether a daemon is running, once it has no other news. Call it only if you know that no other session looks after this queue, because it takes the news away from that one. Otherwise say that you have not looked. Do not start a daemon unless the person wants that. The skill `operate` is about this.

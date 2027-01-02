# Running parallel coding agents from a queue of goals

This document explains the design decisions behind pefleet, the minimal implementation in this
repository, and the reasons for them. The two are meant to be read together.

To run one coding agent, it is enough for a person to watch its terminal. With three or five side by
side, the person loses track of which ones have finished, which ones are stuck, and what can start
next. The decisions below hand that tracking over to code.

The setup in mind is several interactive coding agents (here, Claude Code), each running in a
terminal that programs can control (here, [Herdr](https://herdr.dev),
[Rex](https://www.superlogical.com/rex), [tmux](https://github.com/tmux/tmux) or
[Orca](https://github.com/stablyai/orca)). The text says "the terminal" where a point holds for all
of them, and names one where it does not.

Unless the text says otherwise, observations from running the minimal implementation were made on
Herdr with Claude Code. They explain why a decision was made, and do not claim that the others behave
the same way. The last section lists what is not implemented.

## Overview and terms

There are four parts.

- **Goal**: the unit of work given to one agent. It has a prompt, dependencies, the resources it
  uses and its completion conditions.
- **Goal queue**: one JSON file with all goals and their state. It is the only source of truth for
  state.
- **Worker**: the agent in charge of one goal, together with its **place**, the workspace or session
  in the terminal where it runs.
- **Orchestrator**: the program that goes over the queue at a fixed interval. It starts workers,
  collects their results and hands goals over to a person. One pass is a **round**, and the process
  that keeps running rounds is the **daemon**.

The orchestrator never calls an LLM. Workers think about the content of a goal. The orchestrator
deals with three questions only: when to start, whether the work is finished, and whether to hand
over to a person. Everything below builds on this split.

A goal moves through these states:

```text
pending ----> launching ----> running ----> done
               ^     |        |  |  |
               |     |        |  |  +-----> gate ---> (a person approves or rejects, or conditions open it)
               |     |        |  +--------> waiting --+
               |     +--------+-----------> park ---> (a person resumes, accepts, finishes or rejects)
               |                                      |
               +--------------------------------------+
```

`park` means that the goal does not move on by itself and waits for a person. See "Timeouts and
park". The only thing that can happen without one is that it goes back to a gate. See "Landing". `gate` and `waiting` appear when a goal is split into steps. See "Carrying a goal through a
list of steps" and "Where to put gates". When a step is complete and the next one can begin at once,
the goal goes straight from `running` back to `launching`. A launch that is put off before its prompt is
sent goes back to `waiting`. One that has failed for a reason that may pass stays `launching` until there is another
attempt. See "Starting" under the differences between the terminals.

## Why dependencies and resources are declared separately

Two different kinds of constraint exist between goals.

One is order. The API cannot be implemented before the schema change is finished. This is declared
with `after`: a goal does not start until all the goals listed there are done.

The other is exclusion. When two goals change the schema, either may go first, but they must not run
at the same time. This is declared with `resources`: goals that name the same resource never run
together, unless it has several places.

```json
{ "id": "tags-schema",  "after": [],              "resources": ["db-schema"] }
{ "id": "archive-flag", "after": [],              "resources": ["db-schema"] }
{ "id": "tags-api",     "after": ["tags-schema"], "resources": [] }
```

Using `after` for exclusion makes a person invent an order that does not exist. Suppose
`archive-flag` were placed after `tags-schema` in this example. Whenever `tags-schema` stopped to
wait for a person, the unrelated `archive-flag` would be stuck until it was done, even if the
resource was free in the meantime. With `resources`, whichever goal can run takes the resource once
it is free. If several can, there is an order (see "Who goes first").

The reverse does not work either. Exclusion only promises that two goals do not run at the same
time. It says nothing about which one goes first.

Which goals can start should be a function of the queue and nothing else. A goal can start when its
state is `pending`, every entry in `after` is met, each resource it declares has a free place, and no
goal that is ahead of it needs one.
The minimal implementation puts this in one function, `claimable`. Because it is a function, the
same calculation can also show why a goal has not started (the WAITING-ON column of `list`).

Not every resource exists only once. Running all tests is declared as a resource because the machine is
slow, not because two runs would disturb each other. So a resource can have several places, and then as many
goals hold it at a time. The number is a setting and not part of the goal or the step: it depends on the
machine, two pipelines could contradict each other, and goals that are in the queue would keep an old one.

Which states hold resources is a design choice. Running goals obviously do. The open question is
goals that wait for a person. By default, a parked goal keeps its resources, because parking only
means that the orchestrator gave up waiting. The worker may still be writing. The cost is that goals
needing the same resource wait for the person too, and a setting turns this off. At stops that are
expected to take long, releasing fits better (see "Where to put gates"). When parked goals release
their resources, resuming one has to check that they are free again. If they are not, the command
refuses and changes nothing.

A person can get around this. Finishing or resetting a goal frees its resources at once, or when a
check that still runs has ended (see "Checks from outside"), even if the worker is still writing, and so does rejecting a parked goal to a step that does not need them. The
next goal may then start and use the same resource. A busy worker could keep the resources until it
is idle, but one that is stuck would block them for good, and these commands are the way out for
exactly that case. So the command does what it was told, then asks the terminal, and warns if the
worker is still busy. If the terminal does not answer, the warning is left out.

When a goal is added, the queue is checked for duplicate IDs, dependencies on unknown goals, and
cycles. Goals in a cycle never become startable, and nothing reports an error. Once rounds are
running, that is hard to notice.

### Dependencies that do not wait for completion

`after` waits until the other goal is done. Once goals have steps, this can be too long. Take a
search feature that goes through design, implementation and acceptance by a person. A goal that
writes the user guide for search can start when the implementation is finished. There is no reason
to make it wait for the acceptance, and people take time.

`after` therefore has two forms. One waits for the other goal to finish, the other for it to reach a
certain step.

```json
{ "id": "search-docs", "after": ["search@acceptance"] }
```

`"<goal ID>@<step name>"` is met when the goal reaches that step. The notation is a string so that
it can sit in the same array as plain IDs and be typed as a command argument. Goal IDs and step
names contain only lowercase letters, digits and hyphens, so `@` splits them without ambiguity.

**Reaching** a step means that the step begins, that is, every step before it is complete. It does
not mean that the step itself is complete. This way the name points at the place where the other
goal stops: `search@acceptance` reads as "once it arrives at the acceptance gate". If it meant
completion, the same thing would have to be written with the name of the step before. It follows
that a dependency on the first step is meaningless, because that step counts as reached before the
goal starts. Validation rejects it.

Whether a dependency is met is decided from the current state of the queue alone. It is met if the
other goal is done, or its current step is the named one or a later one. Arrivals are not remembered
for this check. If the other goal is rejected back to an earlier step, the dependency is unmet
again, and a goal that has not started yet waits until the other one arrives there again.

A goal that has already started is not stopped. This is the risk of this form. It starts before the
other goal is finished, so the results it builds on may change after a rejection. Use it only where
a person has decided that the results at that point are good enough to start from. The orchestrator
does not make them redo their work after a rejection. It only notes which of them have started from the
rejected work, and tells the person at their gates. Whether they have to change is a matter of judgement.

The cycle check can stay at the level of goals. A dependency only limits when a goal starts, and
whatever step it names, the other goal has to have started. A cycle across steps is therefore always
a cycle across goals. A dependency on a step that does not exist would never be met, just like a
cycle, so it is rejected when the goal is added.

Resources work the same way as before. A goal released early still waits until the resources held by
the other goal are free.

## What belongs in code

Another possible design puts one agent on top that looks at everything and decides the next move.
This design does not do that, because control needs properties that agents are not good at.
Exclusion is worthless unless it holds 100 times out of 100. A timeout has to fire by the same rule
even after the context of a long session has been summarized. For such decisions the same input
should give the same result, and in code that can be checked by reading.

Code is in charge of four things.

**One writer at a time.** The daemon and the commands a person types (add, resume) change the same
file. Everything from reading to writing happens under a file lock, and the write goes to a
temporary file that then replaces the queue. The lock is made by creating a directory. That either
creates it or fails, in one operation, and works where no locking command is installed. The lock
contains the process ID of its owner, and is removed if the owner is dead.

**Choosing and claiming under the same lock.** If the lock were released between choosing a goal and
marking it as launching, two processes could choose the same goal. Exclusion would break in the same
place. So both happen under one lock, for one goal at a time, and a round repeats this until no goal
can start or the limit on parallel goals is reached.

**A limit on time.** Work has a timeout, and exceeding it parks the goal. The clock starts again
with each step, and a step can have a timeout of its own. An agent can go on believing that it is
almost finished. A clock cannot.

**Isolation of failures.** Each goal is processed on its own. If collecting the result of one goal
crashes, the round continues with the others. This holds for errors that nobody expected too: a panic
is caught where the work on the goal began. Nothing in memory is used after that, because the queue
is read again for every decision.

A goal that was parked because its next step could not begin has not crashed. Parking is an ordinary
decision with its reason in the queue. The round takes everything that ended without a decision for a
crash.

**A queue that cannot be written.** A full disk stops all goals at once, so it is no fault of one of
them. What matters is what was under way. If nothing has happened yet, the decision is dropped, and the
next round makes it again. But an answer, such as "the prompt has arrived", exists only in the memory of
the process. Without it, the goal would stay `launching`, and nobody could tell whether its worker has
the prompt. So the process keeps the answer and tries again until it is written. Nothing is started
or sent twice. Facts such as the commit of the branch are looked up again, because the work may have
changed meanwhile. A person hears of it once, and so does the log. A full disk does not take an
entry either, so the log gets another one when it is over, with the reason.

**A disk that is nearly full** should stop only what would make it worse. Starting a goal makes a new
worktree, and what is built in there can take gigabytes. A goal under way has its worktree, and when it is
finished and merged, that goes. So below a limit, no new goal starts, and all others go on. A goal that
cannot start claims no resource either, or one under way could wait for it.

- The limit is a number of bytes and not a part of the disk. What a worktree takes does not depend on how
  large the disk is: a tenth of a large server is far too much, and a tenth of a small laptop can be too little.
- Goals start again only when the disk that was short has a fifth more than the limit. With a single number, the first worktree would
  bring the next shortage.
- The queue keeps the shortage and when the person was told. So all rounds and commands give the same reason, a
  restart is no news, and neither is space that goes up and down.
- The disks of the queue and of the worktrees count. A separate one for temporary files is often small
  on purpose, and a limit for worktrees would block it for ever.
- How much the old worktrees take is not said, because adding that up can take minutes. The message only
  counts recorded worktrees. Checking what would go with each one can take time too, so only `list` and `doctor` do that during a shortage. They check anew because the files and workers can change after the warning.

**A queue that cannot be read** stops all goals too, for example after a person has edited it and left
out a comma. A round then does nothing but look again, and the person hears of it once. Most programs
do not replace a file in one go when they save it, so a single look proves nothing, and nobody hears of
it before a second one a moment later. A newer pefleet may have written the queue in a form that this
one does not know. The daemon can only say that it has to be replaced itself. In all these cases it
writes nothing to the file, because it would have to guess what was in there.

**A damaged value,** such as a time limit of "1h", or a second goal with the same ID, stops all goals as
well, although the file can be read. The damaged goal alone could stand still only if no decision about
another one needed it. But whether a goal may start depends on the status, the steps and the resources
of all others. Reading a damaged value as nothing could give a resource away that somebody holds. So the
daemon treats this like a queue that cannot be read, and names the goal and the key. What
has already happened is different: the launch of a goal next to the damaged one is written down as far as
it needs only that goal. Any other answer is kept until the repair.

## How completion is decided

Agents sometimes write "done" when the work is not finished. The tests fail, a file was forgotten,
or the agent stopped in the middle with a question. If that sentence decided completion, later goals
would start on top of results that do not exist.

Completion therefore has two parts.

1. **Declaration**: the worker has printed a line in an agreed format.
2. **Artifacts**: the files declared by the goal exist in the working directory.

The declaration signals that the agent believes it is finished. The evidence is the artifacts. If
there is a declaration but an artifact is missing, the worker is told what is missing and asked once
to fix it. If that does not help, the goal is parked.

The check on artifacts starts with the weakest form, the existence of a file. Depending on the goal,
it could be the existence of a pull request, the exit code of a test command, or a certain section
in a document. In every case the orchestrator looks at the evidence itself.

Reading the declaration had three traps that only showed up in the implementation.

First, the prompt itself looks like a declaration. The prompt explains the format, the terminal
displays the prompt, and a search of the output finds it. The minimal implementation never writes
the finished line in the prompt. It describes the parts: this word, then a colon and a space, then
these two words.

Second, old declarations stay around. When a parked goal is resumed, the declaration of the last
attempt is still in the terminal's history. Every attempt gets a token that is used once and has to
be part of the declaration, so only a declaration from this attempt counts.

Third, there can be more than one declaration. A worker can also declare that it needs a human
decision. If both are in the output, the later one is what the worker finally meant. The order tells
apart a worker that declared completion, then noticed a problem and asked for a person, from one
that asked for a person, then solved the problem and finished.

The status shown for an agent is not evidence of completion. When running the minimal implementation
on Herdr, a worker finished, printed its declaration, and right after that showed a settings dialog
that had nothing to do with the work. Its status became "blocked". Code that looks at the status
first would hand a finished goal to a person. The orchestrator therefore checks the declaration and
the artifacts first, and the status after that. While the status is "working", the worker may still be
writing. The orchestrator waits for signs that the reply has ended before accepting a declaration.

### Checks from outside

The conditions above are the same for every project. Most projects have more, such as tests that
pass or a pull request that exists, and the orchestrator cannot know them. A step can therefore name
programs that run after the other conditions are met.

Their answer is the exit code. Fixing, deciding, waiting and a broken check are different situations
with different addressees, so each has its own code. The code for "fix this" is deliberately not 1.
A script that crashes also ends with 1, and its error message would reach the worker as an
instruction.

A check sends the worker back once. A worker that did not fix the problem after being told what it is
rarely does so the second time. The request carries a new token: the declaration that was just checked
is still on the screen, and with the old token it would count as the next one.

A check that passes may have done something, and not only looked. The one that lands work does (see
"Landing"). Nothing guarantees that a check runs only once: the orchestrator can stop between the end of
the check and the write of its answer, and then asks again. So such a check first looks whether its work
is already done. What it prints goes to the log, because nothing else would show what it did.
This also holds if a person has finished the goal in the meantime: the decision stands, but the check
has done its work.

The program of a check runs in a thread of the daemon, beside the rounds, so that a slow check, such as
a test suite, does not delay the other goals. The thread only runs the program. Beginning the check,
writing its answer and following what comes of it stay with the rounds, so the daemon still does one
thing at a time with the queue and the terminal. The recovery of an errand relies on that: it takes a
sender with the daemon's own number for one that has gone. `pefleet tick` and `accept` still wait for
the checks that they run.

Checks of different goals can therefore run at the same time. A check that must not, because it uses a
port, a database or all the cores, gets an exclusive name, and of all checks with that name only one
runs. The names are a set of their own, apart from resources, so that a check never waits for a
resource that a goal holds while its worker works. A resource of the step would keep the whole step
apart, and not only its check.

A check is a program that works in the worktree of the goal, and it can outlive the decision that made
it necessary. A person finishes or resets the goal, or the orchestrator dies. If only the status said
that a check runs, the next worker could start in a worktree in which the old check is still
building, and another goal could take a database that the check still uses. The queue therefore has a
record of the check next to the status. The status changes at once when a person decides. The record
stays until the program has really ended, and until then the resources stay taken and the goal does not
begin again.

The queue alone cannot tell whether the program is still alive. The check holds a lock on a file, which
the system releases when the last process that has it ends, whatever became of the orchestrator. The
file is there before the record is, so whoever reads the record can ask.

An answer says something about the work that the check saw. A worker that has declared completion can
still go on. So the orchestrator notes the commits when the first check begins, and an answer counts
only if they are the same after the last one. Otherwise a goal could pass with a commit that nobody
has tested. If a check itself changes the work each time, repeating it would never end, so after three
times a person has to look.

A check that cannot tell yet is asked again alone. Those before it have already answered for the same
commit.

A check can need programs that are not there. It names them in a comment, and the command that looks
for obstacles before the first goal reads it. Nobody else knows: a table in the orchestrator would be
wrong as soon as somebody copies and changes a check, and a check that is asked could do its work
instead of answering.

Somebody who writes a check wants to see it run before a goal depends on it. The command for that runs
the program as it is, in the working tree as it is. A copy of the repository would lack installed
packages, and people would trust a sandbox that is none. Only the author knows whether a program
changes something, so the check says it in a comment, and is then not run without a further word. What
the orchestrator would do with the answer is asked of the same rules that a round uses, about a goal
that exists only in memory. The state of a real goal is copied for this. Such a run never says that the
goal is parked, because the check that lands work takes that for a person who has looked.

## A separate working directory for each goal

Parallel workers in one checkout read each other's half-edited files and overwrite the same ones.
`resources` prevents only the conflicts that were declared before the start, and it is hard to
declare every file a goal will touch. Conflicts between files are therefore not left to
declarations. Separate working directories keep them from happening.

When a goal starts, the minimal implementation creates a git worktree and starts the worker inside
it. Goals share the history of the repository, but each has its own working tree and branch.

`resources` is still needed. A worktree separates files only. A shared database, a fixed port or the
same environment of an external service still exists only once.

### Where worktrees go

A worktree is created at `<repository>.worktrees/<goal ID>`, next to the repository.

It is not inside the repository because copies of the same source would then appear in the main
checkout. Searches, test discovery and file watchers pick up the copies unless they are told to
ignore them, and every user would have to set that up. Next to the repository, nothing is added to
the main checkout.

The location is a setting. If the directory cannot be created, for example because the parent is not
writable, the goal is parked.

### One queue per repository

With many worktrees, "the current directory" says little. A person looks into the worktree of a goal and
wants to approve it from there, and a worker in it may ask for the list. If the queue belonged to the
current directory, each of them would find another one, or an empty one. So there is one queue per
repository, in the main checkout, and every command finds it from everywhere.

- **A copy in a worktree is never used.** Untracked files are copied into worktrees, and the state can be
  among them. A copy looks exactly like a queue that somebody made there on purpose, so the orchestrator
  does not try to tell them apart. It uses the one in the main checkout and says that there is another.
- **It does not begin an empty queue beside another one that it can see.** To a person that would look
  as if all goals were gone. It stops and names the command for each of the two wishes.
- **A goal means the same wherever it is added.** Its starting point and its directory come from the main
  checkout. If they came from the worktree in which the person happens to be, the goal would start from
  another commit, and lose its directory when that worktree is cleaned up.
- **The repository cannot say where its queue is.** The settings next to the queue are a script. A tracked
  file that names the place would let a clone or a pull choose which script runs. The configuration
  of git is local, so it can name one. Files that it includes do not count, because they can be tracked.
- **The repository cannot bring the queue with it.** The directory contains programs: the settings and the
  checks. If git tracks anything in it, everybody who can change the repository could choose what runs, so
  the orchestrator stops before it uses any of it. It compares what the file system finds, not names, because
  two spellings that git tells apart can be the same directory. If git cannot answer, it stops too. A person
  can still name such a directory in the environment, because then somebody has decided it.
- **The answer does not last.** A pull can add files while the daemon runs, also where git ignores the
  directory. So the daemon asks again before it uses a file, and once more when a check or a watcher has
  ended, because that can take long. Once per round would not be enough for that reason. git writes the files
  before it lists them, and a lock file shows that it is at work, so the daemon waits for that. A copy of the
  person's files from the start would not help with the queue itself, which can be replaced too, and an edit
  of one's own rules would no longer count at once.
- **After a no, the daemon ends.** It treats that like a signal, so no goal fails, and a launch is put off.
  It does not wait for a better answer. When git has forgotten the files, they may still be there, and only
  a person can tell whose they are. Starting the daemon again is that decision.
- **Where git cannot name the main checkout, it does not guess.** This is so for a bare repository. The
  place has to be set once.

### The starting point of the branch

The branch of a goal is `pefleet/<goal ID>`. Its starting commit is decided in this order.

1. If the goal has a `base`, use that.
2. If it has `after`, start from the branch of that goal. If there are several, merge their results
   and start from the merge.
3. Otherwise, start from `HEAD` of the directory given for the goal.

The second rule became necessary with separate directories. In a shared directory, a later goal
simply saw the results of earlier ones. With separate directories, the results of a finished goal
exist only on its branch, and a goal that started from `HEAD` would not see the results it had
waited for. So with a single predecessor, a goal continues from that branch.

When a dependency names a step, the other goal is not finished yet. The starting point is then the
commit at which it reached that step. A step is complete only when its work is committed, so the tip
of the branch at that moment contains the results of every step before it. The orchestrator records
this commit in the queue each time a goal arrives at a new step.

The recorded commit is used instead of the tip of the branch so that the starting point does not
depend on when the launch happens. Resources or the limit on parallel goals can delay a start. By
then the other goal may be in a later step, with half-finished commits at the tip. The declaration
says "start from the results at this step", so that is the starting point, even if the other goal is
already done. A goal that should start from the final results waits for completion instead.

If the other goal is rejected and arrives at the same step again, the record is overwritten. Goals
that start afterwards use the new commit. The starting point of goals that were already running does
not change.

A person can mark the other goal as done before it arrives again. The dependency is then met, but the
record is from before the rejection, and a goal that used it would start without the rework. Marking
a goal as done therefore removes the records of all steps after the current one. Without a record,
the starting point is the tip of the branch, which has the rework. The same holds for a goal marked
as done before it reached the step at all. The rejection itself removes nothing: during the rework,
the tip is half-finished.

### Several predecessors

A goal with several entries in `after` builds on the results of several branches. One starting point
then needs a merge, and merges can conflict. At first, the minimal implementation gave up here and
started from `HEAD` without choosing any of them. None of the awaited results were visible, and for
goals that needed them, a person had to prepare a merged branch and set it as `base` every time.

Now the orchestrator tries the merge. What cannot be done deterministically is resolving a conflict,
not merging. Without a conflict, the result depends only on the input commits. With a conflict, the
orchestrator stops and does not try to resolve it.

The procedure is:

1. List the results of the predecessors in the order of `after`. For a dependency on completion,
   that is the tip of the goal's branch. For a dependency on a step, it is the recorded commit.
2. Create the branch and worktree of the goal from the first one.
3. Merge the others one after another inside that worktree.

There is no separate branch for the merge. The merge commits become the first commits on the goal's
own branch. Only this goal uses the result, so there is no reason to keep it elsewhere. The original
checkout and the branches of the predecessors are not touched.

The order follows `after` so that the same queue gives the same starting point. Merging one at a
time shows which predecessor could not be merged. If one already contains the other, because the
predecessors build on each other, there is no merge commit, just a fast-forward or nothing to do.

On a conflict, the merge is aborted, the new worktree and branch are removed, and the goal is
parked. The reason names the predecessor and the conflicting files. Removing the worktree is an
exception to the rule that worktrees are not recreated, but at this point it holds no work from a
worker. If it stayed, resuming would start from a half-merged state. Before resuming, the person
prepares a merged branch and sets it as `base`, or fixes the branches of the predecessors.

`base` wins over merging. With a `base`, `after` is only a constraint on order and has no effect on
the starting point.

Merging can be turned off in the settings. A goal with several entries in `after` then starts from
`HEAD`, as it did before.

The queue records the starting commit and where it came from.

### Commits are part of completion

Later goals start from a branch, so they cannot see changes that were not committed. For a goal with
a worktree, completion therefore has two more conditions: the worktree is on the goal's branch, and
there are no uncommitted changes. git can answer both, so they work as a third mechanical check next
to the declaration and the artifacts. If they are not met, the worker is asked once to fix it, and
then the goal is parked, just as with a missing artifact.

The prompt tells the worker that its directory is a worktree used only for this goal, that changes
have to be committed to its branch, and that it must not switch branches or push. Without a worktree, it
still says whether the worker may push.

Some steps need more. One that opens a pull request has to push, and one that splits the work ends on
another branch. Both are permissions of a single step, so that the rule stays in force everywhere
else. If the next step does not have the permission, its request says to switch back first. A detached HEAD is never accepted, because commits made there are easily lost.

### Reuse and records

The location of the worktree and the name of the branch follow from the goal ID. If the worktree
already exists at launch, it is used as it is. If only the branch is left, a worktree is created
that continues from it. Unfinished work therefore survives when a parked goal is reset to pending
and started again. If something other than a worktree is in that place, the goal is parked and nothing
is touched.

The same goes for a worktree on another branch, with one exception. A step that may end on another
branch can leave the worktree there, and then a person sends the goal back to a step that may not.
That is no accident, and nobody has to look at it. So the queue records on which branches the goal
has ended a step. From one of these, pefleet switches back by itself if everything is committed,
because then nothing can get lost.
Any other branch may belong to a person who works there, so the goal is parked.

Once there is a record of the worktree, the record counts and not the location that follows from the
ID. The setting for the location may have changed, or the worktree may have existed before the goal.

The queue records the worktree, the branch, the starting point and the original repository as facts
about the run. The working directory that the user declared is not changed. With declarations and
records kept apart, deleting the records is enough to start over from the same declaration.

### Supplying untracked files

A worktree contains only the files that git tracks. Local settings, installed packages and other
untracked files that the work needs are missing from a new one. In a repository whose tests need a
settings file, the worker fails at its first check.

The minimal implementation can copy listed files from the original checkout into the worktree. The
question to settle is what not to copy. Untracked files often contain secrets such as credentials. A
copy sits where the agent can read it, and a mistake can put it into a commit. Hence these limits:

- **Nothing is copied by default.** Each path has to be listed, in the settings or in the goal, or
  named by a file of the repository that the person has allowed.
- **No patterns in the settings and in a goal.** Something like `.env*` pulls in files its author did
  not have in mind. Only the path as written counts. Listing a directory copies its contents.
- **Nothing outside the repository.** Absolute paths, paths that climb to a parent directory and
  git's own directory are refused.
- **Only files that git ignores.** Any other file could be committed when the worker commits all its
  changes at once. An ignored file does not end up in a commit and does not violate "no uncommitted
  changes".
- **Git has to ignore the copy as well.** The new worktree can be of a branch with other rules. Those of the
  checkout say nothing about what a worker can commit there.
- **Nothing is overwritten.** If the worktree already has a file at that path, for example a tracked
  one, it stays as it is.

A file that the new branch does not ignore could also be copied and then hidden in this worktree only. Git
has no good place for that. All worktrees of a repository share `info/exclude`. A setting
`core.excludesFile` for one worktree needs an extension in the configuration of the repository, which
belongs to the person, and it takes the place of the file that they have set for themselves. And a line
with `!` in the `.gitignore` of the branch goes before both, so the file could still be committed. So the
file is left out, and the person decides: a line of their own in `info/exclude` is enough for all branches
without such a line.

A path that cannot be copied does not stop the goal. What was copied, and what was not and why, is
recorded in the queue and the log, where a wrong path shows up. The exception is a path outside the
repository listed in a goal itself: validation already rejects that when the goal is added.

Several tools read `.worktreeinclude`, a file of the repository with patterns. One list for all tools and
all people is worth having, although patterns name more than one sees. What makes up for that:

- **It needs a permission,** like the [other files that a project brings](#files-that-a-project-brings). Otherwise a
  pull could put a secret in front of an agent. The person is shown which files the patterns name at that
  moment. But without the permission, no work stops: the file may be there for other tools, and all
  that is missing is a copy.
- **Git does the matching,** so a pattern means the same as in `.gitignore`.
- **A directory that is ignored as a whole has to be named in the pattern.** Such directories hold installed
  packages. Looking into them takes long, and an `.env` in there is hardly the one that was meant. For the
  same reason, the other patterns do not count in a directory that one of them names.
- **Other repositories are left out,** such as worktrees that another tool keeps in an ignored directory, and
  so is the state of the orchestrator.

Files are copied only when the worktree is created. A reused one holds the worker's unfinished
state, and the orchestrator should not quietly bring back a file that the worker deleted.

Files are copied rather than linked to keep the directories separate. With links, a worker that
replaces a package would change it for other goals and for the original checkout as well. The price
is that a large directory costs time and disk space for every goal.

Copies disappear when the worktree is removed. git does not refuse to remove a worktree because of
ignored files.

The agent can read whatever is copied. Keep that in mind when deciding whether to list a file with
secrets.

### Preparation is left to a command

Some preparation takes more than copying files: installing packages, generating code, creating a
local database. What is needed depends on the repository, its language, its package manager and how
it generates code.

If the orchestrator knew about all this, it would need a branch for every kind of repository. The
list would keep growing and still not fit the one at hand. The agent could do it instead, but then
every goal would have to explain the preparation in its prompt, and the agent would interpret it
anew each time. The same preparation could turn out differently from goal to goal.

The minimal implementation knows nothing about the content. The user provides a command, and the
orchestrator decides where and when to run it. This is the **setup**. Five things are fixed:

- **Where**: the top of the goal's worktree, even if the worker starts in a subdirectory.
  Preparation belongs to the repository, and the command is easier to write if the place does not
  change between goals.
- **When**: after the worktree is ready (starting point merged, untracked files copied) and before
  the worker starts. The setup can rely on the merged code and the copied settings, and the worker
  begins in a place that is ready.
- **How often**: until it succeeds once per worktree.
- **On failure**: the goal is parked and no worker starts.
- **How long**: there is a time limit. Exceeding it stops the command and counts as a failure.

A setup can be given in the settings and in a goal. The one in the goal replaces the one in the
settings. Copied files are the union of both, but commands are not added up. The order of paths does
not matter, whereas two commands would need rules about which comes first and what happens when one
fails. With replacement, the goal alone shows which command runs. A goal that needs both can call
the common script from its own command. An empty setup on a goal turns it off for that goal, which
suits goals that need no preparation, such as those that only write documents.

The command is one string, handed to a shell. That form fits both the settings file and the queue as
it is. A long preparation becomes one line that calls a script in the repository, where it is
versioned with the code.

A setup that succeeded is not repeated in a reused worktree. Reinstalling packages or regenerating
files could damage the worker's unfinished state. A setup that failed runs again when the goal is
resumed, because no worker should start in a place that is not ready. If the worktree is created
anew, there is no earlier result, so the setup runs again. The command therefore has to be safe to
run again after a failure.

After a failed setup the worktree stays, unlike after a failed merge. A failed merge would leave a
half-merged state to resume from. After a failed setup, the worktree is the place to look for the
cause. The park reason contains the command, the exit code and the end of the output, and the full
output is in a file.

The time limit exists because the setup runs inside the round. Until it ends, no other goal is
checked for completion and no new goal starts. Running it in the background would have added one
more state for goals, so it is not done. The pause does not cause wrong decisions, because stalls
and timeouts are measured as differences between points in time. Decisions only come later. But with
a long setup and many goals, this delay becomes noticeable. A command that exceeds the limit is
stopped together with the processes it started.

Whatever a setup creates should be in a place that git ignores. Other files get mixed into the
results when the worker commits everything, or, if they are not committed, violate "no uncommitted
changes". The minimal implementation records it when a setup leaves new changes that git does not
ignore. It does not stop the goal, because some of these changes, such as an updated lock file, may
well belong in a commit.

Nobody would miss the new files among them, so those do not keep the worktree when the goal is over. But only the setup
knows which ones they are, and the worker can change them. So right after the setup, the goal remembers
each of them with a mark of its content, kind and permission. The list is a part of the record of the setup, and goes with
it when the worktree is made anew. Whatever was there before the setup is somebody's work, also if the setup
has changed it. That would include the files of a first run that failed, so they are remembered after a failure too, and
the next run takes over those that are still the same. Without a list, because the setup was cut off or has left
too many files, everything counts as work, and the worktree stays.

The setup runs with the permissions of the orchestrator. The permission settings of the agent do not
apply. Only someone who can write the settings or the queue can specify it. It cannot be set through
the directory that receives verdicts from outside.

Without worktrees, there is no setup either. The working directory is then the user's own checkout,
which should already be prepared.

### When cleaning up may be automatic

Being done is not enough. Completion looks at the declaration, the artifacts and the commits, not at
what the changes say. Removing the working tree before a person has looked at them would remove the
place to look. For a parked goal, the working tree itself is what there is to examine.

A merge shows that somebody has looked, or has left the decision to a pipeline that lands the work. So
a goal is over when it is done and its last commit is in the branch that it was meant for. This is the
only proof that git can give. A squash or a rebase makes other commits, and that their patch looks the same is not
enough to delete a branch. Such a goal stays until a person says that it is over, with `clean`. Or a follower
has found exactly that commit to be merged, and its gate has opened for this reason. The service that merged it
knows, so nothing is left to look at in the worktree. The branch stays then, because it may be the only place with
these commits, and a wrong answer must not cost any work. An
empty branch is in every target, and so is one that has only caught up with it. Its result may be only on
the screen, so it counts only if the approval of a person was the end of the goal. Conditions do not see a screen. Whatever cannot be proved stays, and `list` says why.

There are two steps. First the worktree goes, and then the branch together with the entry in the queue.
The entry is last, because nothing else says what is left. Each pass looks at everything anew, so it
also goes on where another one was cut off. The second step happens under the lock of the queue:
otherwise somebody could add a goal in between that builds on this one. The branch is deleted in one
transaction that also checks that the target has not moved. No hooks run in it, because one that hangs
would hold the lock. The entry waits as long as another goal names it in `after`.
Between the two steps, the work can stop being merged: somebody commits once more, or moves the target
back. So the goal remembers in `tidied` that no person has said that it is over, and then it stays.

Whoever only looks, as `list` does, takes no lock, so another pefleet can clean up in the middle of the look. A branch that
has just been deleted as it should be must not look like lost work. So a branch counts as not merged only if git
says that about the commit that the branch was seen at. If git says neither, or does not answer, the look begins again,
and in the end nobody can tell. The queue is read once more after that, and all that is said about a goal that
has changed or left meanwhile is just that.

If a worktree cannot be removed, a person hears of it once, and not in every round. For this, the goal
remembers the reason in `kept`.

The removal of the worktree is left to git and never forced, for `clean` as well. If there are
uncommitted changes or untracked files that are not ignored, git refuses and the worktree stays. What the
[setup has left](#preparation-is-left-to-a-command) would stop git too. If there is nothing else, and all of it is
unchanged, pefleet puts these files aside right before, into a directory of the worktree, and looks at them once
more there. Only then does git ignore that directory, so that a pefleet that is killed before leaves nothing behind that git would
delete without a word. So git still has the last word about what somebody writes at that
moment, and if it refuses, the files go back. A changed file that git tracks is not put aside, because it may belong in a
commit, and nobody could take it back without replacing something. Nor is a `.gitignore`, because git would then show what it
hides, and refuse when the place of the worker is closed already. The same goes for `.gitattributes`. Some
things git does not refuse, so pefleet looks for them itself: a `HEAD` that is detached at a commit
that no branch or tag contains, untracked files that a setting hides, and files whose changes git was
told not to show. All this is asked before anything is changed, because the worker's place in the terminal
goes first: a worker whose terminal does not answer would otherwise go on in a directory that is gone. So
without an answer, or if the place cannot be closed, the worktree stays. The same holds if somebody else
is at work in that place: Herdr finds a worker by its name, and a person can have renamed it or started
another agent there. Whoever removes a worktree holds a lock for that goal, because to anybody else a
directory that is half gone looks like one with changes. If the place is closed and git
then refuses after all, because something has changed in that moment, the next pass goes on. A worktree
that does not exist any more, and that git does not list either, counts as removed: pefleet may have
died before it wrote that down, and the rest still has to be done.

## Confirming that a prompt arrived

Sending a prompt to an interactive agent means typing into a terminal. Even if the command that
sends it succeeds, the work may not begin: the agent was still starting, or a dialog was in front.
If nobody notices, the goal does nothing and occupies a slot until its timeout.

The confirmation uses the status of the agent. Before sending, the orchestrator notes a marker that
changes with every status report. After sending, it waits a limited time for the status to become
"working" or for the marker to change. The marker matters because a short piece of work can finish
between two checks, so that "working" is never seen. A status of "blocked" after sending also shows
that something happened. The next round deals with it.

In Herdr and Rex, Claude Code can also confirm the prompt with a new user message or a queued
command in its transcript. Before sending, pefleet notes where the session files end. It looks
for the whole request after that point, including the mark of a `tell`. Two nudges can have
identical text, even in the same second. An earlier copy or an echo in tool output proves nothing.
Without a known session, only a marked request can identify the worker. A missing or late record
does not override status or call for a retry. A match during verification avoids the warning
that would otherwise wake `wait`.

If neither sign is seen and the terminal allows it, the prompt is sent again once. The orchestrator cannot tell "it did not
arrive" from "it arrived, but we missed it". In the second case, sending again gives the same
instruction twice, and the agent does the work twice. If two attempts cannot be confirmed, the cause
is probably not one that more attempts would solve, and the goal is parked.

The drivers for Herdr and Rex mostly use only whether the command succeeded. If it failed, that counts as
"not typed", and the prompt is sent again at once. But if Herdr says that it has typed nothing because the
agent is not there or sits at a dialog, that counts. If it was cut off at its time limit, nobody knows. A terminal may know more, and then its answer
decides. If nothing was typed, the prompt is sent again at once. If it was typed, or if the terminal
does not know, the orchestrator waits for a change as above, but never sends again: a goal that
waits for a person is better than the same work done twice. If the terminal refused because the
agent sits at a dialog, the goal is parked at once.

A terminal may also be able to confirm the arrival by itself. The drivers for tmux and Orca can: a
hook in the agent reports each request with its text, so no change of status has to be interpreted.
If the report does not come in time, the goal is parked without another look at the status. A dialog
that opened
between the paste and Enter would look like a change. The report also shows whether a draft in the
input line was sent along with the request. tmux cannot show that beforehand. Orca can, and then
nothing is sent.

For Codex CLI the record can decide on its own. As long as pefleet has
not found the current request in that record, the record decides, and the status is not looked at.
Once it is there, the agent is up, and its status counts again: an agent at work may record a nudge
only after its command has ended. Codex reads its terminal and changes its status in Herdr before it
takes messages, and once lost the request that was typed then, while its new status looked like the
sign of the request. Codex writes a message to its record as soon as it is submitted, so a record
without any message since the request was typed shows that nothing was submitted, and the request is
typed once more if the terminal allows that. If a message without the request is there, it is not,
because the work could be done twice. If the request is not in the record after the last attempt,
the goal is parked, and the log shows the last lines of the screen of the worker.

If the agent is already blocked by an approval or a question, nothing is sent. Text typed into a
dialog could choose an option nobody intended. For the same reason, an agent that stops at a dialog
right after starting is not started again. On Herdr, in a directory that was not trusted yet, the
agent stopped at the question whether to trust the folder, and the goal was parked this way.

**A request is typed only if the agent itself will read it.** Under Herdr, a worker runs in a shell, and that
shell comes back when the agent ends. It would run each line of a request as a command. Two questions are
needed. Is the agent in the foreground, and not the shell? And does it read yet? What is typed while a
program starts stays in the terminal, and the shell gets it if the program ends first. That happened: an
agent took 5 seconds to end with an error about its arguments, Herdr called it ready after 3, and the shell
ran the request. So the driver asks for the mode of the terminal. While a program starts, the terminal hands
over whole lines, and an agent that draws its own input line switches that off. A start waits for that. A
request does not wait, because a person may act on the goal meanwhile. If nobody can tell, nothing is typed.

The agent can still end between the question and the typing. The driver asks right before it calls Herdr,
which takes some hundredths of a second, and Herdr looks at the foreground once more itself before it types.
What is left is an agent that ends in that moment, or after it without having read the text. Under Rex and in
tmux, the agent is the command of its place. No shell comes back when it ends, so there is nothing to ask.

If the agent is gone, the goal is parked at once, with the last words of the agent in the reason.

**The words of a person never come first in a request.** An agent can take the first character of what is
typed as a sign. Claude Code 2.1.346 ran a request that began with `!` as a shell command, and the rules
below it too. One that began with `/` started the command of that name if the terminal did not mark the
text as pasted, also after blanks. `#` is no such sign there. The prompt of a goal and the text of
`continue` used to come first. Now every request begins with a fixed line from pefleet, whatever the
agent is, and the text below it stays as the person wrote it. That does not help against a sign that
counts anywhere: Claude Code still attaches the file that `@path` names.

## Keeping the terminal replaceable

Workers can run in Herdr, in Rex, in tmux or in Orca. This is cheap to support because the orchestrator needs very
little from a terminal:

- open a place for a worker in a directory without stealing the focus
- start the agent there and wait until it accepts input
- report the agent's state, with a marker that changes
- send text, and read the recent output
- name the process group of the agent
- close the place, and show a notification

Each of these is one function per backend. No other part of the code knows which terminal a goal
uses.

State is a status plus an opaque marker that changes when the status is reported again. The rest of
the code only asks whether the marker differs from before. Herdr's counter of state changes and the
time of the last report in Rex can therefore serve the same check for an arrived prompt.

The backend is written to the goal at launch. If it were read from the settings every time, changing
the default would orphan the running workers, because the orchestrator would look for them in the
wrong terminal. It also means that goals on different backends can run side by side.

A live agent that reports nothing counts as blocked. It may be showing a screen that the terminal
does not recognize. Typing into an unknown screen is worse than stopping, so a person is asked to
look, and the goal is parked if that lasts. This case comes up under Rex, in tmux and in Orca. If no agent is alive either, the worker is gone.

A terminal that does not answer is a third case, next to a worker that is there and one that is gone. Its
server may be down, or the call may hang. Every call has a time limit, because one that hangs would hold
up all goals. If no answer counted as gone, the goal would be parked and resumed with a new agent, while
the old one still writes in the same worktree. So only a terminal that says that there is no such worker
makes it gone. Without an answer nothing is concluded: the goal stays as it is and only its timeout
counts. No agent is started, nothing is cleaned up, and a person who resumes the goal is refused. A request whose sending was
cut off may have arrived, so it is not sent again.

The questions to git in a round have a time limit for the same reason, and no answer is treated in the same
way. Above all it does not mean that nothing is uncommitted.

The inbox can show a list before git answers. While the view is open, a later look can use that
answer. When the view ends, it stops the outstanding git questions for all its queues and waits for
the programs to end. A check made for an approval belongs to that attempt and ends with it, even
when the view stays open. Waiting for whole threads here could hold up closing the view on a file read.

Creating and removing a worktree have a limit too, but a long one. It is there for what hangs, and not for what is slow:
a limit that a large repository reaches would keep every goal from starting. It is no setting, because nobody would
know that they need it before the first goal is parked. git is cut off in the middle of a change then, so a worktree has
a mark from its creation until everything is merged and copied, and again while it is removed. The mark is with what git
knows about the worktree: the lock of git itself, which is there from the first moment, and a file while git removes it,
because git removes nothing that is locked. It needs nobody to set it at the end, so it also covers a pefleet that was killed. A
worktree with the mark is never used. No worker was in a new one, so pefleet makes it anew, but only if git finds nothing
in it that would be lost. If several results are merged, the branch is made after that. A branch without a worktree
counts as a complete starting point, so it must not be there earlier.

The state does not have to come from the terminal. tmux knows which process runs in a pane, and
nothing about what it does. Reading the screen would be a guess that breaks with the next version of
the agent, and a wrong guess types into a dialog. So the agent is asked, in two ways. Its hooks say
exactly when a request arrived, when a turn ended and what the last message was, but not when a
person has answered a dialog, and nothing after a crash. Its list of sessions knows about dialogs,
but calls an agent busy while a command runs in the background after the turn. The state needs both.
If one is missing, nobody knows the state, and the worker counts as blocked. An agent that is too old
to have all the hooks is refused before it starts, because nothing would show later that one is
missing.

The differences between the terminals stay inside the backend functions.

- **Sending.** Herdr has one command that submits a prompt. Under Rex, the text and Enter are sent
  separately, with a moment in between. The agent needs time to take in a long paste, and an Enter
  that arrives too early is lost.
- **Starting.** Under Herdr, the agent is started from a shell in the new place. That shell may not
  be ready yet, so a failed start is worth retrying. Herdr calls an agent ready if it shows nothing unusual
  for 3 seconds, so the driver also waits until the agent reads its terminal. Under Rex, the agent is the block's own
  command. If it exits at startup, there is nothing left to retry in at once.
  Orca types a line into a login shell, which may be any. So the line has only what all shells read in the
  same way, and the shell ends with the agent. Otherwise it would run the next request as commands.
  Some failures pass by themselves, and a person who finds the goal parked would only type `continue`. So there is
  one more attempt after a while, but only if there is a sign for that. An agent that has ended says why in words that
  change with its versions, so nobody reads them. Its program is asked instead: is the file still the one from before
  the start, and does it answer a harmless question? A wrong argument changes neither. After a time limit, the
  agent may be there. So the terminal is asked again, an agent that has come is used, and where something may
  still run, nothing is started. A second attempt that fails parks the goal, because then a third one would
  probably not help.
  No round waits for that minute. The goal has a record of when the attempt is due, and stays `launching`. So it keeps
  its slot, for two reasons. A goal that came in its place would start the same program and most likely fail too, until
  the whole queue waits. And an agent that is only late takes that slot already. The record also tells the next daemon
  that the next start is a second attempt, so that it looks at the old place first, and that nobody was in
  the middle of a launch, for which it would park the goal.
  An agent that runs and does not accept input in time gets no more of it. It has had a minute, and most of them show a
  screen that a person has to answer.
- **Addressing.** Rex is addressed with the block ID stored in the goal, not with a label, because
  labels need not be unique. According to its guide, the ID also keeps working after a person moves
  the worker to another session. Herdr finds an agent by its name, which is derived from the goal ID.
  A name is no proof: a removed goal can have had the same ID, and its agent may still be there. So an
  agent is reused only if it is in the pane that was stored for this goal, or works in its worktree
  (without worktrees, in the directory of a goal that has had a worker).
  Otherwise the goal is parked, because nobody but a person knows what the agent is for.
  In tmux neither would do. A new server gives out the same pane IDs again, and a person can rename a
  session. So the pane gets a mark of pefleet's own when it is opened, and only the mark counts.
  Who finds a worker only by its place does not see the agent of a removed goal with the same ID, and a
  second one would start beside it in the worktree that the removal has kept. So the drivers for Rex and
  tmux look for such an agent before they open a place. The label or the mark says which goal it was started
  for, and only its directory says whether it is in the way: in Rex, all queues share one server.
  Orca may give its terminals new names when it starts again, and the agents go on meanwhile. So the
  driver also stores the ID of the pseudo terminal, which stays, and looks for the process of the
  agent, which has the path of its own hooks in its arguments. A worker is gone only if both its
  terminal and its process are. If one is left, a new agent could be the second.
- **Sharing.** Two queues on one machine can have goals with the same ID. Each queue has a tmux server
  of its own, with a name derived from its directory. One server with longer session names would also
  keep them apart, but the configuration of the first queue would count for all, and ending the server
  of one would end the workers of the others.

The tests about the terminal run against stubs of all four, and all others can. A test describes what the
worker does, not how the terminal reports it, so the same one fits each. Only where the backends differ on
purpose, as with retries at startup, do the expectations differ.

## Keeping the agent replaceable

What differs between agents is behind one trait, `Harness`, as what differs between terminals is behind
`Terminal`. Claude Code and Codex CLI are its two cases, and a third, small one stands for an agent about
which nothing is known. Each says how the agent is started, with which arguments and permissions, whether
it is there and logged in, where the record of the session with a token is, and what that record says:
the last time, open calls, a usage limit, the tokens. The settings pick the case by the name of the
program, in the goal's `agent_kind` or in `PEFLEET_AGENT_KIND`, and nothing else knows agents by name.

A person chooses an agent separately with `PEFLEET_ORCHESTRATE_KIND`. The two interactive drivers implement
`PersonalAgent`. Claude Code can list running sessions and resume by name. Codex CLI gets an explicit
thread ID because the last session in the directory could belong to somebody else. Both use the same skill files.

Some things only one agent has, and they stay out of the trait until a second one has them too:

- **Reporting the state.** tmux and Orca learn what an agent does from the hooks and the list of sessions
  of Claude Code. Codex has hooks, but lists its sessions with their state only in an experimental
  protocol. So the start says whether the agent can report, and these two terminals refuse one that
  cannot, at `add`. pefleet never guesses the state of an agent from its screen.
- **Permissions.** Claude Code takes them on its command line. Codex takes none there, and its rules
  match no command with a variable in front of it, which the card has. Its workers get none, and the
  person chooses how its sandbox lets the commits and the card through.

The kind is written to the goal at launch, like the terminal. So a usage limit is shared only by goals
with the same agent and the same arguments, and another setting later does not change the agent of a
worker that exists.

## Detecting stalls

The timeout is the last safety net and takes tens of minutes to fire. Noticing earlier that nothing
is happening frees the slot sooner.

There are two kinds of stall. In the first, a worker has gone idle without a declaration. The agent
thought it was finished and forgot to declare it, or wrote a question as plain text and stopped. In
the second, a worker still looks busy but makes no progress. The status does not show this.

Both can be decided from how long ago something last happened. The agent's session transcript is a
log that is only appended to and has a timestamp on each message. The minimal implementation reads
it and measures the time since the last record. It uses the timestamps inside the records, not the
modification time of the file. Below, the time since the last record is called **silence**.

### Finding the transcript

Codex CLI appends to one file per session too, in a directory for the day on which the session began,
and the first line names the working directory. It compresses files older than seven days, so pefleet
reads those of the last eight days and treats an older worker as one without a transcript.

Claude Code appends the records of each session to a JSONL file, in a directory that depends on the
working directory. The directory's name is the path of the working directory with everything but
letters and digits replaced by `-`. The minimal implementation derives the location from this
convention, which is internal to Claude Code and may change.

One directory can hold the transcripts of several sessions, because a person used the agent in the
same place or several goals ran there without worktrees. To avoid mixing them up, only a file that
contains the token of the current attempt counts. The token is in the prompt, so once the prompt is
recorded, it is clear which session the file belongs to. The token changes with every attempt, so
the transcript of an earlier session is not used by mistake. The path is stored in the queue, and
`list` shows the silence.

### Using the timestamps in the records

Real transcripts show why the modification time is not used. Besides messages and tool results, they
contain bookkeeping records without a timestamp. When one of those is appended, the modification
time moves even though the agent did nothing.

The minimal implementation takes the newest timestamp among the records. It does not take the
timestamp of the last line, because records are not always in order. A real transcript had a later
line with an earlier time. Records without a timestamp and half-written lines are skipped.

Subagents write to files of their own. Judging by the parent's transcript alone, an agent that waits
for a subagent looks silent, so the timestamps of subagents count as well.

Two more points in time can start the silence: when the step was given to the worker and when it was
last nudged. The newest of the three counts. Otherwise the age of older records would look like a
stall right after a request or a nudge.

**Sleep is no silence.** When the machine sleeps, the agent stands still and the clock goes on. Workers
were nudged after a laptop had slept, although nothing was wrong. So every limit for a program at work
leaves that time out: silence, the timeout, the wait at a dialog, and the limit of a check. Waiting for
a person is real time and stays so.

The daemon notices the sleep by comparing two clocks of the system, one that goes on during sleep and
one that does not. An unusually long time between two rounds would not do, because a check can run in a
round, and the machine can sleep during that. It would also take a clock that somebody sets for sleep. The
queue keeps when the machine slept, and not a corrected time of the request, because silence counts from
the records of the agent, and those have the time of the clock. Nobody knows when exactly the sleep began.
It is noted as if it had just ended, so a limit can come too late by the time since then, but never too early.

### Different limits for idle and busy workers

A worker that went idle will not move by itself. There is little point in waiting, even after a
short silence. The default limit is 2 minutes.

A worker that looks busy is not necessarily stuck. While it waits for a slow command, nothing is
written to the transcript. When running on Herdr, an agent was given a command that took 100
seconds, and no record appeared between its start and its end. With the limit lowered to 30 seconds
for that run, a worker that was simply waiting was judged to be stalled and got parked. A silent
transcript and stopped work are not the same thing.

### Telling a running command from a stall

With timestamps alone, the limit would have to be longer than the slowest command a worker runs.
Noticing a stalled worker that runs no command would then take just as long. So when a transcript
goes silent, the minimal implementation looks at two more sources to decide whether the worker is
waiting for a command.

The first is the content of the transcript. When the agent calls a tool (to run a command, or read
or write a file), the call is recorded, and when the result comes back, so is the result. A call
without a result means that the agent is waiting for a tool.

The second is the processes. A command run by the agent is a descendant of the agent's process. On
Herdr, the agent and its helper processes were in the foreground process group of the pane, while
commands started as tools were children of the agent in other process groups. The minimal
implementation asks the terminal for the agent's process group, and counts the descendants of that
group that are in another group and have not ended.

The worker counts as waiting for a command only if both hold, because each source alone can be
wrong. A pending tool call is not always a command. And if the command has ended but the agent got
stuck before receiving the result, the transcript looks the same. On the other side, a descendant
process may be something that the agent keeps running in the background, such as a development
server. So the wait is accepted only when the transcript says "waiting for a tool" and a process
that could be the awaited one is really alive.

Other sources were considered. The screen keeps changing while the agent runs, if only because of a
timer. That shows that the agent's display is alive, but not whether it waits for a command or is
stuck waiting for a response. CPU use says nothing about commands that mostly wait. The activity of
subagents is already part of the silence.

A worker that waits for a command is not stalled and gets no nudge. But it does not get forever,
because a command that waits for input and will never end looks the same as a slow one. A separate,
longer limit applies. Beyond it, the normal rule takes over: one nudge, then park. The default is 30
minutes. The limit can be turned off, which leaves these cases to the timeout of the goal.

When the situation is unclear or cannot be checked, the silence counts as a stall. This covers a
transcript without a pending tool call, no live command, a terminal that does not give the process
group, and a process list that cannot be read. Calling a person is better than waiting by mistake.

With this distinction, the limit for a worker that runs no command no longer has to allow for slow
commands. The default went from 15 minutes down to 5. It is not lower because an agent that writes a
long reply without calling a tool adds no record until the reply is finished. A lower limit notices
stalls sooner, but nudges more workers that are just writing, unless the transcript shows that they
wait for the model (see below). The nudge says that a worker that is
only waiting should keep waiting, so a mistaken one does not interrupt the work. But if no record
appears for the same time again, the goal is parked.

One gap remains. If the agent is stuck and only its child command is alive, this looks like waiting
for a command. The longer limit or the timeout catches it. Also, telling processes apart by their
group comes from observing the current Claude Code, and may change. If it does, no live command is
found any more, and the normal rule applies.

A command started in the background leaves no open tool call: the call returns at once with an id,
the turn ends, and the agent continues when the command does. Meanwhile the terminal may show the
worker as idle or as busy. The first source is then an id without a later notification or a call that stops the command. The second source stays
necessary and stays insufficient. Idle agents were seen with helper processes that never end, and
taking those for commands would delay the detection of a stall until the longer limit.

The reverse also happens. The terminal reports an agent as busy although it has written its last
reply. After the idle grace period of silence, a declaration counts if there are no open tool
calls or background tasks. If a command still runs in the background, the worker must also
have ended the turn with the same declaration as on the screen. Claude Code can record this
with a turn duration after the reply. Without that evidence, or while waiting for the model
or an agent, the worker still looks busy. A later request for a person takes precedence,
including when a check returns.

Agents started in the background are recorded in the same way, but they run inside the process of
the worker. The second source does not exist for them, so the record alone decides. While such an
agent runs, a declaration does not count, even if the terminal shows the worker as idle. In 238 such
agents in real transcripts, every one had an end record. 13 of them were silent for more than two
minutes while they ran.

### Waiting for the model

While the model thinks for long or consults another model on the server, the transcript is silent too.
Claude Code writes the answer only when its first tool call or all of it is complete. Workers were
nudged because of that after 5 minutes, and one goal was parked, although all was well.

But Claude Code records each request to the model at once. If that is the last thing in the
transcript, the worker is waiting for the model. Bookkeeping, attachments and messages in the queue do
not count, because they come while the model works. The order of the lines decides and not their
timestamps, because the answer gets the times at which its parts came. The requests of subagents do
not count.

This needs no second source like the process of a command, but the terminal has to show the worker as
busy. An idle one waits for no answer, for example after a person has interrupted it. If the
connection fails, Claude Code records an error, which ends the waiting, or another request, which
restarts the silence. If it keeps trying, only the timeout ends that.

The limit is that for commands. In about 50,000 answers in real transcripts, the slowest took 16
minutes. If the agent hangs without noticing, the limit has to pass twice: once before the nudge, and
once more before the goal is parked. The timeout may come first.

The format of these records is not promised either. Without them, or if anything else follows the
request, the normal rule applies. There is one exception: some versions write a prompt after the
request that it belongs to, but with an earlier time.

### A usage limit is not a stall

A worker whose model refuses to answer because a limit is used up is idle and silent, too. In one night, four goals
met a weekly limit. Each got a nudge, met the limit again and was parked, and each free slot went to the next goal,
which did the same.

**That a limit holds is not stored by itself.** It follows from the goals whose workers have met it and have had no
answer since. So it ends when the first of them gets one, also if that is days before the time that the agent named,
which has happened. And if the last of these goals is parked, reset or removed, nothing is left behind that would hold
up the others: the next start is the try.

**The goal stays `running` and keeps its slot.** Nothing else could use it, because a new worker would meet the same
limit. Its request is in the session, so a short message is enough to go on.

**A round does not start others in the moment in which it lets the first ones go on.** Until one has an answer, nobody
knows whether the limit is over, so goals that try count as goals at the limit.

**What the driver reports is a fact: the model has answered, or it has not, until when.** The format of the record stays
in the driver, and so do the names of the limits. The kernel does not know which of them are for one model only. It
takes goals with the same program and arguments for one kind.

### A dialog is not a stall

A worker that stopped at an approval or a settings dialog writes nothing to the transcript either.
Silence alone cannot tell it from a stall, and a nudge would become input for the dialog.

The status makes the difference. Stall detection applies only to a worker that is idle or working.
If the worker is blocked, nothing is sent, however long the silence is. The status is read again right
before a nudge. If it has become blocked by then, the goal is parked without sending.

**A dialog parks the goal only if it lasts.** At first, pefleet parked at once. But Claude Code refuses some
commands by itself if nobody answers for two minutes, and then the worker finds another way. Three goals stayed
parked although their workers went on, two of them for more than 40 minutes. So a person is told at once, and
the goal is parked after three minutes. If a person answers before that, there is nothing to resume either.

All dialogs get the same wait. Most never go away by themselves, but no terminal says which ones do, and
the only sign is a text on the screen that nobody promises. For the others, the park comes three minutes
later, and the person has known from the start.

The goal keeps its slot meanwhile, and the timeout goes on. Between two rounds, one dialog can end and another
one can open. So if the transcript has something new, also from a subagent, the wait counts from there. The
person is not told of the second one, because the two look the same. And the wait applies only to a worker
that has its request. One that asks at its start, or before the next request, has nothing that could go
on, so the goal is parked at once.

This depends on the terminal reporting dialogs as blocked. Herdr did so for the settings dialog that
appeared right after a reply. Whether every kind of dialog is reported this way is not known.

### One nudge at most

A stalled worker is nudged once. If it stalls again in the same step, the goal is parked. The limit
has the same reason as the one on sending prompts again. If a nudge helps, the cause was something
small like a forgotten declaration. If it does not, the same text is unlikely to work the second
time, and a person looking at the screen is faster. Stalls and unmet completion conditions share
this one nudge per step.

The nudge to a worker that looks busy tells it to keep waiting if it is only waiting for something
slow. If it was not a stall after all, the nudge should not interrupt the work.

### Without a transcript

Sometimes there is no transcript: the prompt is not recorded yet, the agent is neither Claude Code nor
Codex CLI, or the location or the form has changed. Silence cannot be measured then.

The minimal implementation falls back to a simpler check. It notes when it first saw the worker idle
without a declaration, and nudges it once that has lasted longer than the same limit. This cannot
catch a worker that looks busy but is stuck. The timeout covers that. The park reason says which of
the two checks was used.

## Timeouts and park

There are three things to do with a goal that cannot move on automatically: start it over, drop it
as failed, or hand it to a person.

Starting over is not the default because the work is half done. Files have changed and the branch
has commits. Running the same prompt from the beginning would not be a fresh start.

Dropping it is not right either. A worker that timed out may be almost finished, or waiting for the
answer to a single question. A person can tell by looking at its terminal.

Hence the state **park**. A parked goal has these properties:

- The orchestrator sends it nothing from then on.
- The worker's place stays open. The screen and the working directory are what the person examines.
- The reason is recorded in the queue in one line, and a notification is shown.
- Goals that wait for it through `after` do not start.

A timeout is not the only way there. A goal is also parked when the worker stops at an approval or a
question and nobody answers in time, asks for a human decision, cannot be confirmed to have received a
prompt, does not move on after a nudge, or is gone, and when the daemon died in the middle of a launch.
The same goes for the failures in preparing a worktree described above. What they have in common is that the orchestrator
cannot decide deterministically what the right next step is. The rule is not to guess in that case.

Automatic answers to approval dialogs are an example of this rule. A mechanism that answers "yes" to
"may I run this command?" is easy to build. But whether "yes" is right depends on the content, and
the orchestrator does not judge content. Operations that are safe to let through belong in the
permission settings of the agent. If a dialog appears, that means the operation was not allowed in
advance.

A person chooses the way out of park. There are four: resume the worker, with extra instructions if
needed; check the results and mark the goal as done; reset it to pending; or reject it back to an
earlier step with feedback. If the worker meets the completion conditions after it was parked, a
fifth way accepts that and moves on (see the next section). Resuming issues a new token, so a
declaration from before the park is not picked up by mistake.

The number of parked goals also says something about the queue. If the same reason keeps coming up,
the prompts lack instructions, the goals are too large, or too few permissions are granted in
advance.

### A permission timeout before work begins

An automatic review can expire without a decision. An idle terminal cannot prove that a detached command has ended. Only a person can confirm that, for the specific request. [Returning to the preceding gate](TROUBLESHOOTING.md#when-automatic-permission-review-times-out) also requires a matching report and fresh observations. It uses the same queue write as a return after a check, so no crash can leave a released worker eligible for `continue`. The gate asks for another decision and the normal scheduling rules apply again.

### Workers go on after a park

Park is a state of the orchestrator. It does not stop the worker, which may finish and declare
completion afterwards. On Herdr, a worker that was waiting for a slow command was judged to be
stalled and parked, and then declared completion. If the orchestrator ignored parked goals, nobody
would know until a person looked at the terminal.

So every round also looks at parked goals. It only looks and sends nothing. When the completion
conditions of the current step are met, it records the time in the queue, shows it in the list and
notifies once. The conditions are the same as for a running goal: a declaration with the current
token, the artifacts, and the commits. If they stop being met, for example because of new
uncommitted changes, the record is removed.

Meeting the conditions does not make the goal done. It was parked because the orchestrator gave up
deciding, and whether a late result from a worker that timed out or ignored a nudge can be taken as
it is depends on the reason. Code can tell that the conditions are met. A person decides whether to
take the result, and later goals do not start until then.

There are two commands for taking it. `accept` checks the conditions again, accepts the current step
as complete and moves on to the next one, so the remaining steps still run. `done` finishes the
whole goal and ignores the conditions. `accept` was added because `done` alone would skip the
remaining steps of a goal that was parked in the middle.

## Carrying a goal through a list of steps

A single goal can have stages with an order of its own: design before implementation, implementation
before review. If all of it goes into one prompt, the orchestrator sees only the final declaration.
There is no chance for a person to check in between, and no chance to check conditions per stage. So
a goal can have a list of **steps**. Each is given to the worker, and checked for completion, one at
a time.

```json
{
  "id": "search",
  "prompt": "Add full-text search to the bookmarks",
  "steps": [
    { "name": "design", "prompt": "Write a design note", "done_when": { "artifacts": ["notes/search.md"] } },
    { "name": "review", "type": "gate", "note": "Review the design" },
    { "name": "impl",   "prompt": "Implement it according to the design note", "resources": ["db-schema"] }
  ]
}
```

The steps are data in the queue, not code. The orchestrator has a single procedure, "when the
current step is complete, move on to the next", and more kinds of stages do not add more branches.

A goal without steps is treated as having a single one. How goals worked before steps existed lives
on as this special case.

### Requests and completion per step

The same worker carries all the steps of a goal. What it learned in one step (code it read,
decisions it made) is useful in the next.

Still, each request is written so that it works without that context. It contains the prompt of the
whole goal and the prompt of the current step. A worker can be lost on the way, and its replacement
does not know what happened in earlier steps.

A request has text from several people: whoever added the goal, the pipeline, the project, the user, and whoever
rejected or resumed the goal. They do not know of each other, so they can contradict each other, and an agent then
picks one. So the request for a step says what wins: the later part. That fits the order in which people speak. What was said
last, by somebody who has seen the most, comes last.

The ground rules of the orchestrator come at the very end and count above everything. They have what the orchestrator
itself relies on, such as the form of the declaration, the branch and the card for the gate. A project that
replaces every request must not lose that, so there is no file for them, and nothing can be added. At the end is also the
best place for the token, because the worker needs it last. What only a single check needs, such as the record of the
tested commit, is not in them but in the request of the step. Otherwise every worker would read about files that its
pipeline does not have. The price is that whoever replaces such a request has to keep that part.

The shipped implementation request chooses its last testing instruction when the request is assembled. A replacement worker cannot remember the plan, and a personal pipeline can rename a step or replace its whole request. Only the next effective shipped suite or landing request tells us which work we can leave to it. Preview and delivery use the same choice. At landing a plan proves nothing. The worker records the commit it tested, so the checks can compare the trees and allow a merge that changed no files. A tree ID alone would lose the link to the tested revision.

Notes are in the ground rules too, because later steps, a new worker and the person need them in every project. The worker
gets a permission for that one file, or the rule itself would stop goals at a dialog. The whole directory of the goal would be
simpler, but checks and the merge trust other files in there. A link in that directory is not followed for the permission either: the worker
could have made it. Notes are no condition for completion, because a worker that has nothing to say would invent some.

What to do if something is not there that the worker was told to use is a ground rule as well. A worker that takes something else
and says nothing looks like one that has done the step as asked, and that can happen with the requests of any project. The rule
counts only where nothing says what to do then. Otherwise it would go before a step that names something else to use.

One ground rule can be lifted: a person who resumes a goal or approves a gate can ask for a push. Otherwise the worker
would have to refuse the very person it works for. The exception is in the request only if such a text is too,
and it names the place: directly above the ground rules, where nobody else can write. So a heading that looks the same,
in a goal or in the output of a check, is not meant. That is an instruction to the agent and no lock. The orchestrator cannot tell
whether a person or their agent ran the command. The same is true of an approval.

Completion is decided per step, with the same three conditions: declaration, artifacts, commits.
Each step has a new token, so the declaration of one step is never read as that of the next.

Moving on after a step is one write that contains both the decision and the change. Under the lock,
it is decided whether the goal is done (that was the last step), stops (the next is a gate),
continues (the resources of the next step are free) or waits (they are not). If the lock were
released in between, another goal could take a resource that had just been found free.

### A pipeline on top of a shipped one

A copy of a shipped pipeline does not get what later releases change in the original, and nobody is told. So a pipeline of
the person's own can name a shipped one as its base and say only what differs: checks and other entries added to a step,
settings of a step changed, and steps inserted after others. It is one file with one name, as before, so nothing has to say
which of two files wins.

The base is read when the steps are read, by `add` and the other commands that take a pipeline. A goal still gets a copy of
the steps, so the steps of a goal under way never change under it. A release reaches new goals, and those in the queue
through `change --pipeline`, as any other edit of a pipeline does.

Nothing can be taken away. A difference that removes something would keep a release from adding it back, unseen. And if the
base changes so much that a difference has nothing to apply to, the pipeline is refused as a whole, with what is missing,
because half of it could leave out the check that somebody relies on. Added checks can name the check that they go before,
because checks run in order and the last one may land the work.

Only the person's own pipelines can have a base. A project's pipeline is allowed as it is, and with a base, what everybody
runs would change with each person's pefleet.

### Resources per step

Resources can be declared on a goal and on a step. Those on the goal are held for as long as the
goal runs, those on a step only during that step. If only the implementation changes the schema,
other goals can use that resource during the design.

If another goal holds a resource that the next step needs, or needs it and goes first, the goal
waits. While waiting, it releases everything it held. It resumes when it is its turn and all the
resources of the goal and the next step are free, and takes them all at once.

It releases everything to avoid a deadlock. If goal A holds X and waits for Y while goal B holds Y
and waits for X, neither ever moves. When goals wait with empty hands and take everything at once,
this cannot happen. The price is that even resources declared on the goal are not held while it
waits. Between two work steps, that only happens when there is an actual conflict over the next one.
Otherwise the goal keeps what it has and goes on.

### Who goes first

When something becomes free, several goals can be waiting for it. If whoever looks first gets it, a goal
that needs little passes one that needs more again and again. A running goal has an advantage too: it
completes a step and takes what the next one needs in the same write, before anybody who waits gets a
look. Approved goals, which only had to be landed, lost as much time to this as to a lack of slots.

So all goals that could go on stand in one line: first those that a person has marked as urgent, then those that
only have to land, then those under way, then new ones, and within each group in the order of the queue. Nobody
takes a resource that somebody further ahead needs, whether a goal starts, moves on or is approved. Landings come
early because they are short and the work has been approved. Goals under way come before new ones because finishing them
shortens the time that a working tree and a worker are kept around.

Keeping is not taking. A goal that holds a resource and needs it for its next step goes on with it, and a
reservation counts. Otherwise the goal ahead would wait for the holder, and the holder for the goal ahead.

If a resource has several places, the rule is about the last one: those who hold it count, and those ahead who
need it and do not hold it. A goal that waits for a person blocks one place, and only when all are
blocked like that do the others leave the line. A person can lower the number while more goals than that hold
the resource. Then those at work count, and the others wait for them, so the surplus goes away by itself. A
goal that has reserved a place does not wait for one that only holds it too, reserved or parked. Otherwise the
two would wait for each other.

The price is that a resource can be idle while the goal ahead waits for a second one. The goal ahead does not
reserve the first one, because holding one resource while waiting for another leads to deadlocks. Keeping clear
holds nothing. It is also worth it only if the wait ends by itself. If a goal waits for something that another
goal holds at a gate or parked, only a person can end that, so it is not in line and nobody keeps clear for it.
The moment the person does, it is in line again, and the goal that goes on takes nothing new in front of it.
A gate that is still asking its conditions is different: it answers by itself, so those who wait keep their place.

Nobody can take what the first in line needs, and those who hold it get on by themselves, so the first in
line always gets its turn. One gap remains: goals under way can pass a new goal for as long as somebody
keeps adding goals that start without the resource that it needs.

The limit on goals at a time protects tokens, the machine and the attention of a person. A landing costs little
of that, so it does not wait for a slot. The pipeline marks such a step, because the orchestrator
cannot tell a short last step from a long one. Two conditions keep the mark harmless. It has to be the last
step, or the surplus would stay. And it has to have resources of its own, or all approved goals could
land at once. The step still counts once it runs, so no other goal starts until the surplus is gone.

A person can put a goal first. This is a mark and no number, because numbers have to be compared and kept up to
date, and what people need to say is "this one now". An urgent goal comes before a landing: a person has named this
goal, and the pipeline only names a kind of step. It does not wait for a slot either, but only one at a time, or the
limit would mean nothing after a few marks. The others are first in line for the next slot. Until they get it,
everybody keeps clear of what they need, landings too, so a second mark can hold up more than it helps. Any number
may be marked, because otherwise a second mark would have to be refused, or would silently move the first.

The mark changes the order and nothing else. Nobody is interrupted, no reservation is broken, and `after` stays in
force. The goals in `after` do not become urgent by themselves. The command names them, and the person decides. There
is no option for the mark when a goal is added, so that an agent that adds goals does not set it in passing.
No rule sets it either. That only a person uses the command is an agreement, as with approving a gate: the
orchestrator cannot tell a worker with a shell from a person.

Often it is not one goal that comes first but a subject, such as everything about one part of the program. On one day, 21 of
about 25 new goals were put ahead of others. Then being first means little, each goal is passed again by the next ones,
and others have to be moved by hand. So a goal can have a theme, and the person says which themes are in focus. That also
counts for goals that come later. In the records of two days, about half of the times that one goal was put ahead of another,
it was a goal of the same one subject that passed one outside of it.

A theme is only a name. With a state, steps or an end of its own, it would be a second kind of goal, and every place that
lists goals would need an exception. A goal has one theme and not several, because with two it is unclear which one gives the
place, and its time would count twice. The focus is a list and no number for each theme, for the reason given above, and it
is in the queue and not in the settings: it changes while the daemon runs, and the order has to follow from the queue alone.
It moves no goal. Otherwise each later goal would have to be moved too, and nobody could take the focus back.

The focus orders goals within each group of the line, and not across groups. If new goals in focus started before others land
or go on, those would keep their working trees for longer, and conflicts would grow. Among urgent goals it does not count,
because a person has named these one by one. It also goes before a place that was given with the goal: if `--first` went past the
focus, each such goal would undo a part of what it is for. The answer says so, because people expect something else. What a
goal in focus waits for does not come into focus by itself. As with urgent goals, the command names it, and the person decides.

The price is paid outside of the focus. Goals under way there can be passed at a shared resource for as long as
goals in focus keep coming, and nothing prevents that. The focus also stays when no goal of its themes is open. If it ended by itself, the
next goal of the theme would wait, and that is what it is there against.

### Changing goals that are in the queue

Plans change while a queue runs: a goal turns out to need another one first, or something new is more pressing.
Stopping the daemon and editing the file works, but whatever another command writes in between is lost, and an edit of
the order can look harmless and drop a goal. So a change is a decision like any other, under the same lock, and all
parts of it are made together or not at all.

Dependencies end with the start. They answer two questions: when a goal may start, and what its branch starts from.
Once there is a branch, both are settled, and accepting another dependency would promise something that does not
happen. The prompt ends there too, because the worker has it. Taking a dependency away is allowed at any time all the
same. The entry of a started goal means nothing any more, but one that names a goal which is gone makes the whole queue
invalid, so there has to be a way to repair that. For the same reason, a change is refused only for problems that it
brings in, and not for those that are there already.

Steps end one after the other, when they begin. What a worker has been given stays, because its work is there and the
record of the goal counts on it. A step that a goal only waits for can go, and that matters most: the goal may be waiting
hours for the turn at a step that nobody wants any more. It then arrives at what comes next, with the commit it had.
Nobody asks whether a waiting goal has begun its step, so the record has to say it. Where it cannot, for example after a
goal was parked there, the step counts as begun. An unneeded step costs time, a dropped one can cost work.

The new steps come from a pipeline and not from a command that drops one, so the next goal gets the same ones. pefleet
does not know which pipeline a goal came from, and the last begun step that both have says where to go on.

A place does not end with the start, because it also decides who gets a slot or a resource next among goals under way.
It is relative to other goals and no number, for the reason given for urgent goals: numbers have to be looked up, and
they shift while the orchestrator adds and removes goals.

Whoever keeps putting goals first can keep another one waiting for ever. Nothing prevents that, since the person decides,
but nobody remembers who was passed last week. So the queue counts it for each goal and shows it where the next decision is
made. Only what a person does counts. A goal that is passed because of the rules of the line has not lost its place.

### What happened between steps

When running on Herdr, the first step completed unattended and the goal stopped at its gate, but the
next request could not be sent, neither after a rejection nor after an approval. Right after
declaring completion, the worker had shown a settings dialog that had nothing to do with the work,
and was blocked. The step still counted as complete, because the declaration and the artifacts are
checked before the status. But nothing is sent to a blocked agent, so the goal was parked just
before the next request.

That park followed the rules, and dialogs are still not answered automatically. What changed is
resuming. When a goal was parked before a request was sent, resuming now sends the request for the
step and any feedback that was not delivered, not just an instruction to continue. The queue records
which step the worker was last given, and resuming compares it with the current one.

What a person says when they resume a goal is kept in the same way as feedback: it gets into the queue
in the write that resumes the goal, and the time of delivery is recorded. So it reaches the worker also
if that one is a replacement, or if the first attempt to send it fails. It has a list of its own,
because it rejects nothing, and a goal that was rejected always needs a person at its gates.

A problem that stays hidden in a goal with one step shows up between steps. In an environment where
the worker asks something after every reply, a goal with steps calls a person at every transition.
Two ways out worked in such runs. One was to close the blocked worker and resume, which gave a new
worker the feedback and the remaining steps. The other was to start the agent with permission
settings under which the dialog does not appear. Then the same worker went through all the steps,
and the approval at the gate was the only thing a person had to do.

## Finishing work that needs no PR

An empty branch could mean that the work is elsewhere or that the worker has done nothing. The worker can propose an explanation at an eligible step. Making the PR checks pass on that evidence would let it decide for itself. Instead the goal stops before the checks, at the same index so dependencies on later steps still wait. Only a person in inbox can waive the listed work. Rejection restores the same work step.

The proposal and decision live in the queue. A fresh revision distinguishes two proposals even at the same commit in the same second. Recording the answer and the move together lets a second reader see that the question is over. The reason and links stay out of the shared history, as other free text does.

## Where to put gates

Park is an unplanned stop. A **gate** is a planned one: an entry in the list of steps that says
"stop here and hand over to a person". A goal that reaches a gate sends a notification and does not
move until a person approves or rejects it. The worker is not asked to do anything.

The criterion for a gate is the same as for completion. If the orchestrator can decide from evidence
whether the next step may begin, no gate is needed. Gates go where it cannot. There are three
typical places:

- Between design and implementation. The existence of a file does not show whether a design is
  sound, and a mistake that gets through here is the most expensive to fix.
- Before operations that are hard to undo or visible outside, such as merging, publishing, or
  changing a shared environment.
- Between splitting up work and running it. If an agent splits a large request into goals, a person
  should approve the result before it enters the queue. Running an approved goal and creating new
  goals are not the same, because mistakes have different consequences.

A gate after every design makes each goal wait, often for a whole night, and most designs leave nothing open. Without
one, a worker that has a question guesses, or asks when the code is there. So a gate can be there only for questions.
The worker has to say whether it has one, because nobody can tell silence from a question that was forgotten. What it
decides without asking is seen at the next gate, and the request names what is worth a question. An answer goes back
through the step that has asked: the design is then one that can be followed, and not one with a list of answers beside it.

Gates directly reduce what parallel work gains. Five goals with three gates each call a person 15
times. Adding checks that a program can do (tests, lint, the format of artifacts) is
also a way to need fewer gates. Another one is to let some of them open by themselves, see "Gates that open
by themselves".

The first step cannot be a gate. If work needs approval before it begins, that decision comes before
the goal is queued, and is expressed by not queueing it.

### Resources while stopped at a gate

Resources are handled differently at a gate than in park. A gate is expected to take as long as
people take, and the worker has finished its work and is waiting. By default, a gate therefore
releases the goal's resources, and other goals go ahead. After the approval, the goal is treated
like any goal that waits for resources, and the next step begins once they are free and it is its turn.

At some stops, a rejection is expected to resume the work on the same resources, for example while
waiting for a review. There the goal should keep them. With `hold` on a gate, it keeps its own
resources and those of the preceding work step for as long as it is stopped there. At a gate that
releases them, the rework after a rejection waits until they are free.

`hold` keeps resources and does not take them from others. A goal can arrive there with empty hands,
because the stop before was a gate that released them, or because it was accepted from a park that
did. If everything it would keep is free, it takes that. Otherwise it stops at the gate and holds
nothing, and the person is told which resources are missing, since they may want to try the result
out. It does not wait for the resources first, because the person can look at the results without
them. It does not take them later either, because the person would not notice the difference. Only an
errand holds them for as long as it lasts, like at any gate, and it starts only if they are free.
After the verdict, it waits for what the next step needs, like any other goal. The queue records
that the goal arrived this way, so what a goal holds still follows from its own entry alone.

In both cases, a verdict makes the goal `waiting` until the next round resumes it. If the gate
released the resources, another goal may have them by then. If it kept them, the goal must not lose
them in this short time, or `hold` would be worth little. It therefore reserves what its next step
needs until it resumes. The same goes for a parked goal that kept its resources.

The reservation is all or nothing. If another goal holds part of what the next step needs, or is ahead in
line and needs a part that this goal does not hold yet, the goal
releases everything and waits with empty hands, like any other. Holding one resource while waiting
for another is what leads to deadlocks.

With a fixed rule for each state, it is predictable what goes ahead and what waits while nobody is
watching.

A gate does not release goals that wait through `after`. They wait for the goal to be done, and the
gate comes before that. The exception is a dependency that names the gate or an earlier step.

### Approving and rejecting

There are two ways out of a gate.

An approval moves the goal to its next step. If the gate was the last step, the goal is done.

An approval is for the commit that git named just before the write, because git is not asked under the lock. A
commit in between is treated like one made right after the approval. If the next step lands the work, it compares with
the commit that was seen (see "Landing"). Nothing compares if the gate ends a pipeline with pull requests: opening it
pushes nothing, but a later errand can push such a commit, and the pull request then shows it. A pipeline of your own
that pushes after a gate, or works between the gate and the landing, has no such comparison either.

A person often means "yes, but do this in the next step". Without a place for the second half, they had to reject work
that was fine, or to wait for the next step and type into the terminal of the worker. So an approval can have a text. It
is written together with the approval, for the next step that a worker does, and goes the way of the text that comes
with resuming a parked goal: it stays in the queue until a worker has it. It is no feedback, because nothing was
rejected. Gates in between do not get it, since nobody works there. If no work step follows, the approval is refused as
a whole. Opening the gate and dropping the text would lose the half that the person cared to type.

The text has an option of its own. A bare word after the ID could be a second goal or a condition, and pefleet would
have opened the gate on a guess.

A rejection sends the goal back to an earlier work step with feedback. By default that is the work
step right before the gate, and an earlier one can be named. All steps after it run again in order.
If the goal goes back to the design, it passes through the implementation and the gates in between
again.

A rejection saves the feedback and rewinds the step in a single write. With two writes, a crash in
between could leave a goal that was rewound but lost its feedback.

The feedback is added to the request when the step is given to the worker again. The time of
delivery is recorded, so that the next request does not repeat it. Feedback is kept in the queue
rather than dropped once it is sent to the worker. If the worker is lost before the delivery, its
replacement gets the same feedback.

The rework also gets a new token. The declaration from before the rejection is still in the
terminal, but its token does not match.

A rejection does not touch the working tree. No commit is undone and the branch does not move back.
The worker addresses the feedback on top of its earlier results. Most feedback has the form "fix
this part", which is closer to a correction than to a fresh start. Rewriting history is hard to
undo, so a person does it if it is needed.

A parked goal can be sent back to an earlier work step with the same command. This is for cases such
as a goal parked during the implementation, where it turns out that the design was based on a wrong
assumption. To continue the same step, resume it instead.

### Landing

A worker can find a defect in the approved work while it runs the full checks, before it reports completion. No extension has an answer yet. An explicit, request-bound [repair report](PIPELINES.md#return-to-implementation) allows one rewind through rejection with feedback. A human question still stops the worker. Returning only to the gate would skip implementation and testing. Limiting this to one per goal prevents a new step attempt or approval from silently renewing permission. Approval of the revised work remains a separate decision.

The gate before a merge is one of the typical ones above. Without pull requests, somebody then has to do
the merge, and with several approved goals, each one needs the trunk with the one before it, and a new
run of the tests. This can be a step after the gate. An approval there means that the work may go in.

The work is divided as everywhere else. Merging can need understanding, so the worker does that, in its
own worktree. Moving the trunk must be right every time, so a program does that: a check at the end of
the step. It moves the trunk only if that is still the commit that was merged and tested, and git
itself compares the two. An agent that is told the same would be one forced move away from losing work.

Sometimes the program cannot decide: the worker has changed more than was approved, and a person has to
look again. The goal is parked then, and holds what keeps landings apart, so a whole night can pass in which
nothing lands. Letting go at once would be wrong too: if somebody is there, they look within a minute, and
the goal can land as it was tested. So a step can say how many minutes the goal waits. After that, it goes
back to the gate before the step, because a gate is the stop that is expected to take long and holds nothing.
The commit that was checked counts as the arrival there, and the reason stays with the goal. An approval then
means the work as it is now, and the goal gets in line again. The price is another run of the tests if the trunk
has moved. No condition can open such a gate, since a program has just asked for a person. The time is a
key of the step and not a setting, because a step before any approval has no gate to go back to.

The trunk belongs to a person, and is usually checked out where they work. To move only the branch
would leave their files behind. They would look like changes that undo the landed work, and the next
commit could do just that. So the files are updated with the branch. git can do this without touching
anything it does not have to, and refuses if something is in the way. Stashing the changes of the
person and bringing them back was rejected: that can end in a conflict, in a checkout that nobody is
looking at. If it cannot be done safely, the goal is parked, like everything that code cannot decide.

**What an approval covers.** The person approved one commit, and something else lands, because the trunk
has moved on. Asking again every time would make the approval worthless. Never asking would let code in
that nobody has seen. What git makes of the approved commit and the trunk without help needs no new
look. Neither do files in which git found a conflict, since resolving these is what the worker was asked
to do. Everything else does, also what the person has asked for along with the approval: the worker may do that while it
lands the work, but nobody has seen the result. The check repeats the merge on its own and compares, so this does not
depend on what the worker says. For the same reason, the commits of another goal that has not landed
need a look, even if they came in before the approval: the person who approved one goal may not know
that it brings another one. If that other goal was rejected after this one had started from it, the check
says so and names `reject` as the way out, because `accept` would land what a person has turned down.
Only the queue knows of the rejection, and only git knows whether the commits are still there. So the
rules note at the moment of the rejection which goals have started from that work, and the check compares
the commits.

**After conditions, nobody has looked.** The trust in how a worker resolves conflicts comes from a person who knows
the work. If the gate opened by itself, the resolved files are compared too: each side must have kept its
change, and nothing new may be there. Entries that both sides have added to a list still pass, or
nearly every night would end with the second goal. The check learns from the orchestrator who opened the last gate.
That is only true for the commit if the landing comes right after the gate.

The person answers with `accept`. The check remembers what it has shown, and lets exactly that pass when
a person runs it. The record alone would not be enough, because the orchestrator could stop after
writing it and before anybody was asked.

**A trunk that keeps moving.** A person may commit to the trunk while the tests run. The worker looks
once more before it declares completion, and a check of its own looks after that. It is apart from the
others because a check sends the worker back only once, and a moving trunk is not a mistake of the
worker. Each has a limit, and after that a person is asked.

An approved goal does not wait for a slot, and comes before all others (see "Who goes first"). One goal
lands at a time. The step holds a resource for that, and the one for running all tests too, because it
may have to. Both are taken at once, so there is no deadlock. A goal that is parked while
landing keeps them. That holds up the others, but it also means that the result is still up to date when
the person has made room for it.

### Gates that open by themselves

A person who approves every correction of a document without reading it learns to approve without reading. And at
night nobody approves anything. So a gate can name conditions: programs that look at the result first. If all of
them agree on the commit with which the goal arrived, the gate opens for that commit. In every other case a person
decides, as before.

This does not contradict the criterion for a gate. A program still cannot tell whether the work is good. It can tell
which paths have changed and how much, and a person has said beforehand that for such changes they do not need to
look. That is a decision about risk, and it can be wrong: a small change can do great harm, and a document can be
an instruction to agents. The two conditions that come with pefleet go no further than what git can prove. "All tests
have passed" and "users have to do nothing" are not among them, because both are the word of the worker.

- **Only the gate switches it on.** The person who adds the goal and the settings can only switch it off. Whoever reads
  the pipeline sees which gates have conditions, and no setting can add one to a gate whose author wanted a person there.
  The most careful one wins. [After a merge](#who-has-the-next-move), it is different: then somebody has decided already.
- **One commit is approved.** The conditions are asked about the commit of the arrival. If the branch, the
  worktree or the list of conditions is another one after that, a person decides.
- **They are asked once.** After a no, the person has been told and may be reading. A gate that then opened under
  their hands would be worse than one that waits. For the same reason, a goal that was ever rejected is not asked
  about: the person has seen something in it that the conditions had not.
- **Whatever is unclear leads to a person.** That goes for a condition that is broken or too slow, for a git that does
  not answer, and for an orchestrator that ended in the middle. The record that the conditions are due is written
  together with the arrival, so a crash cannot leave a goal at a gate of which nobody hears.
- **A person is always faster.** An approval or a rejection counts also while the conditions run. Their late answer
  finds another record and is dropped.
- **They have names of their own.** A check says 0 also when it has nothing to look at, and the one that lands the work
  does more than answer. So only programs below `gate/` can be conditions.
- **The worker hears nothing of it.** A no is not a request to fix something. A worker that was told "more than 50
  lines" would make the change smaller, not better.
- **There is no notification when a gate opens,** because a notification means that somebody is needed. The history
  of these openings can be looked at later, and it outlives the goal.

The programs compare what git has stored, and not what the repository says about it. A worker can change
attributes, settings and even the history that git shows, sometimes without meaning to, and then a diff
leaves something out. What cannot be shown in lines goes to a person. They also compare with the branch that the work
is meant for, and not with the start of the goal. A goal that started on the work of another one would
otherwise look small, and bring that work along.

None of this stops a worker that wants to get past the gate. Without a sandbox, it can approve itself. The conditions
only have to hold against normal work.

### Receiving verdicts from outside

An [issue comment](GATES.md#suggest-a-decision-on-an-issue) can only suggest a decision. Collecting it as a verdict would give whoever can post the power to pass a gate. Instead the person chooses a single author and permalink. The suggestion lives in the view until confirmation. The target also covers files outside git, since a design can change without a commit. A local rejection based on this suggestion is bound to that revision too. Separate internal verdict words let an older daemon refuse an answer whose checks it cannot perform.

A verdict on a gate does not always come from a command. If design notes or code are reviewed in a
review tool, the decision is made there. Typing it again as a command is wasted effort.

At the same time, the orchestrator should not be tied to a particular review tool. Each one has its
own way to get results, its own authentication and its own idea of an approval. Building that in
would burden users who do not need it with dependencies and settings.

The minimal implementation defines one directory for verdicts, and every round picks up the files
there. Everything specific to a tool stays in a small program, the adapter, that reads the tool's
result and writes the file.

```json
{ "goal": "search", "gate": "design-review", "since": 1795400000,
  "verdict": "reject", "feedback": "It does not say how the index is updated", "source": "example-review" }
```

The orchestrator could also have called an external command. There are three reasons against it. The
round would wait for that command, and its slowness and failures would affect the round. The
orchestrator would start programs that hold credentials. And it would not suit tools that push their
verdicts, for example through a webhook. With files, the adapter can be a scheduled job, a service
that reacts to notifications, or a person. The orchestrator only reads what is there.

Adapters do not write to the queue directly. That takes the lock and validation, and approvals and
rejections promise to change the state and save the feedback in one write. Every adapter would have
to keep that promise. A verdict from the directory is applied with the same write as a person's
command. Feedback reaches the worker once, and the token is renewed, just the same.

A verdict has to say which stop it is for, with three values: the goal, the name of the gate, and
the time the goal arrived there. The time is needed because a goal can arrive at the same gate more
than once. After a rejection and the rework, it comes back. If an approval for the earlier visit
arrives late, the goal and the gate alone do not distinguish it from one for the current visit, and
results that nobody reviewed would be approved. The adapter gets the three values from the `gates`
command, which lists the goals waiting at a gate, and copies them into the verdict. While a gate asks its own
conditions, the command says so, because perhaps nobody is needed there.

These three do not say what was read. While a goal is at its gate, a person or an errand can add a
commit, and an approval that arrives after that would let work through that nobody has seen. So a verdict can
also name the commit that was reviewed, and it counts only while the branch is at that commit. If nobody can tell
where the branch is, it does not count. The same holds for a rejection: its feedback is about work that is no
longer there. The commit is optional, because not every goal has a branch, and for a tool that answers within
seconds it matters little.

Nothing that arrives is trusted. The following are not applied. They are moved aside with the reason
and logged.

- Malformed files: not valid JSON, required fields missing, a rejection without feedback
- Verdicts for goals that are not stopped at a gate or do not exist
- Verdicts for another gate, or for an earlier visit to this one
- Verdicts that name a commit, if the branch is at another one
- Repeats of a verdict that was already applied (the goal has left the gate by then, so the rules
  above catch them)

The final check whether a verdict applies happens inside the write to the queue. Only the commit of the
branch is looked up just before that, because git is not asked under the lock. If a person decided
by command between reading and writing, nothing changes. Each file is claimed by renaming it before
it is processed, so that a daemon and a manual round running at the same time do not process it
twice.

Approvals and rejections are recorded with their origin: a person's command, the verdict of which
tool in which file, or the conditions of the gate.

A program that can write to this directory can pass gates. By default it is in the same place as the
state of the orchestrator, and whoever can write there can already change the queue, so this does
not widen any permission. But the feedback of a rejection ends up in the prompt of a worker. Where
anyone can comment in the review tool, the adapter has to decide whose comments to pass on as
feedback.

### Why a review tool is started by pefleet and writes no verdict

A card says what to decide, but a change is read in a tool with lines to comment on. An adapter for such a tool had to
know goals, gates, the time of the stop, the directory for verdicts and when a commit still counts. That was most of its
code, and a person had to find it, copy it and start it. So pefleet does that part, and the tool gets two commits and
answers with the comments.

**The tool runs as long as the review.** Two short calls, one to open it and one to ask how it is, would leave each tool to
find a place for its state. One that runs in a terminal has none, and one with a server cannot always say afterwards how
a review has ended.

**A process of its own waits for it.** `inbox` can be closed, and the result has to arrive all the same. The daemon does
not wait either: it would have to start programs in the name of a person, and an update of it would end their review. The
process that waits looks every few seconds whether the goal is still at the gate, and ends the tool otherwise. A server
that nobody ends would stay for days.

**A review without comments approves nothing.** A tool can call it an approval if somebody closes it, or if other people
can press a button there. So `inbox` asks, and the yes goes the same way as every other one.

After a base merge, the person can review the comparison in `inbox`. Matching the objects and modes on both sides of every changed path avoids treating whitespace or binary edits as equivalent. Only explicit confirmation creates a second review for the displayed range. The old review and the separate decision to approve keep their original meaning.

**Comments go back at once, but only if they are about the work as it is.** If it has changed during the review, if the
review is about one part of several, or if no daemon runs, they wait, and the person sends them with their own no.

Which gates offer a review follows from facts and from no key in the pipeline. People have copied pipelines, and goals
keep their steps, so a key would be missing exactly where somebody waits. A wrong guess only shows one word too many.

### Why decisions are cards with an answer

With several agents side by side, the work soon waits for the person more than for the agents. A list of what waits
says where to look, but not what to decide. If the person has to find that out from a terminal or a diff each time,
the list only makes the queue in front of them visible. So the agent is asked to do that part: it writes a card with a
fixed set of texts, and the person reads the same things in the same order for every project.

The person reads the cards in one view, `pefleet inbox`, and can answer there. Such an answer has a fixed form too:
yes, no, one of the options, or a text. It belongs to one question, which is a card or one stop of a goal at a gate,
so whoever reads it need not guess what it was for. A yes or no at a gate is a verdict that the orchestrator applies
itself. pefleet does not know what follows from any other answer, so it leaves that to the reader: an agent, or the
program that has asked, such as a watcher. The card names such a program, and then no agent reads the answer.

Work can change between reading and answering. A yes at a gate therefore counts only for the commit that the view has
shown, if the goal has a branch, and for the files that the last step had to write. Any other answer is not refused
because the work has changed. An agent that reads one to a card about a goal is told whether the work is still what
the card is about, if pefleet can tell. A program has to look at the work itself. The command `approve` does not know
what the person has read, so it takes the commit that the branch is at when it is called.

An answer does not prove that the work is right. The person may have read only the card, and the first card is from
the worker, about its own work. So the checks and the diff are still needed. An answer does not prove who gave it
either. The next section says why, and has the other details.

### Saying what a person has to decide

When a person needs an explanation the operator can compare the card and the exchange while both are visible. A question alone tells us little. Keep the classification on the private card so it follows the same lock, replacement and deletion rules. Only a fixed writing check can reach another writer. This lets a queue learn without turning somebody's words into instructions. A draft may never be applied, so comparisons start from the checks that writers report using.

A person who looks after several projects does not read along. When a goal reaches a gate, they have forgotten
why it exists, and the chat in which an agent explained it has scrolled away. So what they have to decide is
written down once as a question, the evidence, the consequences of each choice and a recommendation with its risks.
The reader needs the finding even when they cannot open a link. The author gives the place to check and the finding
in `about`. The view numbers the targets in `more` in that order. This keeps the links usable by programs that read
them and lets the view show old cards without guessing what a link proves.

A card decides nothing, with one exception: at a gate with `only_if_asked`, the worker says whether there is a question
at all. Only the clear statement that there is none lets the goal pass. A missing, damaged or old one stops it. The
statement takes the place of the card, so the two cannot contradict each other. The queue alone says which goals need a person, so a card that nobody wrote
hides no goal, and one that stays behind keeps none in the list. That is also why cards are not in the queue:
each would be an event there, and questions that are about no goal would have no place. They belong to the user
and not to the project, because the person has one view for all projects.

A card can become out of date in two ways. If the goal has left the stop that the card is about, the card is
over. The stop is the gate and the time of arrival, as for a verdict from outside. If the goal is still there but
the work is different, the card stays, with a warning. The work is the commit of the branch, and also the files
that the last step had to write: a design often is on no branch, so a commit proves nothing about it. The author
has to name the commit that they have read, and the command does not offer it to them. Otherwise it would
only say where the branch was when the card was written, and not that somebody has looked at that.
The files have no such protection: their fingerprint is from the moment when the card is written, so a change between
reading and writing goes unnoticed.

The worker of the step before a gate writes the first card, because it knows the work best, and often nobody else is
there to write one. It does so before it declares completion. Until then the goal is not at the gate, so nobody sees the gate
first and its card later, and pefleet never has to wait for a card, which could hide a goal. Nobody knows the time of arrival
yet, so such a card names the time at which the step before the gate began. A rejection begins the step anew, and the old card is over.
The token would not do: a check that asks for a fix gives the worker another one, on the way to the same gate. A worker that
recommends its own work proves nothing, so the card always says who wrote it, also if the agent has no session that pefleet knows.

A worker that needs a decision before finishing writes a card for the park. The request token ties it to this attempt,
because a person can resume the same step and face another decision there. A card errand saves and restores the parked
step’s token so that finishing the card cannot count as finishing the step.

pefleet asks for the card in its own part of the request and not in that of a step, because it is the same for every project.
It also gives the worker the permission, since a question to a person at that point would stop the goal just before its gate.
The permission is for this one command. That is why the worker passes the card to the command and writes no file: for the file it
would need a permission of its own. And that is why a card can be written in lines: Claude Code refuses a command with JSON in it, also
if it is allowed. Both were tried with Claude Code 2.1.347.

Workers get the command and minimum field rules in the request so a replacement can write a card without a skill or a successful guidance lookup. Only writers need the additional advice. It travels with the existing guidance lookup, separately from the checks selected by past findings. This keeps the stamp about those checks alone.

The person chooses the language of cards, because they read them all day. The agent has to ask for it, and nothing
checks whether it has followed: a card in another language still says more than none.

How a card is written decides how fast it can be read, and what is good style differs between languages and people.
So a program of the person can look at the text before the card is stored, and the agent has to change what it finds.
That program does not rewrite anything: a yes covers exactly what the card says, so the words have to be those of
the agent that acts on them. And if the program fails, the card is stored all the same. A question that is badly
written is better than one that never arrives.

Cards of other queues are left alone. To find out whether one of them is over, pefleet would have to run the
settings of that queue, only because somebody wrote a card elsewhere. The view has loaded them anyway, so it
hides what is over, and the next command for that queue tidies it away.

The person can answer where they read the card. The answer goes into the card, and an agent reads it there. pefleet
does not carry it out: a question can be about anything, and only the one who has asked knows what follows from a
yes. Nothing is typed into the chat of the agent either, because pefleet cannot see whether something else has the
keys there.

A yes or no at a gate is the exception. What follows from it is known, so it goes to pefleet, as a verdict like one
from outside, and no agent decides in between. It works when no session runs, such as in the night. The view does not
change the queue itself, because it is open for days and can be older than the pefleet that writes the queue by now.
The form of a verdict is promised.

Such a yes lands work, and a key is quicker than a thought. So the view remembers what it has shown: the stop, the
card, the commit, and the files that the last step had to write. All of that is looked up again when the person
confirms, and any difference is a refusal with its reason. The commit and a fingerprint of the files go into the
verdict, so the round compares them once more. That matters because a watcher can send the worker on an errand after
the yes, which waits until the errand has ended. Without a daemon nobody can answer, because the file would lie there
until somebody starts one. That can still happen if the daemon ends right after the answer, and the view says so. A no
compares only the stop, since more work does not make it wrong.

The separate local landing and test keys record the exact action a person confirmed. A lone y in a draft can show the same local landing offer before the answer is saved. Only L in that choice requests approval, so pressing Enter twice still sends text. No words in a saved reply can invoke either action. Local approval uses the same gate event and its approval record survives a restart. A test has no transactional result. Reserving it first can lose an invocation after a crash, but avoids sending a second one when the first may already have run. Its result never opens a gate.

An answer is used once. Reading it marks it as read, so no second session pushes the same release again, and from
then on the person cannot take it back. It is printed first and marked after that. If the program ends in between,
the answer comes again, and the other way round it would be lost. The event of `wait` names the card and not the
answer, so nobody acts on that line.

A program can ask too, such as a watcher that has found a comment on a pull request. Its card says who reads the
answer, and then no agent does: the one that looks first would use the answer up, and the program would wait for ever.
So an answer can start something without an agent that judges it before. For pefleet nothing is different. The kernel
says what fits a card and whether it is over, and no decision about a goal looks at what is in one. But the text has to be more exact: a
person who says yes to a program gets what the program does, and not what they meant. The name of the program is there
against accidents. It is no lock, for the same reason as above.

A program can read its answer again, and for an agent that would be a mistake. An agent that comes second does not know
what the first one did. A watcher comes again as a matter of course, because its worker was busy or the network was
down, and it is built to go on where it has stopped. It also has no session by which one could know it. Such a card can
end with a goal, because nobody is there who would close it when the goal is done.

An answer proves little about who gave it. Workers run as the same user, so whatever the view can write, they can
write too. A password or a signature in between would be in their reach as well. So no command gives an answer, the
view takes none in a terminal that an agent has opened, and it says which answers it has not taken itself. That
protects from mistakes and makes a forged answer visible, but it stops nobody who wants to deceive. A lock has to be
where the worker has no login.

### Trying something apart from the real queues

Queues of one person share a list, cards and notifications, because the person has one view for all of them. So a
queue that somebody has made only to try something would be in that view too, and the trial would see the real cards.
An agent that tests pefleet does this all day.

`PEFLEET_SANDBOX` names a directory that holds all of it. It is a variable and not an option, because the daemon,
checks and setup commands inherit it. One call without the option would be enough to reach the real queues.

pefleet does not guess that a queue is a trial. For a guess, there is only a `PEFLEET_HOME` that the list does not
know, and a real queue looks the same before the first start of its daemon. A wrong guess hides a goal that waits for
the person.

For the same reason, what leads out of the sandbox is refused and not bent into it, and an empty value is refused too:
it is what a shell gives for a misspelled name. A warning would come too late, because the file is written by then.

`init` marks the queue of a sandbox. A queue without the mark is refused, because the directory that somebody names can
be that of a real project, and a copy of a real queue has goals whose worktrees and branches are the real ones. Where
the goals are is looked at each time the queue is read, and not only when one starts: cleaning up deletes more than
starting does.

It is no protection, and workers do not even get the variable. Only the command for their card names it. A terminal cannot be put into a directory either, so a
sandbox has no default for it, and somebody has to name one.

Outside of a sandbox, a view still runs the `pefleet.conf` of every queue that it shows. That file says where the queue
is, who waits for whom and how to look at a worker. If the daemon wrote these values down instead, they would be missing
from an older daemon and wrong after a change.

### Gates that take a minute

A person who is asked for twenty things begins with the one that is first, and the short ones among them wait as long
as the reviews. So what takes a minute comes before everything else, also before what holds up other goals: whatever
is behind it loses little.

The pipeline says which gates these are. pefleet cannot find out: the last gate of a pipeline can be a look at a
trial or the review of a pull request, and a small change is not always a small decision. A wrong guess would put
reviews first, and nobody could correct it. Whoever wrote the gate knows what it asks for. An agent could say it in
a card, but the notification comes before any card, and goals without a card are the ones that get forgotten.

The mark only changes what people see. No rule about the queue reads it, so a wrong one costs attention and nothing
else. If a check sends a goal back to its gate for another look, the mark does not count, because
somebody has to find out what has changed.

### The daemon while goals wait for a person

There are two views on when the daemon should end: when no goal can move on automatically, or only
when no goal waits for a person either.

The minimal implementation first did the former. If only goals at gates were left, it ended, and a
person started it again after an approval or a rejection. One decision, the approval, then came with
a second task, the restart. If that was forgotten, the goal was approved and nothing happened.

Now it does the latter. As long as a goal is at a gate or parked, the daemon continues its rounds.
Approving, rejecting and resuming are commands that change the queue. They can be run from another
terminal, and the daemon carries on from the changed queue in its next round. Parked goals are
included because a person can send them back to work too, and because the daemon watches whether
they complete after all.

The daemon ends when no goal waits for a person either, for example when all goals are done and
cleaned up. It also stays for finished work that nobody has merged yet, if it can notice the merge. If the
person does nothing, it never ends. That is acceptable because waiting costs little. For a goal at a
gate without watchers, a round does nothing but look for verdicts. For a parked goal, it reads the
state and output of the worker. It never calls an agent. To end it earlier, use the stop command or
send the process a signal. The workers and the queue stay as they are, and a restarted daemon
carries on from there. Only a goal that was being launched may need a person, because the new daemon
cannot always tell how far the launch got.

The interval between rounds stays the same while waiting for a person. A longer one would cost even
less, but the worker would start later after an approval. The difference does not justify a second
interval. The wait is logged once, when it begins, and not in every round.

Sometimes the old behavior is what you want: a script that waits for the daemon to end, or a machine
where no daemon should stay around. A setting brings it back, so that the daemon ends when no goal
can move on automatically.

### A daemon that nobody watches

The daemon has little to show, so it should not need a window that somebody could close. It runs in a
session of its own, and no hangup of a terminal reaches it. But then nobody sees it end either. Three
things follow.

**Others have to be able to tell whether it runs.** A file with its process ID is no proof. A daemon
that is killed leaves the file behind, and the system gives the number to another program. Whoever
then stops "the daemon" ends that one. So the daemon holds a lock of the system for as long as it
lives. The system releases the lock however the process ends, and says which process holds it. The file
with the ID stays for older versions, and for file systems without locks.

**Everything it says has to go to the log,** also a crash, and what it says before it is ready. The
command that starts it waits until it is ready, and passes on the reason if it fails.

**The place where people look at the goals has to say that nothing moves them.** The list does so if a
daemon would have something to do. It says this apart from the table, because programs read that.

### Looking after goals while they wait

A goal at a gate used to be left alone completely. That is fine for an hour. Over days, the main
branch moves on, pull requests get conflicts, CI fails, and the person who finally has time for the
review finds something that has to go back first. The worker is still there, knows the work, and has
nothing to do.

So a gate can name watchers. Like checks, they are external programs that answer with an exit code,
because what to watch depends on the tools in use. When one finds something to fix, the worker gets
an **errand**.

An errand is not a step. If it were, the goal would leave its gate, its position would change, and
goals that depend on the gate would have to wait again. The goal stays where it is, and the errand
is a record next to the status. What decides whether it is complete is the same code as for a step:
token, declaration, commits, checks, nudge, timeout. Only three things differ: what is demanded,
what happens on success, and what happens on failure. A failed errand does not park the goal. The
goal is waiting for a person already, and the gate is the better place to wait.

The danger of such a mechanism is an endless loop: the watcher complains, the worker fixes
something, the watcher complains again. The watcher therefore names each problem with a key, and a
goal never gets two errands for the same key. The key is written to the queue together with the
errand, before anything is sent. If the orchestrator dies in between, an errand may be lost, and a
person hears about it. It is never sent twice.

The key decides what counts as the same problem. For a conflict it is made of the commits on both
sides, for a failed check of the commits it failed on. A worker that could not fix anything is left
alone, until the situation is a new one: somebody pushes, or one of several affected pull requests is
merged or closed. Such a watcher also has to wait for the
whole answer. If it reported the first failed check while others still run, the key would be used up
before the rest is known.

The worker gets the names and links of the failed checks, and not the logs. Strangers can write into
logs and descriptions, and what a watcher prints is an instruction.

For a failure unrelated to the change, the worker can give evidence in a file when the owner has
allowed a retry. The last check of the errand can still verify who asked and which work was checked.
It records the attempt before it asks GitHub. A crash can cost a retry, but a restart cannot spend
the same minutes again. The watcher follows the result because a build can outlast the check.
The key of the errand alone would confuse an old failure still on display with a new failure.

Comments are different, because their text is the whole point. So the worker gets it, but only in a file, only from
people whom the person has listed by ID, and with the request to propose and not to obey. A proposal is a card, and
the person decides about each thread. Only then is something changed, and only a script posts, word by word what was on the
card. It compares the card with its own file first, because a worker could have written to either. This avoids
accidents and is no lock: the worker has the login of the person.

Several changes confirmed together still have one answer per thread. The provider knows which option is a change and which revision and reply it covers. It gives inbox the option and a fingerprint of the proposal. The watcher checks that fingerprint again because the proposal can change even after the card has been answered. A changed head before dispatch needs a new decision. This leaves the timing and recovery of individual answers in one place.

Whether a comment is dealt with is not in a list of pefleet's, but on GitHub, as a 👀 of the person. They can set it
or take it away by hand, the reviewer sees it, and no second record can differ from it. The reply goes out before the 👀.
A crash in between leaves a reply without its mark, and the last line of the reply says which decision it belongs to, so
it is found and not posted again. The other way round, a comment could be lost without a word.

A request that cannot be sent yet, because a resource is taken, is thrown away. By the time there is
room, the problem may be gone or another one. The watcher is asked again instead.

Watchers ask services that can be slow or down. They run at the end of a round, and once they have
taken longer than the interval between rounds, the goals that are left wait for the next one. The
goal that has waited longest comes first. One dead service then slows the rounds down, but does not
stop them.

An approval and an errand exclude each other. The person would approve something that is just being
changed. The command refuses, and a verdict from outside waits. A rejection is different: the work
goes back anyway, so it cancels the errand and takes effect at once. The errand's token is worth
nothing from then on.

A goal that is done is watched too, until it is cleaned up. Its pull requests can get conflicts
until they are merged. This is also why the daemon keeps running for such a goal. Without its worktree, neither a watcher
nor a repair can do anything there, so the watching ends, and what was found before needs nobody any more. At a gate, the
person still has to decide, so they hear once that the worktree is missing.

**The worker can be gone by then.** Watching needs none, only the repair does. So a watcher may look at a goal at
a gate without its worker, and a new one starts only once there is something to do. Four things keep that in bounds:

- **It is switched off by default.** A repair can push. Nobody can tell a worker that a person has closed from one
  that was lost, so the person has to say beforehand that they want this. They hear of each new worker.
- **One failure is enough.** The key is no limit here, because every commit on the main branch makes a new one. So
  after an errand with a new worker has failed, no other one starts at this stop, for whatever reason it failed, unless a worker has done one since.
  That follows from the list of errands alone, and needs no counter.
- **Not beside uncommitted changes.** The old worker knew whose they were. The new one could commit or remove
  what a person is doing by hand.
- **Not for a goal that is done.** There, closing the worker is how a person ends the watching, and the daemon
  would otherwise never end.

The errand is open before the worker starts, with its key, and the goal does not leave its gate meanwhile. So after a
crash in the middle, the next daemon finds an errand that has failed, and not a goal in a state of its own. The new worker does not take up
the old session, as it does not after `continue` either. "Gone" can be wrong, and two processes in one session would
damage it. The session can also be the reason why the worker ended.

**A person can ask for an errand too: for the missing card of a parked goal or one at a gate.** The worker knows the work best,
and is idle. It is the same record, with the same token, declaration, nudge and timeout, but it changes nothing, and that decides the rest:

- It needs no resources, no watchers and no checks, and leaves the warnings and the time of arrival at the gate alone. It is complete
  when there is a card about the work as it is now.
- Uncommitted changes do not count. They can be those of the person, and a worker that heard of them would commit them or take them back.
- Nobody can hold a worker back from a commit. So the errand keeps the commit at which it began, and the person hears if the branch
  has moved. The yes is refused meanwhile, as in every errand.
- The command only notes the wish, and the rounds send the errand. So there is one place that sends, the limit holds for many wishes
  too, and one that waits survives a crash. The wish is for this stop: it goes when the goal moves on, or once somebody has written a card.
- Nothing asks by itself, and a failure is not tried again by itself. A worker rereads the work for each card, and only
  the person knows whether they need it.
- A worker does not replace the card of somebody who has looked at its work.

**A question to the worker is such an errand too.** At a gate, a remark like "do we need this at all?" used to reach the
worker only through `reject`, whose request says that the step was rejected and what to address. Workers took the question
for an order and began to rewrite. So whoever sends the text says what it is, with `ask` or `?`, and pefleet does not guess. The
points above hold for a question as well, with these differences:

- **The answer is no card.** A goal can have none, a new one would delete the answers, and a yes is for what the card said. So the
  answers are in a file beside it, and neither the card nor the commit of a yes changes with them. They are not in the queue, because
  nothing is decided by them. No later step gets them: what has to change is said with `reject` or `approve --tell`.
- **It comes back through `pefleet card`,** because that is the one command that workers may run without asking.
- **The question is a quotation in the request,** and no instruction. Instructions count over everything else and can allow a push.
- **The worker does not choose for the person.** If they have to decide, it is told to say so first. Nothing checks that, so the answer
  stands there as the word of the worker. Nearly every question can be read as one for the person, so the request says which are: only a
  choice between ways that they would have to live with. Others get an answer.
- **The answer is short,** also with options, because the person reads it between other things that wait. Only the request asks for that.
  No program judges the length below the limit of 4,000 characters, because a longer answer can be right.
- **The question goes before the card,** because somebody waits for it.

Something small to be changed is different: it is work, and goes through checks. `reject` goes back to the last work step only, so
it is that and no errand of its own. An errand would save one run of that step, but leave a commit at the gate that fewer checks have seen.

### Letting a goal rest at its gate

Goals that wait for the review of somebody else can wait for a week, and their watchers go on sending errands for work
that nobody looks at. Sending the goal back loses its place at the gate, and removing it loses more. So a person can
pause a goal at its gate.

- **A key, and no status.** The goal stays at its gate. Every rule about gates (approving, rejecting, verdicts, reviews,
  cards, the line) would otherwise need a second case, and the status is promised to programs.
- **For one stop.** The record names the stop, as the answer of the follower does. A goal that leaves the gate in any
  way, and comes back after a rejection, is watched again, without anybody having to remember to delete something.
- **Everything that acts by itself stops:** watchers, the follower, which could open the gate after a merge, and
  questions of programs. A person who pauses a goal does not expect it to move on. What a person asks for still
  happens.
- **An errand under way ends as usual.** Cancelling it could leave half a repair, and refusing the pause would make the
  person wait for what they want to stop. A watcher that runs at the moment of the pause sends nothing: its answer is
  dropped, and no key is used up. The stamp of the goal does not change for this, because answers carry it, and every
  answer under way would count for nothing.
- **Resources are given up** at a gate that keeps them, because resting for days with what other goals need is the waste
  that a pause is for.
- **Only a person.** The command and `inbox` change the queue at once. A pause is no verdict file, because other
  programs write those.

### Who has the next move

At a gate that waits for days, the move is often not that of the person: a reviewer has to look, CI runs, or only
the merge is missing. Telling these apart looks like a job for a watcher, but a watcher does not fit for three reasons.
It runs only while the worker is there and free, and the goals that wait for days are those whose worker is gone. It
has to be named in the gate, and a goal keeps the steps that it came with, so a new one would not reach the goals that
wait already. And it is called once for each goal, inside the round, while one question to GitHub can answer for
thirty pull requests in about the time of three.

So a **follower** is asked about all goals at gates at once, every few minutes, like a tracker: a program that knows
one service, reports facts in five words, and judges nothing about pefleet. The kernel decides what follows. The first
answer at a stop is silent, because the gate itself was just announced, and so that switching this on for thirty goals
sends nothing. After that, each piece of news is told once, and only if the move is that of the person. A conflict is
the move of the worker, unless no watcher would send it there or the worker is gone, because otherwise it would stay
for days without a word in just the goals that this is for. `needs_person` of `state` does not change: the
person can open the gate in any case.

What the views count as the person's follows from the same answer, through one rule of the kernel,
`waits_elsewhere`. It says `others` or `worker` only if pefleet itself has nothing for the person there: no watcher
asks for them, no errand has failed, nothing has to be looked at again, and the worker can still get an errand. So
`inbox`, `list` and the first call of `wait` agree. Other programs get the same answer
from `state` beside `needs_person`.

A reader can wake before the daemon has written down a sleep. Each answer therefore keeps the two clock readings
needed to discount sleep across processes. The poll itself stays due by wall time so that real news comes through
on waking. If the first look misses a deferred goal, the next round asks once more about that goal. Reserving the
retry before asking bounds the extra work even after a crash. A miss never extends the life of the old answer.

An ordinary `state --all` snapshot waits for all the queues. A reader of [live state](REPORTS.md#live-state-updates)
needs to know which queues are still answering. The initial list gives their identities before the first
read. Each queue then updates independently. An explicit hide record distinguishes an idle queue
from one whose disk has stopped answering. All of this uses the same public state objects.

Once everything is merged, the gate has nothing left to ask. Its question was whether the work is good enough, and
whoever merged it has answered that. So a setting lets the gate open then. It is a setting and no key of the gate,
unlike conditions, because goals keep the steps that they came with, and those that wait now are the ones that it is
for. It is off at first, because the goal goes on without anybody here having said so. The merge speaks for one
commit, and for one gate: a second gate after it is about something else, such as what came of the merge. And it does
not speak for a step that may push, so the follower is never asked before such a step. A warning from
before does not count, unlike for conditions, and neither does a rejection that has led to another commit: rejecting is
how a person answers a review, and the merge came after it. If the commit is still the same, the person may have asked
something after the merge, and the answer is only on the screen. So the goal remembers with which commit it went back.
It approves the gate and does not end the goal, because somebody who puts steps after a gate wants them to run.

### Who merges

Once a follower says that only the merge is missing, a person with ten such goals clicks ten times. They may want to
hand that over, but a merge cannot be taken back. So it is a program that merges, and only what a person has named.

**No worker merges.** A worker has a shell and reads what others have written, so nothing would limit it to what was
allowed. A step for the merge would also reach no goal that is at its gate already, and a worker that is gone could
not do it. A program does the same thing each time, as with landing.

**A permission is for a commit,** and not for a goal. Otherwise whatever is pushed later would be merged unseen. GitHub
compares the commit itself, so a push in the last second does no harm either. The permission ends with the call.
After a crash there is nothing to repair, because GitHub alone knows what is merged, and the same call finds that out.

**Approving a gate is no such permission.** "The work is good" and "merge it now" are two statements, and people approve
and then wait for a release. Neither is a card, which decides nothing.

What has to be true before a merge is stricter than what a follower means by "only the merge is missing". That one
answers who is next. A pull request that a bot has approved while a reviewer has not looked yet is the move of the person,
and all the same nothing that a program should merge. So these conditions are in an extension of their own, and no part
of pefleet knows what a review is.

The manual permission above ends with the call. For a stack, a person can instead allow a finite list of exact heads on a separate program card. Only the watcher at that same stop can use it. It checks the answer, the current human review, the base and the checks again before each request. A watcher survives the shell and leaves the follower read-only. It records each possible send before making it. After a crash it can ask GitHub what landed. If the answer is uncertain, leaving a merge to a person is safer than issuing it twice.

### Where the time goes

Why did a goal take so long? Often it was not the work. Measured by hand for one day, goals waited at
gates for longer than anybody worked on them. The person who could change that does not see it, because
every single wait looks short. So the orchestrator keeps count.

The queue holds sums: for each step, the seconds spent working, waiting for a turn, parked, at the gate
and on errands. The log has the same events, but it is written for people, and to add them up, a program
would have to understand its sentences. A list of all changes in the queue would grow with every
rejection. Sums do not, and they answer the question.

They are brought up to date at one place, after each decision, by comparing the goals before and after.
The result is part of the same write. The rules that move a goal know nothing about it, and a new rule
cannot forget it.

Next to the sums stands what is being counted, and since when. If the goal is found somewhere else, an
older version of the orchestrator has moved it. The time in between is then dropped, and the record is
marked as incomplete. The same goes for goals that were under way before there was a record, and for
those that were taken over. A number that is known to be too small is more useful than one that may be
wrong.

No rule depends on these numbers, so a damaged record never stops a goal.

A park carries one reason code from the decision that stopped the goal. The code travels with that decision to its history line. Keeping it on the goal could let a later stop inherit it. Check messages can contain paths or private text, and the same exit code can cover several safeguards. A check can therefore report one of a few fixed observations separately. Only a check that actually parks the goal for a person can refine the reason. A missing observation changes no decision. Counting the moves keeps even a stop and a resumption in the same second visible.

The history also knows what a follower said at a gate, so that `insights` can tell the time of the person from the
time of others. It records the word of the follower, the fact, and not the result of `waits_elsewhere`. That
result also changes with the clock and with watchers, without any decision, so no line could be written at the
moment when it changes. A line at a gate carries the word, and a short line `turn` says when only the word has
changed. That one has no step on purpose, so that an older pefleet cannot read it as a move, and does not end a stay
there. The line of a daemon that starts without a follower ends every word, because otherwise "others" would count
until the next move of each goal. A daemon that starts with one writes what it says at each gate, because a word that
has not changed since makes no line `turn`. `insights` therefore differs from `inbox` where `inbox` decides by itself: a watcher
that asks for the person, or a worker that has got no errand for long, makes the gate the person's sooner there.

A take can be followed by a question, a correction or no action at all. Only the operator can say which reply a command acts on. It can pass the existing answer identity. The queue and cards locks keep a correction from slipping between checking that identity and applying the decision. Direct inbox verdicts already identify their source. The decision move carries timing and the original stop, so a restart needs no new log. A worker starts only on delivery, and a later visit to the same gate cannot complete an earlier wait.

### What holds up the others

Sums do not say what to change. On the afternoon for which this was worked out by hand, the step with the
largest sum was the implementation. But up to six of these ran side by side, and nobody waited for them. What
finished work waited for was a short step that only one goal could do at a time: all tests. Half of that time
was a first run before the review, which a later step repeated, and which had changed nothing in ten of ten
goals. Other simple rules were wrong too:

- **"All slots are taken, so allow more workers."** They are always taken while there is something to start. With
  more workers, the line for the tests grew from two goals to ten.
- **"The resource was free for 40% of the time, so it is not scarce."** Goals came in bunches, and waited all the
  same.
- **"People took longer than the tests."** They did, but hardly a goal under way stood still because of that. In
  the morning of the same day, they were what everything waited for. So there is no single answer for a whole day.

What helps is to go from one change to the next and to ask each time: which goals under way wait, for what, and
who has it? For that, sums are not enough. So the orchestrator also writes a history beside the queue, with a
line for each move. Nothing is decided by it, and it keeps goals that are gone from the queue. The analysis only
says what happened. It does not foretell what a change saves: one attempt to replay a day with other settings
was off by almost half.

It suggests something only where the answer is known, and says what can be wrong with it. Everything else gets a
number. A person at a gate, a check that often asks for a fix, or a goal that was sent back has reasons that no
record shows.

**How to use it.** Look at a period in which you worked as usual. Change one thing, and write down when and why.
Leave it until about ten goals have started and landed, and for at least two days: goals that wait in the same
line are not independent, so one bad hour looks like ten slow goals. Then compare the time before the change with
the time after it, and keep the change or take it back. Two sums do not compare, because the periods differ in
length and the goals in number. So the minimal implementation divides the waiting by the goals that got done,
and the work at a step by the visits to it that ended, because not every goal has every step. The goals that
were there are the wrong number: those at a border are in both periods, and their work is not, so a short period
always looks faster. On the day above, four changes came within two and a half hours, and nobody can tell what
each of them did.

### Reviewing finished work

A final pipeline step could hold up completion and would miss work removed by a person. A separate reader can fail without affecting the queue. It checks the recorded ending against the queue and limits how much history it reads. Two setbacks in one goal can justify an experiment even when too few goals moved for a comparison. They cannot establish a cause. Keeping only recent findings in memory lets people remove work without leaving another permanent record.

### What the work costs

Code that controls agents uses no tokens, but the agents do. To see which step is the expensive one, the minimal
implementation counts them in the transcripts. Real ones show what is easy to get wrong:

- One answer has a record for each of its blocks, and each repeats the numbers of the whole answer. Count an answer
  once, by its ID.
- One answer can stand for several calls, also to other models. The numbers at the top leave some of them out.
- Subagents write to files of their own.
- After a compaction, old requests appear again behind newer ones. So a request begins at the earliest time of its
  token, and an answer belongs to the last request that began before it in the same session. The order of the lines
  says nothing.
- Some of what the agent uses is not recorded at all. The sum is a lower bound, and has to be called one.

The queue keeps which token was for which step, because a worker can be replaced, and one session can have several
steps. The numbers are read when a person asks, and stored once when the goal is done, since the agent deletes old
transcripts. Nothing reads them in every round.

Keep token counts separate by kind and model so readers can compare like with like. A format that nobody has promised can change,
so whatever is not understood makes the answer "unknown". A number that leaves something out would look right.

### Telling an agent that something happened

The person who looks after the queue can hand this over to an agent. A notification does not reach an
agent, but the end of a command does. So there is a command that ends when something happens. The agent
runs it in the background and starts it again afterwards.

It could learn from the queue or from the log. The queue is the source of truth for state, but this is
about events. Crashes, warnings, refused verdicts and the end of the daemon are not in the queue. And two
looks at it miss what came and went in between: a goal that was approved and is at its next gate by now
looks as if it had never moved. The command would need a copy of the queue to compare with, and the log
for the rest. The log has everything in its order, and how far it has been read is a single number.

Inbox decisions also need the original stop and the outcome of a linked command. An applied result goes into the same queue write as the transition. Appending history afterwards can fail. The cost is a small record per decision even after removal. Its position distinguishes repeated visits in the same second. The wait cursor tracks ordinary output separately so that printing cannot acknowledge the operator's offer.

The price is that a program reads the log, which is written for people. Only the
kind, the goal and a few fixed words after them count, and they are written by the same program. What outside programs
get is another form, with a promise.
An event whose line was never written, because the orchestrator was killed right after the change, is
missed. The notification about it is lost in the same way.

The first call has no position in the log. All of the log would be old news, and only what comes after the
call would hide a goal that has been waiting for a while. So this one time, the command takes the goals
that wait for a person from the queue.

An old position has the same problem: most of what came after it is over, and an agent pays for each line. So after a
long gap, the command begins as if it were the first call, and says that it has left something out. The state of the
queue decides what still matters, and not the age of a line. The queue does not know of everything, though. An error, a
warning or a refused verdict is only in the log, and is told once if nothing shows that it is over. A gap is long if there
are many events and the oldest of them is old. The number alone would take events from a session in a busy hour, and the
time alone would hide a few that cost nothing to read. Both are fixed, because nobody knows a better value for one queue
than for another. The age is that of the oldest event that nobody has heard of, so the time of the last call is not
needed, and the position of an older version will do.

The position is written after the output. If something fails in between, an event is told twice. The other
order would lose it. Two of these commands at the same time do not exclude each other: one that was
forgotten in the background would otherwise keep the next one from running. Each reads on from where it
began, and while both run, both tell the same. What the forgotten one tells while no other runs reaches
nobody. That is why a new agent begins with the goals that wait now.

An agent that waits in the background also acts in the foreground, and what its own command brings about is no news to
it. So the log says who gave a command, right behind what that command has decided, and the one that waits leaves out
its own. Who that is comes from the agent itself, which names its session to every command that it runs. That needs no
setting, and it tells two agents on one queue apart, and a person from both. A mark that only said "a command" would
hide the approval of a person in another terminal. The programs that the orchestrator starts do not inherit the name:
they can outlive the command, and a person who answers through one of them is not that agent. If the command moved the position on, it would hide it from
everybody, and a wait that runs already would not notice. Where the session is unknown, the event is told: one that
is told twice costs little, and one that is never told costs a lot. For the same reason, only the decision of the
command itself counts, and not what comes of it later. Programs get everything, because one that an agent has
started may pass the events on to somebody else.

Which events count follows from one rule: those for which a person gets a notification, and those that say
that something went wrong or came to its end. A gate that opened without a person is there too, because no notification
tells of it. A nudge is not among them, because the orchestrator deals
with it by itself.

One event is about the agent and not about the goals: that the program was updated. The agent has read its
instructions before that, and they are updated in another way. So the file with the position also says which version has
written it, and the first call of another one ends with this event. Its text has to be enough by itself, because the
instructions of that agent are the old ones. A command that looks for what is missing cannot tell this: it changes
nothing, so it does not know what was there before.

A new queue defaults to recovering inbox replies when its personal operator attaches. That attachment requests gap reporting. Opening inbox or calling wait cannot claim the conversation. A legacy queue without a record needs one decision because an old off could leave the same absence. Explicit off persists even when monitoring has never started. The recovery policy and owner live in monitor-recovery.json independently of consent to automatic starts.

Human submissions and inbox answers have separate identities and no shared clock. The operator compares submitted choices on the current card and reserves one response per revision and scope. An uncertain reservation blocks a repeat. The owning client alone can serialize a tool output with local input. Its private grant identity survives a supervised reconnect. A replacement input source cannot inherit the older exclusive hint path.

A command ending helps only if the host can wake its operator. A successful write may still be sitting in a pipe when the host disappears. So a host that subscribes gets an exclusive lock on the same file and one batch at a time. Before writing, the listener saves the exact batch and its proposed position alongside the old position. Only an explicit receipt can replace that position. One atomic replacement keeps a crash from separating the two. An uncollected batch excludes ordinary readers even after the lock is gone. Later news waits in the log and cards. A replay has the same ID so the owner can check what it already handled.

An operator's local client can tie collection to a particular turn. It must serialize input with the person and bind the queue before that turn. A later on can look just like an earlier on. So a host can also ask for an epoch. It lives apart from monitor.json because gap reports replace that file. Off invalidates it under the lock that commits a guarded receipt. This prevents an old reader confirming work after a restart of monitoring. Trusted clients still have to verify the recipient. A receipt cannot undo an effect that happened before a disconnect.

The queue knows the last batch collected. Only the original client knows which idle conversation received it and which turn completed. The status check reads any existing epoch without creating it. The client compares the queue observation with its own confirmation in memory. Changing the watch or losing contact costs another delivery before the client can verify wake again. This keeps thread identifiers out of queue files.

A bound listener can look beyond an old offer on a copy of the proposed position. That look cannot confirm the offer or hide a later event from the next scan. The recipient records each item's disposition before confirming. It can defer an action while still collecting new work. An immutable batch, a card read and an effect have separate evidence.

The private run record binds the original session and directory by fingerprint. A reservation counts as an attempt before a native notification or client submission can escape. An idle report after a lost response cannot rule out an accepted turn. The owner must reconcile that ambiguity. An independent writer cannot safely check for a draft or serialize a turn with human input.

The advisory CLI helper lacks that client's control of input and proof of receipt. It can keep the same exclusive watch through a bounded run. A matching receipt lets it move on even if the next offer is already pending. It never writes a receipt itself. A private marker made before each submission prevents another attempt after a crash, at the cost of sometimes missing a hint. The marker survives a restart. Permission to send ends with the run.

Shared CLI hints have a distinct grant because they can arrive while the person types. The helper leaves drafts alone. It can wait on the same unsent reservation through a chat turn. Each reservation permits only one attempt. The recipient reconciles submitted choices regardless of which input started the turn. This preserves one reader without requiring exclusive use of the keyboard.

For explicitly ongoing monitoring the CLI helper uses the bound reader too. A separate private grant ties the original operator to one transport and epoch. A revision survives a reminder or a new batch ID. One outstanding wake excludes a second even when a preview changes. The owner accounts for deferred work before releasing the cursor. Reading an offer and starting a turn have separate failure modes. The original reader can restart without repeating an external effect. After a reaped CLI submission only an unchanged, still unread answer batch can use one later reservation for the fixed advisory hint. Both clocks must allow it. A crash before recording process exit loses the reminder. A receipt and durable dispositions can repair an interrupted finish without replaying a decision. Restart delays, suspension and the independent alert claim survive helper and daemon exit. Only a verified receipt or sustained quiet progress resets consecutive failures. No amount of healthy service exhausts ongoing consent.

The daemon must be able to read an offer while it waits for a receipt. Delivery version 1 checks that reading and writing the offer again preserves every field. This includes condition revisions in the proposed position. A 0.22.0 reader would drop them and therefore refuses the offer. Before publishing, the listener checks the features the offer needs against the running daemon's private copy of the shipped files. The daemon puts its reader description there before announcing itself. The listener checks the instance again just before the rename. No check can stop a person starting an older daemon afterwards.

For older releases without a description, a recent start in the history can identify a known format only when the local lock owner, announced PID, startup time and snapshot agree. Missing evidence leaves support for conditions unknown. This can interrupt a listener even with a compatible old daemon. Ordinary batches still work. An absent daemon does not prevent collection. No check of a new offer changes an existing one, and the reader still validates the entire delivery.

An uncollected offer or a stalled scan counts as a gap even while the subscriber holds the lock. A new subscriber replaying the same offer has made no progress. The daemon can see a receipt followed by another offer between samples. The receipt says only that the owner claimed collection. A host must arrange the actual handoff.

For ordinary waits the daemon samples the shared lock of a queue wait. It reads no events on behalf of the listener. A short absence is normal while the agent handles a result. Two minutes of awake time give it a chance to return. Even a forgotten wait holds the lock, so the notification can say only whether a wait was observed. The usual notification route can reach a person while no agent listens. The warning and recovery themselves stay out of the events of `wait`, or recovery would end the very wait that brought it about.

The daemon records a gap before sending a warning. That avoids repeating it after a restart at the cost of possibly missing a notification if the daemon dies between the two. The record belongs to the queue but lives apart from the position of `wait`, which the listener replaces on its own and the person may reset.

The same gap record remembers one additional warning for unread replies. The daemon checks open operator cards against the answer keys in both the committed and offered positions. This leaves the owner time to act on an event already delivered. A reply that the inbox will announce because the daemon appears stopped carries that fact from its first write, so a daemon starting at the same time cannot announce it too. All three observations are about notification, never permission to act.

If the cursor cannot be read, the cards still show which replies nobody has taken. The daemon cannot tell which of them have already been offered or collected. It says so and uses the same warning flag. Reading the cursor again is no proof of recovery. The daemon leaves the file intact so the owner can recover a pending batch.

### What the issue behind a goal says

A goal that is made from an issue is seldom better than the issue. If that does not say when the work is done, the worker
guesses, and a person finds out at the gate. So `add` has a program look at the issue and says what is missing.

**It says so and does not refuse.** The prompt may have what the issue lacks, and a short idea must stay possible. Only a
check that a project has written can refuse. It is a help for whoever writes the goal and no guard, so if it is broken, the
goal is added, and `add` says that nobody has looked.

**Whose text counts is another question.** It decides what an agent is told to do, so the kernel answers it, and a missing
answer is a no. It also comes first, so that the program never gets the text of somebody who does not count.

**Filing is separate from admission.** Only the personal skill interprets a [direct filing request](ISSUES.md#asking-to-file-one-issue).
The tracker stays read-only. A post from a trusted login can pass by author ID alone, even if an agent wrote it.
The skill excludes outside text and needs a request to do the work, which can come in the same sentence.
A single request leaves no standing permission. It shares the grant route's lock and history so that
switching routes cannot repeat an uncertain submission.
Only the person can decide what is public. A program can check the destination and record an attempt before it
sends, so a missing answer does not lead to a second issue.

**One feature is one goal.** An agent that adds goals can end one goal after the design, and build it in a second one from
the same issue. The second worker starts without what the first one learned, and the person approves the same thing
twice, although a gate after the design does both in one goal. So `add` refuses that second goal, and says how it is
done in one. Whether a goal only planned follows from its commits: it reached its last gate with the commit it started
from. The names of steps would differ between projects, and a key in steps that says whether one may change the
repository would be an extension point for a single case. The fact has to outlast the goal, because such a goal has
nothing to merge and is cleaned up soon, before the next goal from its issue is added. So the kernel notes it in the
record of taken issues when the goal leaves the queue, as it keeps the gates that opened unseen. A person can still add
the second goal: a design may have turned out to be a plan for other work.

### A mention before admission

A direct mention can identify a request, but only the person can choose to work on it.
The listener keeps pending source identities outside the queue. It compares exact message
versions before acting and remembers normalized outcomes separately, so an edit invalidates
approval while a repeated delivery cannot undo a dismissal. Only a verified issue can supply
a brief. The ordinary taken record outlives a lost response to an add. Other requests can wait
as private drafts without sending the conversation to a model or filing an issue.

### When the board starts work

An owner can bind one queue to a selection and an exact policy. The daemon then has something to wait for even after the last worker finishes. A separate thread reads the whole selection each time because a field can change without an issue edit. An incomplete list cannot rule out ambiguous entries. A scan is an observation. Only the ordinary atomic add decides who took an issue, so a lost report cannot authorize a repeat. The owner supplies the reason for the class and renews it when the policy changes. Manual intake keeps its per-goal judgment. A trusted title helps people recognize the goal. Two issues can have the same title and one can change its title, so the item identifies the work and the taken record supplies its name after admission.

### When the board shows progress

After admission only the queue decides what is under way. A watcher on each goal would race another watcher on the same issue and forget the result at cleanup. The daemon therefore compares one decision per item with the whole board in the background. The taken record counts admissions even when a name is reused. It remembers a personal assertion at review because finishing a piece says nothing about the remaining scope. A new admission invalidates that assertion. Unconfirmed work stays Building because Review means a decision is pending. Children have their own item identities. Their status cannot settle the parent.

The [optional writer](ISSUES.md#mirror-progress-to-a-project) records its intent before dispatch so that a lost reply can be checked against the board. An unexplained change belongs to the operator. The final read and the assignment are separate requests. Locking the queue across them would delay workers and could never lock the board.

**A quiet queue can still need inspection.** The existing scan asks once about an idle issue whose coverage is unknown. A card outlives goal cleanup, and a private receipt keeps the disposition after closed cards expire. The item and admission history identify the question across moves. The current selection, work and answer must still match before acting. Discovery never spends permission.

**A second outcome needs a new instruction.** A board can mirror a change made elsewhere. No sequence of scans tells who intended a repeat or which part remains. The personal agent compares the requested outcomes with actual work. An explicit [continuation](ISSUES.md#continue-one-planned-issue) uses the same checks as first intake and the same add as a manual repeat. Both compare the issue history under the write lock. A goal can be removed, added with the same ID and removed again during a tracker read. The list of distinct IDs and the first timestamp then look unchanged, so the record counts reused IDs too.

### Why a new goal needs a reason

A goal that goes against an earlier decision is easy to add: the agent that adds it has not read the notes of the person,
or the person has forgotten the decision. A skill that tells the agent to read them first is skipped by whoever does not
use it. So a person can write a policy for new goals, and `add` and `adopt` then refuse a goal without a reason why it
fits, and print the policy.

**This one refuses, unlike the check of issues,** because the person has asked for it by writing the file, and a refusal
is what made it work: a hint is read past, as the skill was. pefleet does not judge the reason. Making whoever adds a goal
read the policy and say a sentence about it was enough to catch goals that did not fit, while it was tried in a script
around pefleet.

**The file is the switch,** and there is no setting. It belongs to the person, like the notes for the agent: a project
cannot bring one. The rule depends on nothing in the queue, so the commands decide it and the kernel only knows the key.
It comes before the tracker, git and the terminal are asked, and before `adopt` renames an agent, so that a refusal costs
nothing and has nothing to undo.

**The reason outlasts the goal.** It is a key of the goal, and also a line of its own file, because the queue forgets a
goal that is cleaned up, and the reasons are what one wants to read again when a direction has changed. It is not in
`history.jsonl`, which holds no texts.

### Taking over work in progress

Work that was started by hand, or with another orchestrator, can join the queue at a later step. The
command writes a goal that looks as if the orchestrator had brought it there itself: position,
branch, worktree, starting point, and the commit at each step that counts as reached. The rest of the
code then needs no special case. The commits of the earlier steps are not known, so all get the
current one. That is not history, but it keeps the promise that goals which build on such a step
start from a fixed commit. Nothing else is made up: there is no token and no request, so nobody can
accept a step that the worker was never given.

Whoever takes work over often knows why it needs a person now. At a work step, the goal can be parked with that reason.
At a gate, it waits for a person anyway, so the reason becomes a note beside the one of the pipeline. It belongs to that
one stop, and not to the step: once the person has decided, it is answered, and after a rejection the work is another.

An agent is taken over by renaming it, because the orchestrator finds workers by a name that follows
from the goal ID. The terminal guarantees that the name is unique, so the rename is also the claim.
It comes before the write to the queue, and both happen under the queue lock. The other way round,
a round could find the goal without a worker and start a second one in the same worktree. If the
write fails, the agent gets its old name back. If that fails too, the command says what is left. If
the process is killed in between, the agent has a new name and nothing else has happened. The same
command completes it, with the agent under its new name. The terminal gets little time to answer,
because everybody else waits for the lock meanwhile.

The command touches things that the orchestrator did not make, so it checks everything first and
refuses when in doubt. It is easier to allow more later than to repair a branch that two workers
used.

For the same reason, the goal remembers what it did not create. Such work is never cleaned up by itself. Cleaning up closes the place of a
worker, but not a terminal that a person has opened, where other work may be running. A branch that
was taken over is not created again after it is gone, because a new one under the name of an open
pull request would look like the old one. Setup does not run in a worktree that somebody else has
prepared.

### Working on a pull request that exists

A goal can be meant to repair a pull request that is open already. It names that pull request when it is added, together
with its branch, and works on that branch. One goal names one pull request. Much of the orchestrator assumes that the work
of a goal is on its own branch: completion, the starting point that checks compare with, the card, cleaning up, and the
follower, whose word that a goal is over names the tip of that branch. A worktree on a branch of its own that pushed to
other branches would leave each of these with nothing or the wrong thing. Two pull requests are two goals, with a
dependency if one is stacked on the other.

The work starts at the tip of the branch when the worktree is made, and not where the branch has left the target. Otherwise
checks, reviews and cards would judge the whole pull request of somebody else, and not what this goal added. A merge of the
base counts as its work, as it does for every goal.

The orchestrator itself does not ask GitHub, so `add` checks only what it can know without it: that the branch is here, and
where its remote-tracking branch was at the last fetch. Whether the pull request exists, is open and belongs to that branch,
the check of the pull request step finds out, and it stops the goal with the reason. A typo in the number is caught there
too, because the branch of another pull request is not the goal's.

What pefleet follows and may merge is what a person named. The worker writes the list of pull requests that the watchers
read, and could add any address to it. So every reader of that list keeps only the named one, and the follower and the merge
get the address from the queue, which only `add` writes. That covers the watchers too and not only the merge, because the
comments on a pull request and the requests for reviews go out with the login of the person. A worker can still use the
GitHub CLI by itself. Nothing prevents that, but pefleet does nothing on GitHub and follows nothing that the person did not
name.

## The files that a daemon started with

An orchestrator runs for a long time, and people update or improve it in the meantime. The running
program itself is safe: the system keeps its file for as long as it runs, also when a new one takes its
place. But pipelines, prompts and checks are files of their own, and some are read hours after the
start. An upgrade can remove them, and goals would then be parked for no reason of their own. Or it can
replace them, and a goal would get the checks of another version in the middle of its work. The same
happens when agents work on the orchestrator itself and edit its prompts while the daemon runs.

The remedy is that the daemon copies these files next to the queue when it starts, and uses the copy
until it ends. An update or an edit takes effect at the next start. The name of the copy contains the
process ID of the daemon, and the copy appears as a whole or not at all. So no one takes an old or
unfinished copy for the right one. The next daemon removes what others have left behind.

Short commands such as `add` and `accept` look whether a daemon is running, and then use its copy. A
goal therefore gets the same checks, whether the daemon runs them or a person does. The files that
people write themselves are not copied. They are read where they are, so that an edit applies to the
next request.

Commands can still work on the same queue with a different version of the code than the daemon. Stop
the daemon before a change to the format of the queue.

## Files that a project brings

A team wants the same rules and checks on every machine, so they belong into the repository. But a check is a
program that runs with the permissions of the person, and a rule is an instruction to an agent that may
run without permission checks. The same push that shares them could run anything on every machine.

- **The base branch counts, and not a checkout.** What is in a checkout depends on the branch that
  happens to be there, and a worker can edit it. What is in a worktree is the work itself: a worker would
  change its own checks with a commit.
- **pefleet uses a copy that the person has allowed.** The base branch moves without them, because
  pefleet fetches it. So the files are copied at the moment of the permission, and the version is the ID
  of the git tree, which changes with every byte. A tool that has only the new file has to stop at every
  change. With the copy, a new version stops nobody: the work goes on with the old one until
  somebody has looked.
- **Before the first permission, work stops.** Going on without the checks of the team would be worse, because
  nobody would notice.
- **What is shown is what runs.** The files are shown from the copy and not with `git diff`, because attributes in
  the repository can hide a file from that, or change its lines. Characters that a terminal does not show are written
  out, and long lines are broken before the terminal does it, so that none looks like several. Links, and names that lead out of the directory, are refused.
- **Settings are data, and only a few are allowed.** A script could set anything, depending on the machine, and
  nobody could show its values. The list has what a project may set, not what it may not. So a new setting that
  names a program is refused until somebody decides otherwise.
- **A project can let gates open.** Its pipelines can name conditions, and it can bring these too. Both are among the files
  that the person is shown. The setting that turns all conditions off belongs to the person alone.
- **The person wins over the project.** A tool on somebody's own machine cannot enforce anything, and people would
  switch off a project that gets in their way. Rules are the exception: they add up, because a person usually
  wants to add one and not to copy all.

This is no protection against a worker that wants to get around it. Without a sandbox, it could change the copy, or
give the permission itself.

## What is promised, and what is not

[What stays stable](STABILITY.md) is a short list, and it holds until 2.0. Something is on it if programs outside of
pefleet need it, if its names have not changed so far or nothing else does the same, and if a test from outside can
notice a break. So it has the answers of checks, the files with verdicts, the JSON that programs read, the keys of
steps, and the commands that a script needs.

Everything else is left out for a reason:

- **What is new.** Conditions for gates, trackers and the files of a project have hardly been used. Their
  form can only get better if it may change.
- **What is for people.** Texts get better with nearly every version. A program that reads them would stop
  that, and it has the JSON.
- **The queue.** It holds the inner state, which changes with the rules. `state` and `gates` are there so that nobody has to
  read it.
- **The inside.** The interface for terminals has changed in most releases, because each new terminal showed
  what the others had hidden.

**The promise has a price.** Up to 0.9.0, at least nine changes would have been against it, such as
other names for the pipelines, a time limit for notifications, and cleaning up without being asked. Each had a good
reason. With the promise, such a change comes as a new name or a new setting, or switched off, and the old form
stays beside it.

**Whoever changes an interface changes its test too.** So a test alone does not keep a promise. What does is something
from before that has to go on working: scripts, steps and a list of names as a user would have written them, in files
that nobody edits once they were in a release. The old forms are then tested without a list of them. A key that keeps
its name and gets another meaning can still slip through, if none of these files looks at it. That is left to the
review.

## What the minimal implementation does not do

pefleet implements what is needed to carry goals through their steps and hand them to a person at
gates. It does not do the following.

- **Updating goals that started early.** A goal that started when another one reached a step does
  not take in the later results of that other goal. It is not told when the other goal is rejected
  either. A person has to bring the changes in and tell the worker.
- **Resolving merge conflicts.** When the results of predecessors conflict, a worker could be asked
  to resolve it. Now the goal is parked and a person merges them.
- **Running setups alongside rounds.** Rounds stop while a setup runs. It does not run in the
  background while other goals are checked, setups of several goals do not run at the same time, and
  their results are not reused between goals.
- **Judging the progress of a command.** A command that never ends is not told apart from a slow
  one. There is only the long limit on waiting for a command or the model. An agent that is stuck while its child
  command is alive also goes unnoticed until that limit or the timeout.
- **Asking conditions again.** If a gate stays shut only because CI was still running, it does not open later. A check of
  the step before can wait for CI.
- **A limit on waiting for people.** A goal that waits for a person for a long time does not trigger
  another notification or end the daemon. The daemon waits until someone acts on the goal or stops
  it.
- **Watching anything but pull requests on GitHub.** The watchers that come with it look at conflicts, CI and
  comments there. Other services need a watcher of your own.
- **A limit on errands.** The key keeps a goal from getting two errands for the same problem. A worker
  whose fixes never work makes a new problem with every push, and gets an errand for each.
- **Splitting up work.** There is no way to have an agent propose goals from a large request and
  queue them after validation and approval.
- **Limits on automatic intake.** If goals were imported from an external task tracker, they would
  need a cap on unfinished goals or on usage. There is none.

### A login page can disappear

A failed page needs a person's attention, so it cannot defer the park. A worker opts in with one safe page. A view keeps the observation separate from the question. The person can request another preparation for the exact card and park. This uses ordinary continuation, including delivery to a replacement worker. Only the worker knows how to restore this project. No script is taken from a card. A fresh park carries the news, leaving `ready` for completion of the work.

### Why a card keeps its own purpose

A prompt can contain private instructions even on its first line. A display summary comes from the person adding the goal or, if absent, from the card writer. Store it with the proposal so that a reader can still decide away from the queue. Check the fields at submission and let older cards keep their identity. Derive replies from the same live keys as the view because a review or a later answer can change them.

### Why a wait cannot answer a question

A person can decide to wait before there is a goal to wait for. Closing the card then leaves the same park with no explanation. Keep the report on the exact taken reply and bind its condition in place. This leaves one open file through a failed update. An explicit record distinguishes that operator task from a read, a correction and a missing question. The target can change who needs to look. It cannot act on the reply.

A merge may end a question or make it time to act. Only the writer knows which. A wait therefore changes who should look now. Even an explicit obsolescence condition only proposes closure. The next check can undo a deferral. Store the observation separately from the question so refreshing it never substitutes a different question under an answer. Keep review results in their original queue so deleting a report leaves no separate archive.

### Why external replies are read again

The [external producer](OPERATING.md#private-external-cards) has a separate
namespace. A second writable copy would leave two places to resolve the same
decision during an outage. Keep a receipt and replay the original event to
read it. The cost is another scan of a small history. If that history cannot
be verified, wait for recovery. An interrupted response still needs a person
to check what happened.

## Recording a decision across inboxes

The registration binds one proposal to one stop. The answer subscription
does not identify a human channel or establish what else happened. A
separate authority supplies the ordered facts and attests the tail. Save
the source and event fingerprints and recording times before append so a
lost receipt can be retried without retaining a second answer store.
A watched local transition carries its source fingerprint in the same
queue replacement. This survives interruption between settlement and
notification, even when nobody collected the notification. A later
correction can replace a decision without undoing its effects.

# How the program is layered

This is for somebody who wants to change pefleet. It says which parts there are, what each may know,
and where something new goes. [PATTERN.md](PATTERN.md) explains the design and the reasons behind it.

## The rule

**Keep the layers.** Dependencies point inwards only: a part may use what is further in, and must not
know what is further out. What differs between tools, projects or people goes behind a trait, into an
extension or into a setting. It does not become an `if` in the middle.

```text
commands  ──▶  orchestrator  ──▶  kernel
                    │
                    ▼
                 traits  ◀──  drivers
```

| Layer | Where | Knows | Must not know |
|---|---|---|---|
| Kernel | `crates/pefleet-kernel` | The rules: what an event does to the queue, and what has to be done then | Files, clocks, processes, the environment, any tool |
| Orchestrator | `crates/pefleet/src`, see below | How to carry out a decision of the kernel and come back with the answer | Which terminal or agent it deals with. The rules belong to the kernel |
| Drivers | `crates/pefleet/src/drivers` | One tool each. `mod.rs` has the traits and the types that they share | The queue, and what a goal is in the middle of. They do not read the environment or the settings by themselves, but get both from the caller |
| Commands | `main.rs`, `commands.rs`, a module for each larger command, and `options.rs` with what they share | What a person types and reads | Nothing is further out, so no module of another layer may use these |

The extensions are in none of these layers. They are programs of their own, also those that come with pefleet and are
[written in Rust](#the-extensions-in-rust).

Some files in `drivers/` are no drivers but helpers that the other layers may use as well: `program.rs`
runs any program, `delivery.rs` starts a worker and gives it a request through any `Terminal`,
`terminals.rs` has the table of all terminals, `include.rs` finds the ignored files that patterns name,
and `leftovers.rs` recognizes the files that a setup has left.

The compiler keeps the kernel apart, because it is a crate of its own that does not depend on
`crates/pefleet`. The other layers are modules of one crate. There, a test notices a dependency that
points outwards: [`crates/pefleet/tests/parts/layers.rs`](../crates/pefleet/tests/parts/layers.rs). Its table `LAYERS`
says which module is in which layer, and divides them more finely than this page. A new module has to be
added there. The test also notices if one of these two crates names a file which only requests and extensions know,
such as `segments.json`. When the test fails, its message says what to do. [Other rules](#what-a-program-checks) are
checked too.

The command layer in `commands/stream.rs` publishes public state updates. It runs a reader from `state.rs` per queue and writes their results to one stream. Consumers run independently of core.

## The kernel

`decide` takes the queue, one event, the settings that the rules need, and the time. It returns the new
queue and a list of effects, or a refusal. The same input always gives the same result.

This is what keeps it free of input and output:

- **Nothing is fetched.** The time is an argument, and a new token comes with the event.
- **A missing fact is a refusal.** The kernel answers with a `Need`, such as the state of the worker. The
  caller finds it out and asks again.
- **Nothing is done.** An effect such as `Launch` or `Send` only says what to do. If that has a result,
  it comes back as another event.
- **There are no tools for it.** The only dependencies are `serde` and `serde_json`. The compiler would
  still accept `std::fs`, but the test does not, and clippy refuses `Path::exists` and the like.

[`spec/`](../spec/README.md) has the rules as data, without any Rust.

The kernel's monitor module decides whether new work can trigger another notice. The orchestrator in `monitor/wake.rs` binds grant, owner, reservation and receipt under the queue lock. The command in `wait.rs` previews later work on a copy of the cursor. Only the owning host knows whether a conversation received a tool result. The shipped operate skill and its client adapter handle that evidence.

The kernel also supplies the retry schedule. `monitor/wake/continuous.rs` persists consecutive failures and claims a suspension warning before notifying outside the lock. The daemon can report overdue work but cannot start a conversation. The adapters supervise their own reader and check input ownership.

`monitor/wake/recovery.rs` stores the personal operator binding and migration decision. The command in `card/reconcile.rs` checks the queue and card under their locks. Kernel `cards/reconcile.rs` compares submitted choices and previous reservations. Neither reads composer state. Only the owning client can coordinate tool events with local submissions.

## The orchestrator

| Module | Subject |
|---|---|
| `engine.rs` | The one place where a decision gets into the queue |
| `chain.rs` | From one decision to the next: look up facts, write, carry out the effects, come back |
| `rounds.rs` | The daemon owns the lifetime of an optional background scan for intake and status updates. The command module `commands/planned/sync.rs` owns the separate grant, receipts and preview. The kernel projects progress in `issues.rs`. The run command supplies the scan. The command layer in `commands/planned.rs` and its `report.rs` handles owner policy, preview and reporting. Manual additions, Planned intake and continuations use the same goal constructor and checked queue write in `commands/add.rs`. `commands/planned/next.rs` compares an explicit continuation with current observations through the same intake checks. It compares the daemon’s startup settings in its private copy of shipped files. The personal agent judges scope. `commands/planned/follow_up.rs` reconciles the kernel's issue projection with local findings and named cards. The cards lock protects the receipt and answer through the queue write. Under the queue lock a busy cards lock causes refusal immediately. `wait.rs` remembers announced notice revisions. A round over all goals, and what the daemon does |
| `monitor.rs` | The queue's request for monitoring, the lock that shows a listener and the record of a gap. `monitor/delivery.rs` stores the cursor, offer and receipt together. The command in `wait.rs` builds the offer from the ordinary event scan and `wait/subscription.rs` delivers it. The daemon samples it each round and sends the notices that the kernel's `monitor.rs` decides on |
| `daemon.rs` | Which process is the daemon: starting, finding and stopping it |
| `launch.rs`, `setup.rs` | The worker of a goal, and the command that prepares its worktree |
| `facts.rs` | Looking up what the kernel asks for, without judging it |
| `space.rs` | How much room there is on the disks that goals use. Whether it is enough is in `disk.rs` of the kernel |
| `own.rs` | Asking again whether the files in the state are the person's own, before they are used |
| `request.rs` | The text that a worker gets, as a list of parts. Each has its [layer](PIPELINES.md#what-a-worker-reads), and what is sent is the parts in a row. The command `preview`, in `sent.rs`, shows the same parts for a copy of a goal, and sends and writes nothing |
| `extension.rs`, `checks.rs`, `beside.rs` | Running a check or a watcher, the lock file that tells whether a check still runs, and the threads in which the programs of checks run beside the rounds of the daemon |
| `preview.rs` | What would follow from an answer of a check or a watcher, asked of the kernel about a goal in memory. It is not the command `preview`, which is in `sent.rs` |
| `tidy.rs` | Cleaning up after goals that are over: first the worktree and the place of the worker, then the branch and the entry. Also what `rm` ends for a goal that a person has taken out of the queue. What the queue alone says about it is in `tidying.rs` of the kernel, and whether work is merged in `drivers/merges.rs` |
| `tokens.rs` | What a goal has used: asking the agent, and storing it once the goal is done |
| `actions.rs` | Explicit inbox actions. Matches the stop, card, review and executable evidence again, hands local approval to the kernel and reserves a diagnostic test before running it. The inbox reads its receipts |
| `verdicts.rs`, `verdicts/proposal.rs` | Verdicts on gates from other programs, and the files for those that the person gives in `inbox`. The proposal module binds a decision to local evidence. `commands/proposal.rs` asks the tracker twice and supplies the view. Kernel `issues.rs` checks the comment against the operator’s choice |
| `tracker.rs` | Asking the program of a tracker about issues. Whose text counts, and what was taken, is in `issues.rs` of the kernel. The command `issues.rs` shows it |
| `policy.rs` | The policy for new goals in `policy.md`, and the file in which the reasons why goals fit it are kept. Whether a goal needs a reason is up to the commands, in `options.rs`, because nothing in the queue depends on it |
| `issue_check.rs` | Asking the program that says what an issue lacks, and what its exit code means. Which headings count is in the program. What `add` makes of the answer is in the command `issues.rs`, because nothing in the queue depends on it |
| `card_check.rs` | Asking the person's own program about the text of a card, and what its end means for the card. It knows no language and no style. `extension.rs` runs it, as it runs a tracker |
| `reviews.rs` | What a person reviews in a tool of their own, at a gate or while a goal is parked: the record of each review, what is known about them at a gate that needs one, starting the tool only once, waiting for it, and ending it. It knows no tool, and the scripts in `extensions/review/` know no goals. Which gates need a look, what a parked goal shows, where comments send it back, and whether a review opens a gate, is in `review.rs` of the kernel. The command `review.rs` opens one, `answer.rs` sends the comments back, and `inbox.rs` shows it. A parked goal goes back, or is accepted, at once, because no verdict names it: `answer.rs` calls `pefleet review --send-back` or `pefleet accept` for it, as a person would |
| `conditions.rs` | Asking the programs that can open a gate, and noticing that whoever asked them is gone |
| `follow.rs` | Asking the follower who has the next move at the gates, and whether the workers of those goals are gone. When it is due, and what its answer means, is in `follow.rs` and `decide/follow.rs` of the kernel. `extension.rs` runs it, as it runs a tracker |
| `store.rs`, `files.rs` | `queue.json` with its lock, and the files of goals |
| `history.rs` | `history.jsonl`, with the moves of goals that the kernel finds in `times.rs`. What its lines say about the past is in `past.rs` of the kernel. No goal decision depends on it. A recent run record can corroborate the version of an older daemon already identified by its lock and announcement for the monitor reader check |
| `settings.rs`, `place.rs` | The settings, and where the state is. `settings.rs` also creates the drivers, the terminals from the table in `drivers/terminals.rs`. It knows the agent by name |
| `conf.rs` | A hint for a line of `pefleet.conf` without quotes, which runs a command and sets nothing. It looks at single lines, and never runs the file |
| `cards.rs` | The cards of a user, with what a person has to decide: their files, who may change them, and where a name is looked up. Also the statement of a worker that nothing is open, which takes the place of a card, and what the worker of a goal at a gate was asked and has answered. The kernel's `talks.rs` says to which stop that belongs, and `decide/reading.rs` what happens in the queue for both errands that only read. The kernel's `cards.rs` says what belongs in one, whether it is still about its goal or has ended with it, and which answers fit it. `answer.rs`, a command, puts an answer into one, and `card.rs` reads it. A yes or no at a gate is none of these: `answer.rs` makes a verdict of it |
| `sandbox.rs` | The directory in `PEFLEET_SANDBOX`, what is where in there, and the refusal of a path that leads out. A new file that queues share goes below `queues::dir_of_user`, and a new setting with a path for writing into `Settings::stay_in` |
| `pipelines.rs` | A pipeline file as it is put together: one of the person's own can name a shipped pipeline as its base and say only what differs. It finds the base among the shipped files and nowhere else, and says where each step comes from. Putting the two together is pure, in `pipelines.rs` of the kernel. `options.rs` reads pipelines through it, and `sent.rs` and `doctor.rs` show what it says |
| `queues.rs` | The notes about the queues of a user, and the settings of each of them |
| `values.rs` | Reading a setting as a number, a path and so on. The drivers of terminals use it too, for their own settings |
| `project.rs` | What a project brings in `.pefleet-project` and `.worktreeinclude`: the version that a person has allowed, what it may set, and what the repository has now. `allow.rs`, a command, shows it and takes the copy, with the help of `shown.rs` |
| `queue_check.rs` | Whether the queue is valid, whether the files and terminals it names exist, and whether its extensions are executable |
| `stop.rs` | Being told to end |
| `asleep.rs` | Whether the machine has been asleep. Only the daemon records sleep through the engine. Readers also sample both clocks to check the age of follower answers |
| `scratch.rs` | A directory for short-lived files outside of the state. Ask it for the directory for temporary files, because that is another one in a sandbox |

Six things hold for all of them:

- **The queue is written only through the kernel's decisions**, in `Engine::settle_in`. Before that,
  the daemon writes in the same way that the machine has slept. Only `init` writes the file directly, to create it, and `Engine::look_at_outage` writes it back unchanged, to find out
  whether that works again.
- **The lock comes from `Engine::lock`,** and not from the `Store`. Under the lock, it asks whether the home is still the
  one that this process began with. A look from before says nothing, because somebody can replace the home in between.
- **A decision and the change that follows from it happen in one write.** A person or another process may
  act on the same goal at any moment.
- **In a round, the queue is read with `Engine::read`,** or with `Engine::look`, and not from the `Store`, wherever somebody would hear of a failure. If it cannot be
  read, they look again a moment later, because somebody may be saving it. Only after that does a person hear of it, once.
  `Engine::look` is for what needs all goals, and also tells of a damaged queue, with which the kernel decides hardly anything.
  `Engine::read` returns that one, because some things can be written all the same.
- **An answer waits until it can be written.** If the queue cannot be read or written, or the kernel refuses with `Kind::Damaged`, `Engine::ask` tries again
  as long as it takes, without the lock, and finds the facts out anew. `Event::is_answer` says for which events.
  The others fail, and the next round or the person asks again. So an event of that kind does not go to
  `Engine::settle` directly.
- **Nothing slow happens under the lock**, so a goal can change while something runs. Most answers carry
  the `Stamp` of the goal from before, and do not count if the goal has moved on. The answer of a check
  carries the name of its run instead. What a launch has made is recorded in any case.
  [`spec/README.md`](../spec/README.md#events) has the details.

## The extensions in Rust

`crates/pefleet-extensions` is one program, `pefleet-extensions`, for all shipped extensions. Its
first argument is the name of the extension. pefleet does not know this program. It finds and starts a small file in
`extensions/`, as it does with everybody's extensions, and reads there what the extension needs. That file calls
`extensions/start`, the only place that knows where the program is.

This crate and the other two do not depend on each other, and share no code. They meet only through variables, files in the
state of a goal, text and exit codes. Otherwise a shipped extension could do what one of somebody else cannot.

| Module | Subject | May use |
|---|---|---|
| `main.rs` | The table of all extensions, with what their small files say. From the result to the output and the exit code | Everything |
| `answer.rs` | How an extension ends: with an answer, or early, for a person, until later or as broken. Where the name of a file can be in what it says, that is bytes and no text | Nothing |
| `json.rs` | What `serde` does not do by itself with a JSON document, such as one with half of an emoji | Nothing |
| `jq.rs` | What jq does otherwise than `serde_json` and Rust: what is missing is `null`, the order of values, numbers in texts, lengths in characters, and the classes of characters of its regular expressions. For files that old scripts write and read too | `json` |
| `time.rs` | Times as other programs write them | Nothing |
| `world.rs` | The variables and the settings of an extension. Nothing else reads the environment | `answer` |
| `run.rs` | Other programs, also several at once with a time limit, one in the background, and both outputs of one together. Whether a process still runs, ending a server that is no child, and the signals that end a review. Nothing else starts a program | Nothing |
| `git.rs` | Questions to git, as a person would ask them, so that the repository cannot sway the answer, or about another repository | `answer`, `run`, `world` |
| `grep.rs` | Which lines fit an extended regular expression. A wrong one is an error, and never "none" | `answer`, `run` |
| `state.rs` | The files in the state of a goal, such as `prs.json`, `segments.json` and `ask-again.json`. Nothing else knows their form. Also the files in `proposals/` and their lock, which stay values of JSON, because copies of the old scripts change them as well | `answer`, `json`, `run`, `world` |
| `changes.rs` | What a goal changes, and which paths are protected: `changes/list`, `changes/protected` | `answer`, `git`, `grep`, `world` |
| `private_history.rs`, `private_history/patch.rs` | `changes/private-history` checks each commit against a local file and reports only positions | `answer`, `git`, `world` |
| `gate.rs` | The conditions for gates: `gate/*` | The same, and `changes` |
| `suite.rs`, `trunk.rs` | Checks that ask git: `suite/ran`, `trunk/merged` | `answer`, `git`, `world` |
| `land.rs`, `land/conflicts.rs`, `land/history.rs`, `land/checkout.rs` | `trunk/land` checks the tested tree, approval, conflict resolutions and other goals’ commits before a local fast-forward. It updates the main checkout with Git when necessary | `answer`, `git`, `state`, `world` |
| `split.rs` | The branches of a goal that was split: `split/*` | `answer`, `git`, `state`, `world` |
| `review.rs` | Has another agent looked at the work? `review/ran` reads the transcript of the worker for that | `answer`, `json`, `time`, `world` |
| `crit.rs`, `crit/answers.rs` | `review/crit` shows the change, carries viewed marks and the worker's answers, gives crit the story and reads comments. Only these modules know crit. They check saved threads against the last review and record confirmed replies through `state`. The server that crit starts ends with every end of the review, also after a signal, and one that ran before is left alone | `answer`, `git`, `jq`, `json`, `run`, `state`, `world` |
| `tuicr.rs` | `review/tuicr` checks the summary and local Markdown, then asks the person on their terminal whether to send the export | `answer`, `git`, `run`, `world` |
| `issue.rs` | What an issue lacks: `issue/form`. It never says what is in the issue | `answer`, `json`, `world` |
| `card.rs` | Questions to the person through `$PEFLEET_PROGRAM card`: writing one, how it stands, taking the answer, closing it. What may be in a card is up to pefleet | `run` |
| `github/gh.rs` | Asking GitHub. An answer that does not fit its type is "ask again later" | All above but `main` |
| `github/request.rs` | What the errands of several watchers say in the same way | Nothing |
| `github/ci.rs`, `github/ci/retry.rs`, `github/pr.rs` | The watcher offers a retry and follows its result. The final pull request check of the errand verifies the evidence and reserves the send through `state.rs`. The review watcher only reads CI | All above but `main` |
| The others in `github/`, but for the two below | One file for each extension: its question, the types of the answer, and the decision | All above but `main` |
| `follow.rs` | The follower `follow/github`: who has the next move in the pull requests of goals at a gate | All above but `main` |
| `follow/reviews.rs` | The same for a pull request of somebody else that a goal reviews, named in `reviewing.json`: the person, the author, or the person again once the author has answered | All above but `main` |
| `github/mergeable.rs`, `github/merge.rs` | May the next pull request of a goal be merged, and merging exactly the commit that a person has allowed, also in the background for a stack on GitHub. They ask the follower as a function, and no longer as a program | All above but `main` |
| `github/merge_stack.rs`, `github/merge_stack/evidence.rs` | The optional stack watcher binds the program card to the review gate and exact heads. It checks live evidence, reserves each send through `state.rs` and uses the follower and single-request merge helpers | All above but `main` |
| `github/ask_again.rs` | Asking reviewers again after a push, once the person has said yes in a card. It asks `github/ci`, `github/open_comments.rs` and `github/covers.rs` as functions, and keeps `ask-again.json` through `state.rs` | All above but `main` |
| `github/project_close.rs` | Checks live scope, children, landing and release evidence for the on-demand command in `commands/planned/sync/done.rs`. Only the separate helper spends the private approval through `state.rs` | All above but `main` |
| `github/project_status.rs` | Reads the bound Project through the tracker helpers and assigns one selected status by entry ID. The tracker itself only reads | All above but `main` |
| `github/release_receipt.rs` | A person previews and approves a public release comment on an issue. `git.rs` checks the landing and `state.rs` keeps the private receipt across invocations | All above but `main` |
| `github/proposal.rs`, `github/answers.rs`, `github/comments.rs` | Comments on pull requests: the errands that propose and carry out, the cards, and the replies on GitHub. Only `proposal.rs` posts. The keys of errands and the files for the worker are made of the bytes that jq made them of, and the files in `proposals/` are read and changed as jq did, so that old and new can take turns | All above but `main` |
| `linear.rs` | Read-only Linear selection and issue identities for preview. Never supplies issue text for admission | `answer`, `json`, `run`, `world` |
| `tracker.rs`, `tracker/planned.rs`, `tracker/comment.rs` | Project selection and current membership, and what GitHub knows about issues: `tracker/github`. It passes on what strangers wrote as it is, and judges nothing | All above but `main`, `github/mergeable.rs` and `github/merge.rs` |

Five of them have an example in shell, in `examples/extensions/`, for people who write their own. Whatever runs the shipped
one in a test also runs the example, and wants the same answer. So if one of these gets another rule, its example does too.

To change an extension, change its file there, and for another setting or program that it needs, also the table in `main.rs` and
the small file. A test compares the two.

The standalone extension `slack.rs` owns its private configuration, the listener and its lifecycle.
In `slack/`, `rules.rs` reduces provider facts, `local.rs` protects its files, `transport.rs` uses
the embedded Node.js clients through `run.rs`, and `reconcile.rs` compares evidence and decisions.
The command `commands/add/from_card.rs` knows only private program questions and tracker facts.
It uses the existing card store, trust rules, Planned issue brief and checked add. A private pipe
confirms fresh evidence before locking. The queue lock precedes a nonblocking cards lock through the write.

## What a program checks

CI fails if one of these rules is broken. `layers.rs`, `documents.rs` and `lists.rs` are in `crates/pefleet/tests/parts/`.

| Rule | Checked by |
|---|---|
| Dependencies point inwards, and each module has a row | `LAYERS` in `layers.rs` |
| No new circle between modules of `crates/pefleet` through their paths, also not within a row. A directory counts as one module | `CIRCLES` in `layers.rs` |
| Only a driver knows its tool by name, and only `settings.rs` picks one | `NAMES` and `DRIVERS` in `layers.rs` |
| A driver does not read the environment | `ENVIRONMENT` in `layers.rs` |
| Neither the kernel nor `crates/pefleet` names a file that only requests and extensions know | `FILES_OF_EXTENSIONS` in `layers.rs` |
| `pefleet` depends on the kernel, and no other crate of these on another one | `DEPENDS` in `layers.rs` |
| In `crates/pefleet-extensions`, only `world.rs` reads the environment, only `run.rs` starts programs, and only what is about GitHub uses `github` | `check_extensions` in `layers.rs` |
| An example in `examples/extensions/` answers as the shipped extension does | `run_with` in `crates/pefleet-extensions/tests/outside/scene.rs`, and `answers` in `crates/pefleet/tests/outside/scene.rs` |
| A small file in `extensions/` says the same as the program behind it | A test in `main.rs` of `crates/pefleet-extensions` |
| `inbox_view` knows only the objects that it shows, callbacks and the screen | `ONLY` in `layers.rs` |
| The kernel uses no files, clocks, processes or environment, and prints nothing | `OUTSIDE` and `PRINTING` in `layers.rs` |
| The kernel does not look at the disk through a `Path` | clippy, with `crates/pefleet-kernel/clippy.toml` |
| The kernel has no `unsafe` | The compiler, with `forbid` in its `lib.rs` |
| The lock comes from `Engine::lock`, and only the engine replaces the queue | clippy, with `clippy.toml` at the top |
| Each `unsafe` says why it is sound, each silenced lint says why, and nothing is left of `dbg!`, `todo!` and the like | clippy, with `[workspace.lints]` in `Cargo.toml` |
| No `unwrap` outside of tests. `expect` says what was expected | clippy, with a line in `lib.rs` and `main.rs` |
| Each command is in the usage and in REFERENCE.md | `documents.rs` |
| Each setting in `DEFAULTS` or a terminal's `Kind` is in REFERENCE.md with its default, except those in `WITHOUT_A_ROW` | A test in `settings.rs` |
| Lists that grow name no length | `lists.rs` |

The lists of known exceptions are there to become shorter. Each check also fails if an exception is no longer needed, so
that it leaves its list.

**A review still has to look for the rest,** above all for these: that nothing slow happens under the lock, that a round
reads the queue with `Engine::read`, that `queue.json` is not written past the `Store`, that a decision and its change are
one write, and that a module has one subject.

## Where something new goes

| New | Where |
|---|---|
| A rule | The kernel, with a case in `spec/`. If it needs a fact, add a `Need` and look it up in `facts.rs` |
| A terminal | A file in `drivers/` that implements `Terminal` and has a `KIND`: the name, its own settings with their defaults, and how to build it. Besides that, the program needs only a `pub mod` in `drivers/mod.rs` and a line in `KINDS` in `drivers/terminals.rs`. It also needs a stand-in like `tests/fake-rex`, and has to pass `crates/pefleet/tests/parts/terminals.rs` and the tests in `crates/pefleet/tests/outside/` (its name goes into `TERMINALS` in `scene.rs` there). Its name goes into more lists in the tests and the documentation. In `crates/pefleet/tests/parts/layers.rs`, these are `DRIVERS` and `NAMES`, and two numbers in `NAMED`. Search for `rex` in the whole repository to find them |
| An agent | Perhaps nothing: `PEFLEET_AGENT_KIND` or `--agent-kind` starts another one in Herdr and Rex, which then works [without a transcript](PATTERN.md#without-a-transcript) and needs your permission for [`pefleet card` and the file with notes](OPERATING.md#what-pefleet-allows-a-worker). To read its records, implement `Harness` in a file in `drivers/`, as `drivers/codex.rs` does, and let `Settings::harness_of` choose it by the name of its program. Add a row to the table of agents in TERMINALS.md |
| A check, a watcher or a condition for a gate | An extension: a program of its own, not a change in `crates/pefleet`. People write theirs in any language. One that is to come with pefleet is [in Rust](#the-extensions-in-rust), in `crates/pefleet-extensions`, with a small file in `extensions/`. The documentation says what one gets and answers, for [checks](EXTENSIONS.md#checks), for [watchers](EXTENSIONS.md#watching-goals-that-wait) and for [conditions](GATES.md#conditions-of-your-own) |
| A tracker for issues | An extension: a program that answers [questions](ISSUES.md#another-tracker) with facts. It judges nothing, and nothing in `crates/pefleet` names it |
| What an issue has to say before a goal is made from it | An extension: a [check of issues](ISSUES.md#a-check-of-your-own). It knows the headings, and nothing in `crates/pefleet` does |
| A checker for the language or the style of cards | An extension of the person: [a program](OPERATING.md#a-checker-for-the-text-of-cards) that gets the texts and answers with its exit code. None comes with pefleet, and no Rust code names one |
| A review tool | An extension: a program that [shows two commits or some files](GATES.md#connecting-another-tool) and answers with the comments. It knows no gates and writes no verdict, and no Rust code names it |
| Who has the next move at a gate, for another service | An extension: a [follower](OPERATING.md#who-has-the-next-move). It knows the service, and the kernel knows only its five words |
| A command | `commands::run`, `usage.txt`, [REFERENCE.md](REFERENCE.md#commands), the page about its subject, and the [skills](../CONTRIBUTING.md#what-a-change-needs). [Scripts may rely on some of them](STABILITY.md#commands). If it does more than read its arguments and make an event, give it a module, like `wait.rs`. What it changes in the queue is an event of the kernel. If it runs programs with a time limit, add it to `waits` in `commands::run`, so that a signal ends them |
| Inbox display | `inbox_view.rs` and `inbox_view/` know only `screen.rs` and the objects and callbacks supplied by `commands.rs`. `inbox.rs` reads entries and `answer.rs` handles decisions. `screen.rs` also checks the terminal for review |
| Something that a program wants to show about the queue | A key in `state.rs`, with its meaning in [REPORTS.md](REPORTS.md#the-whole-queue-for-other-programs). It then [has to stay](STABILITY.md). What follows from the queue alone is worked out in the kernel, like who waits for whom in `waits.rs` |
| Something that follows from the past | A finding in the kernel's `insights.rs`, with a case in `spec/insights.json`. It gets the history as `past.rs` has read it. What follows from cards is in `card_times.rs`, which gets them from `cards.rs` of the program. A number that is compared between two periods also goes into the kernel's `compare.rs`, which says what it is divided by. The words for all of it, and the names of settings, are in the command `insights.rs` |
| A new reason why a goal needs a person | A `ForWhat` in the kernel's `for_person.rs`, with a case in `spec/views.json`. Its word and its text are in `state.rs`, with the meaning in [REPORTS.md](REPORTS.md#the-whole-queue-for-other-programs), and `wait.rs` says whether its first call tells of it. No view works out from the status whether a goal needs a person. Two rules of the kernel ask something else: `line.rs`, whether something is taken until a person acts, and `Queue::outlook`, whether the daemon still has something to do |
| A setting | `DEFAULTS` and `Settings` in `settings.rs`, or the `KIND` of the terminal if only that one has it. Also [REFERENCE.md](REFERENCE.md#settings), the page about its subject, the [skills](../CONTRIBUTING.md#what-a-change-needs), and `crates/pefleet/tests/texts/environment.txt`. Its name [has to stay](STABILITY.md). If a rule needs it, it also goes into the kernel's `Config` |
| A pipeline or a request | `pipelines/` or `prompts/` |

Add to the module that owns the subject. If a file serves a second subject, give that one a module.

**Do not build an extension point that nobody uses yet.** Two real cases show where it has to be. `Terminal`
has Herdr, Rex, tmux and Orca behind it, and `Harness` Claude Code and Codex CLI. For the person's session, `Settings::for_person` picks a `PersonalAgent` for `orchestrate`.
The two drivers prepare interactive arguments and give update advice for the skills. Only Claude Code lists running sessions.

## What does not follow the rule today

Do not take these as examples.

- `chain.rs`, `setup.rs` and `tidy.rs` use each other in a circle, and so do `settings.rs`,
  `files.rs`, `place.rs`, `queues.rs` and `sandbox.rs`.
- More circles go through methods of `Engine`, which several modules add to. The test does not see these: `chain.rs` with
  `launch.rs`, `conditions.rs` and `follow.rs`, `engine.rs` with `own.rs`, and `conditions.rs` with `rounds.rs`.
- `drivers/program.rs` reads `PATH` from the environment, if the caller gives it no other one.
- The kernel's `decide/check.rs` names a lock file of the orchestrator in a message.
- `usage.txt` says that an agent can be taken over in Herdr, although `Terminal::handover` decides that.
- `adopt.rs` asks the terminal and git while it holds the lock, each with a time limit.
- `Settings::worktrees` returns the driver itself, and
  `launch.rs` names the workspace without a worktree.
- Only preparing, inspecting and removing a worktree, the proof that a branch is merged, and deleting it
  are behind the trait `Workspace`. For other questions, several modules use `drivers/git.rs` directly, and `facts.rs` uses `drivers/processes.rs`.
- `commands.rs` has more than reading commands: for example, it asks the terminal about a worker and
  writes the empty queue.

### Conditions on cards

For explanations, the command in `card/clarification.rs` accepts operator labels and selects fixed writing checks. The orchestrator in `cards.rs` associates applied inbox verdicts and worker replies with the card. Kernel `card_times/clarification.rs` validates categories and groups decision observations for insights. None of these observations are queue events.

Kernel `cards/until.rs` parses the condition, binds the target and classifies observed facts. Orchestrator `cards.rs` supplies snapshots, `facts.rs` checks work and `follow.rs` polls outside locks. The extension owns repository validation, PR queries and private review metadata. Commands consume the classification. The wait cursor remembers which transition was announced. Kernel `card_times.rs` intersects samples with the report period and supplies park intervals to insights.

### Private card exchange

Settings selects the request driver behind `drivers::CardExchange`.
`external.rs` owns the consumer lease, queue and recipient checks and
atomic intake ledger. Commands share that path for chat and inbox references.
Only the external service owns card bodies, human answers and decision history.
No network or process call holds the queue lock.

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
| Drivers | `crates/pefleet/src/drivers` | One tool each. `mod.rs` has the traits and the types that they share | The queue, what a goal is in the middle of, and environment variables |
| Commands | `main.rs`, `commands.rs`, `adopt.rs`, `list.rs`, `times.rs`, `wait.rs` | What a person types and reads | Nothing is further out, so no module of another layer may use these |

The compiler keeps the kernel apart, because it is a crate of its own that does not depend on
`crates/pefleet`. The other layers are modules of one crate. There, only a review notices a dependency
that points outwards.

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
  still accept `std::fs`, so a review has to look for that.

[`spec/`](../spec/README.md) has the rules as data, without any Rust.

## The orchestrator

| Module | Subject |
|---|---|
| `engine.rs` | The one place where a decision gets into the queue |
| `chain.rs` | From one decision to the next: look up facts, write, carry out the effects, come back |
| `rounds.rs` | A round over all goals, and the daemon |
| `launch.rs`, `setup.rs` | The worker of a goal, and the command that prepares its worktree |
| `facts.rs` | Looking up what the kernel asks for, without judging it |
| `request.rs` | The text that a worker gets |
| `extension.rs`, `checks.rs` | Running a check or a watcher, and the lock file that tells whether a check still runs |
| `verdicts.rs` | Verdicts on gates from other programs |
| `store.rs`, `files.rs` | `queue.json` with its lock, and the files of goals |
| `settings.rs`, `place.rs` | The settings, and where the state is. `settings.rs` also creates the drivers, so it has to know the terminals and agents by name |
| `stop.rs` | Being told to end |

Three things hold for all of them:

- **The queue is written only through the kernel's decisions**, in `Engine::settle_in`. Only `init`
  writes the file directly, to create it.
- **A decision and the change that follows from it happen in one write.** A person or another process may
  act on the same goal at any moment.
- **Nothing slow happens under the lock**, except that `adopt` finds and renames an agent in Herdr under
  it, with a time limit. So an answer carries the `Stamp` of the goal from before. If the goal has moved
  on, the answer does not count.

## Where something new goes

| New | Where |
|---|---|
| A rule | The kernel, with a case in `spec/`. If it needs a fact, add a `Need` and look it up in `facts.rs` |
| A terminal | A file in `drivers/` that implements `Terminal`. Add its name to `BACKENDS` and `Settings::real_terminal`, to the check of `backend` in the kernel's `problems.rs`, and to the help. It also needs a stand-in like `tests/fake-rex`, and has to pass `crates/pefleet/tests/terminals.rs` and `tests/run.sh` |
| An agent | Perhaps nothing: `PEFLEET_AGENT_KIND` and `PEFLEET_AGENT_ARGS` start another one, which then works [without a transcript](PATTERN.md#without-a-transcript). To read its records, implement `Harness` in a file in `drivers/`. `Settings::harness` then has to choose between two |
| A check or a watcher | An extension: a program of its own, not a change in Rust. Those that come with pefleet are in `extensions/`. The README says what one [gets and answers](../README.md#checks) |
| A command | `commands::run`, `usage.txt` and the README. If it does more than read its arguments and make an event, give it a module, like `wait.rs`. What it changes in the queue is an event of the kernel |
| A setting | `DEFAULTS` and `Settings` in `settings.rs`, and the README. If a rule needs it, it also goes into the kernel's `Config` |
| A pipeline or a request | `pipelines/` or `prompts/` |

Add to the module that owns the subject. If a file serves a second subject, give that one a module.

**Do not build an extension point that nobody uses yet.** Two real cases show where it has to be. That is
why there is a trait for terminals, with Herdr and Rex behind it, and no way to choose between agents.

## What does not follow the rule today

Do not take these as examples.

- The kernel's `problems.rs` names the terminals, to refuse any other in the queue.
- `adopt.rs` asks whether the terminal is called `herdr`, although `Terminal::handover` could answer that.
  Messages in `adopt.rs` and `commands.rs` contain commands of Herdr.
- `Settings::harness` returns the driver for Claude Code and not a `Harness`, and `settings.rs` looks for
  its directory.
- Only preparing, inspecting and removing a worktree is behind the trait `Workspace`. For other questions,
  several modules use `drivers/git.rs` directly.
- `commands.rs` has more than reading commands: for example, it asks the terminal about a worker and
  writes the empty queue. `adopt.rs` uses its helpers.

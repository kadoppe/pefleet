### What you have to do

- **Restart the daemon after the update** before you let a gate open by itself. An older one does not ask conditions.
- **If a program of yours reads `pefleet gates`,** for example an adapter for a review tool, and you let gates open by themselves, let it leave out goals whose `conditions.state` is `due` or `asking`. `examples/verdict-adapter.sh` shows how. Without `approve_if` in a pipeline, nothing changes.

### Added

- **A gate can open by itself** if conditions of your choice agree: `"approve_if": ["gate/docs"]`. In every other case it waits for you as before. No shipped pipeline uses this. Read "Gates that open by themselves" in the README first: it begins with what can go wrong, and it is no protection against a hostile agent.
- Two conditions come with pefleet. `gate/docs` agrees if only documents have changed, and `gate/small` if only a few lines have. Name the paths that you always want to see in `PEFLEET_GATE_PROTECTED`. You can also write conditions of your own.
- `add --ask-person`, `adopt --ask-person` and `pefleet ask-person <id>... | --all` keep all gates of a goal for you. `PEFLEET_APPROVE_IF=0` does so for everything.
- `pefleet opened` shows which gates have opened without you, also for goals that you have removed since. There is no notification for them. `wait` has the new event `opened`.
- Checks get `PEFLEET_STEP_APPROVED_BY`, which says whether a person, a verdict or conditions opened the last gate. After conditions, `trunk/land` asks you about every resolved conflict that does more than keep what both sides did.

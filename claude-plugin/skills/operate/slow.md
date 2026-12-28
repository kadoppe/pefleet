# What slows them down

If the person asks that, or the same wait comes again and again, run `pefleet insights`, if `pefleet help` lists it. It says what goals waited for and who had it. Report the longest wait and one proposal, and change no setting or pipeline without a yes. After such a change, `pefleet insights --since CHANGE --compare-since EARLIER` compares the time since the change with the time from EARLIER until the change, if `help` lists that option. "Finding the bottleneck" in the documentation has the rest.

When `insights --json` includes `park_reasons`, compare stops with distinct goals to see whether a reason recurs across goals. For `park_stops`, compare similar periods and check unknown coverage. Never infer causes from messages or treat recurrence alone as a reason to weaken a safeguard.

When `insights --json` includes `cards.action`, separate the operator's wait after a take from the worker's wait after application. A direct inbox decision skips the take. An open reply can be a question. Keep missing links unknown and never add these overlapping times to time waiting for the person.

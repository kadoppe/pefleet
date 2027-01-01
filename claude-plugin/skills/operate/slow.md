# What slows them down

For repeated waits or on request use `pefleet insights` if listed. Report the longest wait and one proposal. Require consent for changes. If supported, compare periods before and after with `pefleet insights --since CHANGE --compare-since EARLIER`. See “Finding the bottleneck”.

When `insights --json` includes `park_reasons`, compare stops with distinct goals to see whether a reason recurs across goals. For `park_stops`, compare similar periods and check unknown coverage. Never infer causes from messages or treat recurrence alone as a reason to weaken a safeguard.

When `insights --json` includes `cards.action`, separate the operator's wait after a take from the worker's wait after application. A direct inbox decision skips the take. An open reply can be a question. Keep missing links unknown and never add these overlapping times to time waiting for the person.

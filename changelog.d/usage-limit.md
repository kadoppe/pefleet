### Added

- If a worker of Claude Code reaches a usage limit, its goal waits and goes on in the same session after the reset. Before, it got a nudge and was parked, and the next goals ran into the same limit. Meanwhile no goal starts whose agent would meet that limit, and the waiting ones keep their place. `list`, `top` and `state` say so, and until when if Claude Code has said it. You are notified once, and not for each goal. See [When the agents have reached their usage limit](https://github.com/kadoppe/pefleet/blob/main/docs/OPERATING.md#when-the-agents-have-reached-their-usage-limit).
- If the limit ends earlier, `pefleet continue ID` on one of the waiting goals tries at once, and if that works, all others go on too.
- `pefleet state` has the key `usage_limit`, for the queue and for each goal, and `usage_limit` as a `kind` in `waits_for`.

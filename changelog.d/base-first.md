### Changed

- The skill `operate` says to look at the base branch first if the checks of several goals fail at about the same time. If the same check fails there, the agent that looks after your queue sends none of these goals back for it, and proposes one goal that repairs the base. Once the base is repaired, it proposes to have it merged into the goals that still need it.

Compare the brief and available `{{state}}/notes.md` with the target environment. Carry each result into the final report, review card and any proposal to skip a PR. Separate what landed, local checks, stand-ins and CI from target checks (passed, failed or pending). Cite the revision, expected and observed behavior and safe evidence. A waiver grants no proof. For gaps name the next step, owner and blocker. Append results to the notes.

If the ground rules offer `--no-pr` and the goal needs no pull request of its own, follow those instructions first. After submitting that proposal, declare completion and stop here.

Review existing evidence first. Use local proof when decisive. For ongoing behavior check the next distinguishing event or interval. Respect access and cost limits. Seek human help for blocked required checks. Leave other gaps pending.

1. Work on the last branch in `{{state}}/segments.json`, or on `{{branch}}` if there is no such file. It contains everything.
2. Try each success check in `{{state}}/design.md` as a user. Finish all preparation you can, including data and windows, before requesting help. Keep accounts in separate sessions. Ask only for remaining actions.
3. If something does not work, fix it. Commit the fix on the branch it belongs to, merge that branch into the ones after it, and bring the same fix to `{{branch}}`, so that `{{branch}}` and the last branch have the same files. Push the branches that have a pull request.
4. Write into the description of each pull request what you tried and what happened, including what you could not try and why. If there are no pull requests, write it to `{{state}}/verify.md`. For visible changes share only genuine screenshots you may disclose. Say when none are available.
5. Stop everything that you started.

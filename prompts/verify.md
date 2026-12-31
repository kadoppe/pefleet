Compare the brief and available `{{state}}/notes.md` with the target environment. Carry each result into the final report, review card and any proposal to skip a PR. Separate what landed, local checks, stand-ins and CI from target checks (passed, failed or pending). Cite the revision, expected and observed behavior and safe evidence. A waiver grants no proof. For gaps name the next step, owner and blocker. Append results to the notes.

If the ground rules offer `--no-pr` and the goal needs no pull request of its own, follow those instructions first. After submitting that proposal, declare completion and stop here.

Try out the finished work. Use a local exercise when it demonstrates the requested result. Review existing evidence first. Stay within permission, including for access and cost. Follow the rules for human help if a required check is blocked. Leave other unavailable observations pending.

1. Work on the last branch in `{{state}}/segments.json`, or on `{{branch}}` if there is no such file. It contains everything.
2. Go through the list in `{{state}}/design.md` that says how to tell that the goal is reached. Run the application and try each item, the way a user would. Finish all preparation you can before asking for help, including test data and the windows you will use. Keep different accounts in separate sessions. If a person has already done part of the work, check what remains and ask only for that.
3. If something does not work, fix it. Commit the fix on the branch it belongs to, merge that branch into the ones after it, and bring the same fix to `{{branch}}`, so that `{{branch}}` and the last branch have the same files. Push the branches that have a pull request.
4. Write into the description of each pull request what you tried and what happened, including what you could not try and why. If there are no pull requests, write it to `{{state}}/verify.md`. For visible changes share only genuine screenshots you may disclose. Say when none are available.
5. Stop everything that you started.

Match the effort of proving something to what can go wrong. For continued operation, include the next event or interval that distinguishes it from a single success. Do not repeat or measure anything that nobody will decide on.

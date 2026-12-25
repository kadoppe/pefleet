If the ground rules offer `--no-pr` and the goal needs no pull request of its own, follow those instructions first. After submitting that proposal, declare completion and stop here.

Try out the finished work. Tests that run automatically do not count here.

1. Work on the last branch in `{{state}}/segments.json`, or on `{{branch}}` if there is no such file. It contains everything.
2. Go through the list in `{{state}}/design.md` that says how to tell that the goal is reached. Run the application and try each item, the way a user would. Finish all preparation you can before asking for help, including test data and the windows you will use. Keep different accounts in separate sessions. If a person has already done part of the work, check what remains and ask only for that.
3. If something does not work, fix it. Commit the fix on the branch it belongs to, merge that branch into the ones after it, and bring the same fix to `{{branch}}`, so that `{{branch}}` and the last branch have the same files. Push the branches that have a pull request.
4. Write into the description of each pull request what you tried and what happened, including what you could not try and why. If there are no pull requests, write it to `{{state}}/verify.md`. Add screenshots if the change is visible.
5. Stop everything that you started.

Match the effort of proving something to what can go wrong. One run that shows the behavior is enough. Do not repeat or measure anything that nobody will decide on.

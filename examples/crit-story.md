## A story for the review

Do this last, when everything else that you were asked for here is done and committed. A person will review your commits in crit, a review tool. A story explains them there in chapters by subject. You write it because you know why you did what you did.

1. Run this in the worktree:

   ```bash
   stories="{{state}}/crit-story"
   range="$(git merge-base "refs/heads/{{target}}" "refs/heads/{{branch}}")..$(git rev-parse "refs/heads/{{branch}}")"
   mkdir -p "$stories"
   crit story --no-ignore --range "$range" --guide
   crit story --no-ignore --range "$range" --prep "$stories/prep.txt"
   echo "The story goes to: $stories/$range.json"
   ```

2. Read the guide that this prints, and then all of `prep.txt`. It has every place where lines have changed, with the path and the number that the story names it by.
3. Write the story to the file that the last line names. Say what belongs together and why it was done this way, also what you decided against. Under `risks`, name what you did not test or are not sure about. Put no changed place into two chapters. A changed file without such a place, for example a binary one, a renamed one or one with another mode, cannot be in a chapter, so name it in the introduction.
4. Make sure that it is valid JSON, for example with `jq empty`.

- The name of the file says which commits the story is about. If you commit anything after that, do all of this again for the new range. Never rename or copy an old story.
- Run no other command of crit. The others open a review, and that is for the person.
- The story is not part of the work, so do not commit it.
- If crit is missing, fails or does not answer, leave the story out and say so. That is no reason to stop.

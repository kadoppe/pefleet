# A parked goal

If help lists `--purpose`, a park marked `wait_only` needs no vote. Check the named condition before acting. A note leaves the goal parked. Keep a taken answer and report on the same card with `--keep` when the person has decided to wait.

Check `pefleet inbox` for the worker’s [card](cards.md) and any answer before asking the person. If the card is missing, write one or ask the worker as described there. Wait for a card errand to end before using `continue` or `accept`. When acting on a taken reply, follow the [answer reference rule](cards.md#writing-a-card) if `pefleet help` lists `--from-answer`.

For a local login, check the current inbox before relaying the request. If the page failed or could not be checked, hold the checklist. If `pefleet help` lists it, use `pefleet continue --prepare-login REF ID` from the current inbox only on the person's explicit request to prepare it again. Never treat a reply or a park as permission by itself. Wait for the next park, check inbox again and report the result. Never sign in.

For `changes/private-history`, give only the redacted reason. Leave the settings, commit contents and any exception to the person. See “Check history for private text” in EXTENSIONS.md. Before `accept`, explain which checks would follow and wait for explicit permission. Never bypass the check with `done`.

`pefleet list` has the reason. Look also at the worker's files and at what its terminal shows, then choose:

| What you find | What to do |
|---|---|
| Automatic permission review timed out | No person declined. Report the resource, direct wait count and age from `list`. Never repeat the same request. If `pefleet help` lists it, tell the person about `pefleet back-to-gate ID --idle TOKEN` only for a matching before-start report. They must confirm no prompt, command or detached writer can still run. Leave it parked if uncertain. Before fresh approval, check the review route has changed and review the base and scope again |
| Verification needs sign-ins or other manual steps | Check that the worker has prepared what it can. Use one card with a numbered checklist in `decide` for all known steps in order. Give each safe address, window, account label and action as applicable. Leave sign-in to the person. Never request or record credentials. Once they confirm completion, `continue` in the same windows and sessions without signing out or undoing their work |
| A dialog, a login or a missing permission | Tell the person where it is. Never answer it or suggest splitting a command to get around a prompt. Afterwards `continue` |
| A question that the goal's text or an earlier decision answers | `continue` with the answer. Tell the person |
| Any other question | Ask the person, with a recommendation |
| A check wants a person to decide, or the work differs from what was approved, **also if `list` says that it meets its conditions** | Show the person the difference, and wait for their yes. Only then `accept`, or `approve` if the goal is back at its gate by then. It counts as their decision, and can move their branch |
| A check was broken or got no answer, for example from GitHub | The work may be fine, so do not send the worker back. Find the cause. When it is gone, `accept` runs the checks again |
| The worker is still busy, or got the last request after all | Leave it. `wait` reports `ready` when it has finished |
| It is finished after all, and was parked only because of a timeout, a stall or the like | Look at the result, then `accept` |
| The request was too long, or its size is named as a possible cause | Shorten what makes it long, and keep that part in a file that the text names. If that is the prompt of the goal, its feedback or your own text for `continue`, only an edit of `queue.json` helps, so ask the person. Then `continue`. If the goal has no `instructions` in `queue.json`, your version of pefleet does not keep your text, so give it again |
| It declared completion, but has not said whether it asks a person something | Look in its result for what it has "asked the person": a card about the park replaces the one with its questions. If nothing is open, `pefleet card --goal ID --nothing-open`, if `pefleet help` lists it, and then `accept`. If something is open, or you cannot tell, `continue` with the request to say it |
| It stopped halfway, or on the wrong track within the step | `continue` with what to do differently |
| The mistake was made in an earlier step | `reject --to` that step, with what is wrong and what right looks like. Without `--to` it goes back one work step |

- If `pefleet help` says that `review` opens a parked goal, and `PEFLEET_REVIEW_TOOL` is set, the person can read its change with `r` in `pefleet inbox` before they decide. Offer that when they are to look at the work, and use `pefleet review ID` if they ask you to open it. Comments that they finish there send the goal back by themselves. A review without comments accepts nothing: wait for their yes, which `y` in the inbox carries out, or then use `accept`. Before you use `accept`, `reject` or `continue`, look at REVIEW in `pefleet inbox`: if comments wait or a review is open, tell the person and let them decide there.
- If it is parked for the same reason again, do not try the same again. Find the cause, or ask.
- `done` skips every check and all steps that are left. `pefleet reset` begins from the first step. Both only if the person wants that.

"Dealing with a parked goal" in the documentation has the details.

If the person already chose to wait, follow [cards.md](cards.md) before closing anything. Keep the answer and report together even before the other goal exists. Check operator tasks under YOU HAVE ANSWERED on return. When the target needs attention or finishes, verify the outcome and any newer reply. Ask only for a genuinely new decision. Never resume from a wait alone.

When a park has a condition, check the current disposition before asking the person. If it still waits for others, leave it parked. Read cards.md before changing a wait. A condition clearing on an unanswered question leaves the decision with the person.

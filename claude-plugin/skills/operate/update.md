# After an update of pefleet

This is for the event `updated` of `pefleet wait`, and for when you or the person have just updated pefleet. The skills do not come with pefleet, so this one may be older now. It still works, so what waits for the person goes first.

1. Ask once whether to update the skills. The update affects everyone using that installation.
2. After a yes, follow only the instructions for the agent here.
   - **Codex CLI:** Ignore Claude plugin commands even if an older event gives them. Check the loaded skill path, links and `codex plugin list --marketplace pefleet` if available. The same name can come from a link or the plugin. For mixed, pinned or unknown installations ask how the person manages them.
     - For the installed plugin `pefleet@pefleet` confirmed to track the main branch of the official pefleet repository, run `codex plugin marketplace upgrade pefleet`. This refreshes the catalog and on CLI 0.179.0 also refreshed the installed skills. If the command fails, stop and report the error even if the files agree. Check the installed files against the refreshed source. A version of `local` proves nothing about freshness. If they differ, tell the person and stop. Never remove or reinstall on your own.
     - For manual links run `git pull --ff-only` only in the dedicated pefleet skills checkout the person confirms.
   - **Claude Code:** Run `claude plugin marketplace update pefleet` and `claude plugin update pefleet@pefleet` as in "Skills for Claude Code" in the documentation.
3. Ask the person to restart Codex CLI. In Claude Code ask them to type `/reload-plugins` in this session, or to start it again. You cannot do that yourself. If it says that it was not applied, the choice that it offers is theirs.
4. When it is done, call this skill again. The text that you have read stays as it was, also that of the files next to it, and the newer one counts.
5. A daemon that was started before the update goes on with the old version. If you do not know, ask. Offer to [stop and start it](SKILL.md#the-daemon).

After urgent work, if a newly available capability solves a problem the person raised, offer `pefleet:guide` once for that outcome. Check the installed help and matching release notes first. Skip previous offers and refusals, including across reloads where visible.

# After an update of pefleet

This is for the event `updated` of `pefleet wait`, and for when you or the person have just updated pefleet. The skills do not come with pefleet, so this one may be older now. It still works, so what waits for the person goes first.

1. Ask once whether to update the skills. The update affects everyone using that installation.
2. After a yes, follow only the instructions for the agent here.
   - **Codex CLI:** Ignore Claude plugin commands even if an older event gives them. Check where the skill links point. Run `git pull --ff-only` only in the dedicated pefleet skills checkout the person confirms. For other installations ask how they manage them.
   - **Claude Code:** Run `claude plugin marketplace update pefleet` and `claude plugin update pefleet@pefleet` as in "Skills for Claude Code" in the documentation.
3. Ask the person to restart Codex CLI. In Claude Code ask them to type `/reload-plugins` in this session, or to start it again. You cannot do that yourself. If it says that it was not applied, the choice that it offers is theirs.
4. When it is done, call this skill again. The text that you have read stays as it was, also that of the files next to it, and the newer one counts.
5. A daemon that was started before the update goes on with the old version. If you do not know, ask. Offer to [stop and start it](SKILL.md#the-daemon).

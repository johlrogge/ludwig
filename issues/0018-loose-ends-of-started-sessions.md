---
status: done
---

# Tie up the loose ends of started sessions

From the second review of slice 1 of #10 (start sessions from Ludwig). None of it shows in normal use.

- **A running session that can't be fully read can't be stopped.** Reading its memory use, start time and limit is a condition for "running", and stopping goes through that. Changing the unit's limit to `infinity` by hand is enough. Let a stop depend only on the unit's state and run id, and make use and limit optional. First of these to fix.
- "Left behind" has no way out in Ludwig, and doesn't name the unit to look for.
- `.asked` stays when a stop had no effect. If that session crashes later, it shows as stopped.
- A panic while looking at the runs ends the looks for good, and the page keeps old states without marking them.
- A session that is off the list and crashes vanishes without its reason.
- One start that hangs delays the starts and stops of all repos.
- The daemon doesn't start without both `HOME` and `XDG_CONFIG_HOME`.
- What a stuck session waits for is read from a field named `waitingFor`, which is an assumption: no session has waited yet. If it is wrong, the page says that the session is stuck, but not why.
- Not tried for real: the 20 GB limit for all sessions together, and waiting overnight.
- `devenv processes restart ludwig` keeps the environment from when the processes were first started. After a tool was added to `devenv.nix` (here `dtach`), it takes `devenv down` and entering the shell again. Seen on 2026-12-21. The problem line on the page could say so.
- A stopped repo doesn't say that it has to be started before it can be joined. Joakim asked "where do i join utsikt?" on 2026-12-21. The command itself works in any terminal now.
- From the review of #17 (show which sessions still run): while a disk hangs, every retry can leave a stuck git behind, so the retries should get further apart; a session whose directory was deleted keeps a problem line on the page; a session that has just started can sit under "Not known to run" for about 5 seconds. A start in a repo on a hung disk still blocks other starts.

- 2026-12-22: the page offered Start for ludwig while its coordinator ran in a terminal, and a second, sandboxed ludwig session was started (stopped, question 148). Start should warn, or refuse, when Claude Code lists a session of that repo already.

Closed without doing (sweep 2026-12-26): none of it shows in normal use; the coordinator is started by Ludwig now.

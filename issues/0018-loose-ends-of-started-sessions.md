---
status: open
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
- Not tried for real: the 20 GB limit for all sessions together, waiting overnight, and Claude Code itself through the finished code.
- `devenv processes restart ludwig` keeps the environment from when the processes were first started. After a tool was added to `devenv.nix` (here `dtach`), it takes `devenv down` and entering the shell again. Seen on 2026-12-21. The problem line on the page could say so.
- **The join command on the page doesn't work in an ordinary terminal,** since `ludwig` is only on the PATH in a devenv shell. Joakim asked "where do i join utsikt?" on 2026-12-21. The page should show a command that works anywhere, with the binary's full path, and say where to run it. A stopped repo should say that it has to be started first.

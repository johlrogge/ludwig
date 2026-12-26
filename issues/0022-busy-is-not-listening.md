---
status: done
---

# Tell busy from idle on the decks

Joakim, 2026-12-22: "both utsikt and mdma are idle". MDMA wasn't: its main session waited in `ludwig inbox` in the background while its subagents worked, and the deck said only "Listens for messages". A session keeps `ludwig inbox` running all the time, so listening says nothing about whether it works.

Done when a deck says whether a session is working, idle, or waiting on its terminal, for sandboxed sessions too. The likely way is #3 (report sessions through Claude Code hooks): hooks inside the sandbox call `ludwig` through the door. Until then the deck should not suggest idleness: "listens" only beside what the session last said.

Done (sweep 2026-12-26): delivered by #42: the deck says what the repo does now, with subagent counts and processor time.

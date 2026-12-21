---
status: doing
---

# Show which sessions still run

From Joakim on 2026-12-21: "Are there 3 running ludwig sessions?" The page listed three. One worked, one was idle, and the third was the working one's earlier id, from before the conversation was restarted.

"Sessions" lists every session that was ever heard from. Nothing in it tells a running one from one that ended.

## Done when

- The list shows running sessions, with working, waiting for you, or idle. Ended ones are gone, or folded away.
- What Ludwig can't know is not shown as known.

## Notes

- `claude agents --json` gave the right answer at once: session id, directory, `busy` or `idle`. The design for #10 (start sessions from Ludwig) uses it in slice 3; this could come before the rest of that slice.
- With #13 (overview of ongoing work), sessions become part of a repo's deck.

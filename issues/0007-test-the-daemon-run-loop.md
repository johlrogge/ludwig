---
status: done
---

# Test how the daemon starts and stops

The locks, the socket and closing the streams are tested one by one, but not how `serve` puts them together. Tried by hand in #1 (kick bike bus).

## Done when

- Tests cover a second daemon stopping before it binds anything, a stop signal with an event stream open, and the daemon exiting when its IPC side dies.

Closed without doing (sweep 2026-12-26): test polish with no bug behind it.

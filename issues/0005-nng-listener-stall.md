---
status: done
---

# NNG listener can stop accepting clients

If a client connects and dies before NNG's handshake is done, the daemon's listener can stop accepting for good. Clients then get an error until the daemon is restarted. Found while building #1 (kick bike bus). A lock file covers the case that triggered it, a second daemon starting. 3000 randomly timed kills of the CLI did not reproduce it.

## Done when

- The daemon recovers by itself, or notices and exits with a clear error.
- A test reproduces the stall with a client that hangs up during the handshake.

Closed without doing (sweep 2026-12-26): never reproduced in 3000 kills; the lock file covers its trigger. Stalls are #54.

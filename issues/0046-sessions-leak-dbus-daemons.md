---
status: doing
---

# Sessions leave dbus-daemons behind

Seen 2026-12-23: each session's unit had collected stray `/usr/bin/dbus-daemon --session --fork` processes, up to a dozen in a few hours (corsett 9 within 30 minutes of starting). They run inside the sandbox, with the env of a devenv shell, and stay after the command that started them ends: something there (a tool asking for a session bus; dbus autolaunch) starts a bus of its own each time, as the sandbox has none. About 2 MB each; they go when the session stops.

Likely fix: give the sandbox `DBUS_SESSION_BUS_ADDRESS=disabled:` so nothing autolaunches, and find what asks. Run `just probe-sandbox` after.

Done when a session that runs for hours has no dbus-daemon in its unit.

---
status: open
roadmap: infra-approved
---

# Sessions' ssh to a repo's hosts has full sudo

presemble, 2026-12-25 (message 1047, quoted; it says Joakim gave this to ludwig in his answer to 996): "the ssh key Ludwig gives sessions logs into presemble's conductor (158.174.210.209) as 'debian', who has passwordless sudo. So a session's 'just ssh-conductor' can do anything conductor-deploy does, and presemble's settings.json deny rules for deploy/auth only catch mistakes; they aren't a boundary."

So the `ssh` entry in `repos.json` makes the session as strong as the host's admin, and the approval that errands give deploys (#51) is bypassed by a plain ssh.

Done when the key a session's ssh agent holds can only look at a host (a user without sudo, or a key restricted with a forced command in `authorized_keys`), while deploys and auth go through `ludwig run` errands with a key of their own that sessions never get (#51 slice 2). `templates/README.md` says how to set up the looking user or key for a host, and the guide says what a session's ssh may do. presemble adapts `infra/ssh/config` and its justfile to the user or key chosen. Which user and key: Joakim decides (a hole in a sandbox).

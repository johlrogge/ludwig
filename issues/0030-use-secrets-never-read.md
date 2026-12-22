---
status: done
---

# Sessions use secrets, never read them

Joakim, message 158. The plan and its slices are in `docs/secrets.md`. Slice 1 (an ssh agent for the hosts in `repos.json`) is merged; it goes live for MDMA's stage2 when Joakim's setup is done. Then: production and the beacon as actions Joakim approves each time; API tokens. Loose ends: #29.

Done 2026-12-22 (Joakim, question 369): slice 1 and keys per host are merged; production is an ssh key of its own, as Joakim decided in question 248. A secret brokered into one command is #41.

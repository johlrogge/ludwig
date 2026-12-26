---
status: done
needs: [21, 41]
---

# A devops console

Joakim, 2026-12-22 (message 223): "A great feature would be a devops console, it could check out status of environments, CI etc and you could act on things like when nodes go down, run pen testing etc."

To be scoped against `VISION.md` (product-owner) before a plan. What it builds on:

- #21 (GitHub from a sandbox, read-only): CI status.
- #30 (secrets, never read): reaching hosts; production actions approved by Joakim each time on the page.
- #25 (blocked) and the decks: a node going down becomes an event on a repo's deck, and a session can be asked to act.

Open questions: where environments are described (per repo, like `repos.json`'s `ssh`?); what "down" means per environment (a probe Ludwig runs, or the repo's own `just` recipe); which actions are approved once and which each time; pen testing only against our own hosts, with Joakim's yes.

Closed without doing (sweep 2026-12-26): replaced by errands (#51) and #52.

---
status: done
---

# A color per repo

Joakim, 2026-12-22 (message 213): "we want different colors for different projects. So I know which project asks me something, at glance".

Plan, to be approved: each repo gets a color of its own, given by Ludwig from a fixed palette of well-separated colors that read in light and dark (the same repo always the same color, by its place in `repos.json`); `repos.json` may set one per repo (`"color": "teal"`, a palette name, never free CSS). Everything that belongs to a repo carries it: its deck's edge, and each question, message and status from it, as a colored band and its name in that color.

Done (sweep 2026-12-26): built; components/palette, colors kept across restarts (#45).

---
status: doing
---

# Repo colors stay across restarts

Joakim, message 646: "the repos change colors between restarts. I'd like them to stay consistent". Approved in question 649.

A repo's color came from, in turn: its `color` in `repos.json`; the color its name gives it, if nobody earlier had it; the next free one by list position. That last step moves colors: a repo added whose name gives the same color as an earlier one takes it at the next start, and the earlier one moves.

Design:

- The daemon remembers which color each repo got, by name, in `$XDG_DATA_HOME/ludwig/colors.json`. Progress-like state, not a fact.
- Colors are given in tiers: the wish in `repos.json` wins; then the remembered color, if nobody has it yet; then the name's own color; then the next free one.
- After giving, the result is remembered; the file is written only when that changed.
- A repo removed from `repos.json` keeps its remembered color and gets it back when re-added. While it is away its color is free for others; if a newcomer takes it, the newcomer's is remembered and the old one gets a new color when it returns.
- With more repos than colors, colors are given as before, ignoring and keeping what was remembered: they may move when the list changes.
- An unreadable `colors.json` is set aside, shown as a problem, and the daemon starts as if nothing was remembered. A file that can neither be read nor set aside is not written over.

Done when adding a repo never moves an existing repo's color at the next start.

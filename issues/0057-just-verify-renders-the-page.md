---
status: open
roadmap: reliable
---

# `just verify` renders the page and fails on layout faults

Rung 3 of the ladder in `docs/lauren-tan.md`, approved by the operator (question 1748, part 2), after the proof rules.

`just check/test/lint` prove that the page compiles and its views produce the right DOM, not how it looks: 2026-12-28, a code block in a message widened its column to twice the page (fixed in e4d68d2), and only the operator could see it. A headless browser from `devenv.nix` renders the page from sample data (the page tests' samples), at a narrow and a wide width, and the recipe fails when an element is wider than its column or the page scrolls sideways; it writes screenshots that a reviewer shows the operator with `ludwig show`.

Done when `just verify` fails on the wide-column fault with e4d68d2 reverted, passes on develop, and the minion and reviewer use it for page changes.

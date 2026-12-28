---
status: open
roadmap: reliable
---

# Commands in a question lose their asterisks on the page

2026-12-28, question 1592: the coordinator asked Joakim to run `grep -l metadev ~/projects/*/devenv.yaml …`, and what he ran was `~/projects//devenv.yaml`: the page rendered the question as markdown, and the two `*` became emphasis. The command found nothing, silently.

Done when text that a session writes in a question or message reaches the operator with its characters intact, at least in code (backticks, or an indented block), and the guide says to put commands in backticks.

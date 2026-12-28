---
status: open
needs: [41]
roadmap: sandbox-flow
---

# Reach GitHub from a sandboxed session

MDMA, 2026-12-22, in the sandbox: "I could not file the GitHub issue, because gh is not logged in inside the sandbox." MDMA keeps its issues on GitHub and reads CI there, so its normal flow needs `gh`. The sandbox hides `~/.config/gh` on purpose: Joakim's own login can push and change settings on every repo he owns.

Joakim decided on 2026-12-22 that issues for our own work live in each repo's `issues/`, and that GitHub issues are external, untrusted communication (BRAINSTORM, decision 5). So a session no longer files issues on GitHub. What is left is reading: CI results, and GitHub issues from others as data.

Done when a sandboxed session can read CI and others' issues for its own repo, and nothing more: a token per repo, narrow and visible to Joakim, kept in that repo's home and never in his. Pushing stays his. Decide with him: a read-only fine-grained token per repo, or reading only public data without a login.

2026-12-26: Joakim chose a read-only fine-grained token per repo, in Secrets Manager (question 1162). The recipe is in `templates/README.md` and the guide. What is left: MDMA's token and its four entries, by Joakim, and MDMA reading its CI with them.

2026-12-28: presemble#1 (move off metadev) waits on this too (question 1521): presemble's token, in its own BWS project, and its `gh-issues` / `gh-issue` entries, by Joakim. Done for presemble when it reads its issues with them.

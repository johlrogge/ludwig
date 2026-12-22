---
status: open
---

# Reach GitHub from a sandboxed session

MDMA, 2026-12-22, in the sandbox: "I could not file the GitHub issue, because gh is not logged in inside the sandbox." MDMA keeps its issues on GitHub and reads CI there, so its normal flow needs `gh`. The sandbox hides `~/.config/gh` on purpose: Joakim's own login can push and change settings on every repo he owns.

Done when a sandboxed session can read and write issues and read CI for its own repo, and nothing more: a token per repo, narrow and visible to Joakim, kept in that repo's home and never in his. Pushing stays his. Decide with him: a fine-grained token he makes per repo, or issues kept local after all (`issues/`), which would also give MDMA cards in the overview.

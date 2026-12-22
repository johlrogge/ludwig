---
status: open
---

# Render markdown on the page

Joakim, 2026-12-22 (question 167): "markdown rendering will be the next big improvement". Issue bodies (#27), questions, messages and attached documents are markdown; the page shows them as plain text.

Done when they render as markdown: headings, lists, emphasis, code, links. Safe by construction: built as utsikt views from a parsed tree, never as HTML strings; links only http(s), opened in a new tab without referrer; images not loaded from the network. Likely a change in utsikt first: ask it with `ludwig ask --to utsikt`.

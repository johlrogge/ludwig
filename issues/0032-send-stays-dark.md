---
status: open
---

# The Send button stays dark

Joakim, 2026-12-22 (message 196): "I can't send the answer on your question. The send button is never lit". It happened on a question with options (#26), after several restarts of Ludwig; he sent the answer as a message instead.

`requestFor` returns null only for empty text or a busy item, so the likely cause is an attempt that never ends: a request cut off by a restart, or a click on an option while the stream reconnects. Done when no attempt can stay in progress forever (a timeout, or the attempt ends when the stream reconnects or the item changes), a reload is never needed, and a test shows it.

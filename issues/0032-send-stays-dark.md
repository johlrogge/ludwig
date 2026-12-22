---
status: done
---

# The Send button stays dark

Joakim, 2026-12-22 (message 196): "I can't send the answer on your question. The send button is never lit". It happened on a question with options (#26), after several restarts of Ludwig; he sent the answer as a message instead.

`requestFor` returns null only for empty text or a busy item, so the likely cause is an attempt that never ends: a request cut off by a restart, or a click on an option while the stream reconnects. Done when no attempt can stay in progress forever (a timeout, or the attempt ends when the stream reconnects or the item changes), a reload is never needed, and a test shows it.

Cause, reproduced in headless Chromium against a trial daemon: a page loaded from one build kept running after the daemon was restarted with another, whose views it couldn't show. With a card in the new `waiting` stage (#31, issues are a graph), the old `stageNote` gave `undefined`, so every draw threw in the reconciler before the answer box, and the page froze: the textarea took text, the Send button was never redrawn. Requests themselves already end after 10 s. Fixed: the event stream gives the page's version first, and a page that runs another one reloads itself, keeping what was typed.

---
status: done
---

# The Send button stays dark

Joakim, 2026-12-22 (message 196): "I can't send the answer on your question. The send button is never lit". It happened on a question with options (#26), after several restarts of Ludwig; he sent the answer as a message instead.

At first `requestFor` looked like the cause: it returns null only for empty text or a busy item, so an attempt that never ends would keep Send dark. It isn't: requests already end after 10 s.

Cause, reproduced in headless Chromium against a trial daemon: version skew. A page loaded from one build kept running after the daemon was restarted with another, whose views it couldn't show. With a card in the new `waiting` stage (#31, issues are a graph), the old `stageNote` gave `undefined`, so every draw threw in the reconciler before the answer box, and the page froze: the textarea took text, the Send button was never redrawn.

Done when:

- the page knows its own build (`index.html` carries the version that the daemon was built with), and the event stream gives the daemon's first;
- a page whose version differs from the stream's reloads itself, also when the daemon changed between serving the page and the stream connecting;
- what was typed comes back after the reload, for the items still open; an outgoing message that was being sent or was sent does not, so it can't be sent twice;
- the reload happens even if the drafts can't be kept (storage off, full or not allowed);
- tests show each of these.

A view that throws for another reason still freezes the page; that is utsikt #7.

---
status: open
---

# Answer from a phone on the same network

Joakim, 2026-12-21, answering utsikt's question 93: "Can I direct ludwig from my phone on the same network?" Today the page listens only on 127.0.0.1, so no.

Opening it to the network as it is would let anyone on that network answer as the operator, approve merges and start sessions: the page has no login, because only Joakim's own machine reaches it. Every sandboxed session can reach the local network too.

Done when Joakim can use the page from his phone, and nothing else on the network can: for example a pairing code shown on the desktop page once per device, a device key kept as a cookie, and the server refusing every request without one; or reaching it over a private link such as an SSH tunnel or Tailscale instead. Sandboxes keep their filter against the host's addresses, so a session can't use this way in.

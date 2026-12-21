---
status: open
---

# Sending hangs when six tabs have the page open

Each tab holds an event stream, and browsers normally allow six HTTP/1.1 connections per host. With six tabs open an answer stays on "Sending…" until a tab is closed. Found by reading the code in the review of #1 (kick bike bus); not reproduced.

## Done when

- An answer that can't be sent says so after a few seconds and can be retried.

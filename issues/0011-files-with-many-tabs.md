---
status: done
---

# Files don't load when six tabs have the page open

Each tab holds an event stream, and browsers normally allow six HTTP/1.1 connections per host. With six tabs open, attached files and pictures wait without a message. #6 (sending hangs when six tabs have the page open) settled this for actions only.

## Done when

- The number of open tabs doesn't matter: for example, one stream shared by all tabs.

Closed without doing (sweep 2026-12-26): nobody has hit it since #6.

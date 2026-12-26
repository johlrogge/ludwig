---
status: open
needs: [30]
roadmap: infra-approved
---

# Stage2 access may reach production hosts

Joakim, question 1238: of slice 1's loose ends only this one stays; the others need a misbehaving bws, ssh-add or systemd, and were closed.

2026-12-22: MDMA's stage2 access reuses the existing key `mdma_pi` (Joakim, question 191: "we will update the nodes with other keys later"). Until stage2 has a key of its own, with `restrict`, a session that reaches stage2 may reach every host that accepts `mdma_pi`, production too. A repo's `ssh` may list several keys, each bound to its own hosts, so stage2 can get its own key while production keeps `mdma_pi`.

Done when stage2 accepts a key of its own and not `mdma_pi`, and MDMA's `ssh` entry gives sessions only that key. The keys and the hosts are Joakim's to change; see also #53 (sessions' ssh has full sudo).

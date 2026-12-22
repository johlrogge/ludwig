---
status: open
needs: [30]
---

# Secrets: loose ends after slice 1

From the second review of slice 1 (2026-12-22); none reachable from a session, all need a misbehaving bws, ssh-add or systemd.

- `components/secrets/src/json.rs` `skip` recurses without a depth limit: output like `[[[[…` from bws could overflow the daemon's stack. Add a depth limit. (The byte cap is done: `program::call_with` refuses more than 1 MiB, 2026-12-22, #41.)
- `json.rs` `field` returns at the first match: truncated output and duplicate keys are accepted. Read to the end and refuse both.
- `systemd.rs`: if ssh-add times out after the agent got the key, the session starts until the queued stop lands; "stopped" is said when the stop is only queued; that path skips `trace.ask()`.
- The probe's agent-directory check counts an empty `SSH_AUTH_SOCK` as refused.
- `CallError::Failed.why` keeps a program's stderr in memory unwiped.

- 2026-12-22: MDMA's stage2 access reuses the existing key `mdma_pi` (Joakim, question 191: "we will update the nodes with other keys later"). Until stage2 has a key of its own, with `restrict`, a session that reaches stage2 may reach every host that accepts `mdma_pi`, production too.
- 2026-12-22: bws 1.0.0 refused Ludwig's config: a profile must name `server_base`. Ludwig names the US server; an account in Bitwarden's EU region needs it per repo.
- 2026-12-22: a repo's `ssh` may list several keys, each with its own hosts, so stage2 can get its own key while production keeps `mdma_pi`. ssh offers each host only its key (`IdentitiesOnly`), and the agent holds each with destination constraints, so it signs with a key only for ssh to that key's hosts (by host key). Side effect: every key, a single one too, now works only through OpenSSH's `ssh`; an SSH library that doesn't bind the session (MDMA's ssh MCP, probably) is refused. `restrict` and `from=` on each host remain the limit beyond that.

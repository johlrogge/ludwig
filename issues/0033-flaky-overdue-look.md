---
status: open
roadmap: reliable
---

# A test that fails now and then

`serve::tests::an_overdue_look_is_given_up_and_the_next_one_counts` failed once in a full `just test` on 2026-12-22 ("what it found is too old") and passed on five runs alone and on the re-run. Tests are deterministic (CLAUDE.md): find what depends on time or order, and make it not.

Since then (2026-12-23), on a loaded machine (load average 15 to 20): it failed 3 runs in 20, once with an nng `pthread_mutex_lock` abort. A minion's reading: with a zero timeout the look can be given up before it has read its turn.

A second one fails the same way, now and then: `doors::tests::every_listed_repo_has_a_private_door_that_a_restart_finds_again` ("another ludwig daemon is listening" on a temp socket). Both are in the `ludwig` binary's tests; both pass alone.

A third, 2026-12-26, at load average 19: `runner systemd::tests::a_real_socket_with_a_client_is_joined` (1 vs 0), once in five runs of `just test`; the nng abort came in three of the other four.

2026-12-26, #49's probe runs: `just probe-sandbox` stopped twice of four at "the daemon has no door on the network to try" (probe.rs `network`), before any check; the other two ran through. The daemon prints why its network door failed at start since 6ab8d94; nothing was printed, so the door likely opened and the probe's connect to it failed or came too soon.

2026-12-26, during #40: `secrets bws::tests::output_that_isnt_a_secret_is_refused` failed once with "Text file busy" (ETXTBSY: a script written and run at once while another test's fork held it open); passed on re-run.

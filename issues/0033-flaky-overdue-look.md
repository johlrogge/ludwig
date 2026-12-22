---
status: open
---

# A test that fails now and then

`serve::tests::an_overdue_look_is_given_up_and_the_next_one_counts` failed once in a full `just test` on 2026-12-22 ("what it found is too old") and passed on five runs alone and on the re-run. Tests are deterministic (CLAUDE.md): find what depends on time or order, and make it not.

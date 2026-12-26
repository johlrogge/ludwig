---
status: doing
roadmap: reliable
---

# Resuming a session can fail without a word

2026-12-22: hicli's first session ended at 15:32 after its first task. Two later starts from the page (15:32:50, 15:35:51) ended after 5 s with exit code 1, and the page said only that it failed. A start with a new conversation (`ludwig start hicli`, 15:38) runs. So `claude --continue` in the sandbox likely fails here, for a reason nobody can see: the session's terminal output is gone when dtach ends, and its home must not be opened.

Done when a session that ends at once leaves its last lines of output where the page can show them (kept outside its home, without secrets), so a failure says why; and when a resume that fails says so and offers a new conversation instead.

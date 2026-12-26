---
status: doing
roadmap: budget
---

# Watch the disk, and the repos that fill it

Joakim, 2026-12-22 (message 354): keeping track of disk usage is the coordinator's job, and Rust's incremental data fills the home. That day `/home` had 51 GB free of 324: 58 GB in merged worktrees of Ludwig's own agents, 85 GB in MDMA's `target/` (34 GB incremental).

Later that evening the root disk (118 GB, which holds `/nix`) ran full, 356 KB left, and every Nix build failed: the store was 82 GB, nearly all of it held by devenv shells across Joakim's projects, plus a 4 GB journal and a 4 GB pacman cache.

Done when the page shows free space on the disk with the repos' homes and checkouts, and on the one with `/nix`, and how much each repo's checkout and worktrees take (`target/` included), refreshed now and then, not on every view; a problem shows when free space falls under a threshold in `page.json` or similar; and the coordinator is told, so it can ask the biggest repo to clean up. Progress stays in memory; nothing here is a fact.

---
status: open
roadmap: reliable
---

# Ludwig sees what you can push

The operator (message 1827): "MDMA keeps not sending a message about pushing, it just waits for me to notice." Approved in question 1828 (in the daemon, not a client in the sandbox) and 1830 (the choices below). No agent is involved.

## What the operator gets

- A repo's card says what it has that its remote doesn't: `to push: develop +3, master +1, tag 0.69.1`, or `never pushed to origin`.
- "Waiting for you" gets one item per repo that has master/main, release/*, hotfix/* or tags to push, with the command to run: `git -C <path> push origin master 0.69.1`. It closes by itself when the next look finds nothing. develop ahead shows only on the card (1830 part 2).
- When a look finds that something the repo had to push is now on its remote (a branch's count went to 0, or a tag is now reachable from a remote ref, compared with the previous look), Ludwig sends that repo one message: "Pushed to origin: develop, master, tag 0.69.1." No reply wanted. Only for changes seen between two looks of the same daemon, in memory, no fact of its own; after a restart the first look tells nothing (operator, message 1831).
- The item warns when the repo's `.git` sets what a push obeys and a session can write: a `hooks/pre-push`, `core.sshCommand`, `remote.*.pushurl`, `url.*.insteadOf` / `pushInsteadOf` (1830 part 3).

## Design (architect, 2026-12-29)

- **Reading git:** take the box out of `components/checkouts/src/git.rs` as `pub struct GitBox` (`read(repo) -> OpenGit`, `OpenGit::ask(args, input)`: opens the `.git`, checks it, settles its settings, runs git with ENV and OVERRIDES). `GitCheckouts` keeps a `GitBox`; its behaviour and tests are unchanged. serve.rs gets a `fn boxer(path) -> Boxer` called twice (a `Boxer` is not Clone). Run `just probe-sandbox`, since box code moves.
- **New component `components/pushes`**: "what a repo has that its remote doesn't". A trait at the storage level, so the policy is the same code for real and in-memory git:
  - `Refs::list(repo) -> RefList` (heads with oid and `%(upstream)`, refs/remotes/*, tags peeled to commits, configured remotes, and what of the push-obeyed settings above is set);
  - `Refs::count(repo, tip, not, cap) -> usize` (commits reachable from tip and none of not, at most cap);
  - `Refs::tags(repo, from, not) -> Vec<name>` (tags reachable from one of from and none of not).
  - `GitRefs` on `GitBox`: `for-each-ref --format='%(refname)%00%(objectname)%00%(*objectname)%00%(upstream)' refs/heads refs/remotes refs/tags`; `rev-list --count --max-count=<cap> <tip> --not <oids…>`; `for-each-ref --format=%(refname:strip=2) --merged=<oid>… --no-merged=<oid>… refs/tags`. All on oids from one snapshot. Never fetch, never `ls-remote`.
  - `MemoryRefs`: a commit graph and refs per repo; walks the graph; counts its calls.
- **Policy, pure, `look(refs, repo, last) -> Seen`:**
  - Remote: `origin` if configured, else the only remote, else `NoRemote`. No ref under `refs/remotes/<remote>/` → `NeverPushed`.
  - Branches: local develop, main, master, release/*, hotfix/* (fixed git flow names). Upstream: `%(upstream)` if on the chosen remote, else `refs/remotes/<remote>/<same name>`, else the branch is new and counts against every ref of the remote. One `count` either way. Keep counts above 0; cap 1000, shown "+1000 or more".
  - Tags: `tags(from = watched local tips, not = every ref of the remote)`. A tag counts as pushed once its commit is reachable from a remote-tracking ref (1830 part 1 accepts that a branch pushed by hand without its tag hides the tag; Ludwig's command pushes both).
  - Unchanged `RefList` → return the last `Seen` without `count` or `tags`.
  - Names must pass `checkouts::Branch` (shell-safe); a name that fails goes into `refused`, shown as a problem, never dropped silently.
  - `Unpushed = NoRemote | NeverPushed{remote} | Read{remote, branches: Vec<Ahead{branch, by: Exact(n)|AtLeast(cap), new}>, tags, refused}`, with `text()` and `command(dir)`.
- **Hub, in memory like disks.rs:** `components/hub/src/pushes.rs`: `Pushes { listed, looks: Unread | Read(Seen) | Failed(why) }`; `Hub::with_pushes(impl Refs)`, `refresh_pushes`, `give_up_refresh_pushes`, as `refresh_issues` does (list under the lock, read outside it, take in with a turn). A failed look is a problem "cannot tell what <repo> has to push: <why>"; the old result is dropped.
- **Page:** `View.pushes: Push[]` beside the bus items, like `View.runs`: drawn in "Waiting for you", counted in the title. `Push { repo, color, text, command, warning: string | null }`. `Deck.toPush: string | null`. The command is `git -C <quoted path> push <remote> <branches…> <tags…>` with the path from repos.json (move `quoted` out of view.rs to share it), no env prefix: the operator runs it himself.
- **serve.rs:** `look_at_pushes` through `look_while_watched`, every 10 s, the same OVERDUE give-up: only while the page is open.

Left out: behind or diverged branches, other remotes, commit subjects, a copy button, putting an item off, a waiting item for never-pushed repos, `gitflow.*` settings.

Done when: the operator sees on the page what MDMA has to push without asking, and the item goes once he has pushed; memory tests cover the cases above and git tests run the same on a real repo with a local bare origin; `just verify` passes with the new item and deck line in the sample.

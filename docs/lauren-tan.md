# Lauren Tan's recommendations, and how Ludwig's workflow compares

Asked by Joakim, 2026-12-29 (message 1744). Researched from primary sources where they could be read; see "Sources and limits" at the end.

Lauren Tan (@poteto; React Compiler core team, formerly Netflix, Meta and Cursor, now xAI) has put her method into **pstack**, a skill pack whose guide sits in `cursor/plugins` and which she was still committing to on 2026-12-04. Her talk "All Code Is Slop (Except Mine)" (AI Engineer CODE, Nov 2026) gives the reasons behind it.

## 1. Her main takes

Chapters of the pstack guide are linked through its index, which lists them; only chapter 07's own address was confirmed.

1. **Earn trust before you parallelize.** More agents pay off only once one agent does acceptable work while nobody watches; before that, "automating that loop just produces more slop". A loop goes unattended only when four things hold: you know what good looks like, the agent has your tools, every stage has checks that can stop it, and you have read transcripts and turned repeated failures into checks. ([guide, ch. 07](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/07-overnight.md), [talk](https://www.youtube.com/watch?v=O_zcc6Xl12g))
2. **Fix the environment, not the prompt.** Correct a mistake in the strongest place that can hold it: architecture that makes it impossible, then a type, a lint or CI check whose error names the fix, then a test, and a rule last, because "Nothing fails when an agent skips a rule." A mistake qualifies once it has happened twice, and the new check must fail on that real past mistake. "Human review doesn't count as a fix." ([guide, ch. 09](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md), [guide, ch. 08](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md))
3. **Keep the code clean, because agents copy what they see.** Ban patterns that need nuance with a lint, then clean out the old ones; her examples are `useEffect` in product code, nearly all comments (they go stale and agents use them as excuses), and imports across a process boundary. ([talk](https://www.youtube.com/watch?v=O_zcc6Xl12g), [guide, ch. 05](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md))
4. **Give a goal and a checkable done condition, not a how.** State the goal, a proof that can pass or fail, what you know and the real constraints; hold back your theory of the cause, and have the agent restate the problem first: "A misreading shows up in the restatement, before any code exists." ([guide README](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md), [guide, ch. 02](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md))
5. **Plan through code; never take the first design.** "The best spec is code": settle open questions with runnable prototypes, compared by screenshots, videos or timings; write the caller's README first for shared code; only then plan small PRs that can each be verified. Reviewing a plan with no code behind it "invents risks that will never happen". pstack has no planning skill, on purpose. ([guide, ch. 04](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md), [README](https://github.com/cursor/plugins/blob/main/pstack/README.md))
6. **Isolated parallel subagents, to compare designs and spread checks.** `/arena` gives several agents the same brief in their own worktrees and has a judge from another vendor score them, then grafts the best parts together; `/swarm` splits independent work; never two agents in one worktree. ([guide, ch. 04](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md))
7. **Verification is where the tokens go, and humans review its artifacts.** Ask for proof you can inspect (a test that fails then passes, a video, a trace, a screenshot): "An artifact beats a plausible explanation"; "A build proves it compiles." Build a committed verification skill or control CLI per project, and audit it. Review has "shrunk into looking at verification artifacts". ([guide, ch. 06](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md))
8. **The author never judges its own change.** A fresh agent verifies each PR before it lands; PRs are small and stacked; an agent tends conflicts, review threads and CI but **never merges**: that stays human. `/interrogate` keeps only review findings that a rerun proves. ([guide, ch. 06](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md))
9. **Unattended runs get an overnight contract and a decision log.** Goal, a finish check the agent runs each iteration ("done means zero old callers"; "a duration is not a finish condition"), an isolated worktree, pre-approved permissions, an escape hatch; "One change, one check, one log row"; in the morning, read the log's Attention section first. ([guide, ch. 07](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/07-overnight.md))
10. **Vet every number.** Name what limits it, tuned builds on both sides, medians and ranges; warm caches "can fake a speedup". ([guide, ch. 06](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md))
11. **Steer with short principle names.** 24 named principles ("Attack the Premise", "Subtract Before You Add", "Prove It Works", "Guard the Context Window", "Encode Lessons in Structure", …) make one-line redirects possible. ([guide, ch. 08](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md))
12. **Grow the setup slowly, and test changes to it.** "Start smaller than you think"; a new skill only after the same failure twice; a skill edit is an experiment, judged blind; `/no-prose` turns enforceable claims into code and deletes prose that changes nothing. ([guide, ch. 09](https://github.com/cursor/plugins/blob/main/pstack/docs/guide/README.md))

The picture behind them, from the talk: an **inverse pyramid**, with deterministic code (API design, types, lints, compilers, tests) at the base, verification in the middle, and prose (rules, skills, agent files) the thin top.

## 2. Gap analysis

Ludwig today: a daemon and page; per-repo sandboxed sessions; a coordinator per repo with four agents (product-owner, architect, minion in its own worktree, reviewer); `CLAUDE.md` and the guide as standing rules; local issues tied to a roadmap; `just check/test/lint`; Joakim approves plans, holes in the sandbox, pushes and releases.

| Her take | Ludwig today | Gap |
|---|---|---|
| 1. Trust before parallel | Repos run unattended, several at once, from day one; a new repo's first task is a full onboarding. Nobody reads transcripts systematically. | **Large.** Autonomy is granted by the onboarding, not earned by evidence. |
| 2. Fix the environment | Rules are prose: ~220 lines of CLAUDE.md, template and guide, plus agent files. Some are enforced (sandbox, `git push` denied, `ludwig issues` checks the format, the Stop hook keeps the inbox), most are not ("never report an error as success", "one fold per concept", issue status kept true). Corrections today become new guide text (today's issue transparency and disk rules are examples). | **Large.** We fix by adding prose, the weakest level, and have no "twice → check" habit. |
| 3. Clean code, banned patterns | Clippy and `deno lint` with defaults; no project lints for our own rules. | Medium. |
| 4. Goal and done condition | Briefs are self-contained (goal, files, ruled out, how to verify); issues say "what done looks like". | Small. Missing: the restatement step, and a done condition that is a runnable check rather than prose. |
| 5. Plan through code | Plans first, on paper: architect designs, Joakim approves a written plan, then a minion builds. | **A real disagreement**, not only a gap: our plan-approval is Joakim's control point. Her point stands for open technical questions, where we approve prose that a prototype would settle. |
| 6. Isolated parallel agents | Minions in their own worktrees; one design per question. | Small for isolation; no design arena (by choice, cost). |
| 7. Verification artifacts | Proof is `just check/test/lint` green, plus the reviewer reading the diff. Joakim's hand checks (stage2, the page) are the real artifact checks, done by him. `ludwig show` exists but is rarely used for proof. No per-repo verification CLI or skill, except MDMA's console and probe. | **Large.** We prove that it builds and the tests pass, and Joakim does the looking. |
| 8. Author never judges; humans merge | Reviewer is a fresh agent (good), but it reads the diff instead of rerunning proof; repos merge into develop themselves; Joakim pushes. | Medium. Our human gate is the push, not the merge; acceptable if verification gets stronger. |
| 9. Overnight contract, decision log | Tasks have goals; no finish check run per iteration, no decision log; progress lives in messages. | Medium. Matters once runs go overnight (the budget window shows they do). |
| 10. Vet numbers | MDMA's perf work reports numbers without a checklist. | Small, MDMA-specific. |
| 11. Principle names | Rules are sentences, not named; corrections are written out each time. | Small. |
| 12. Grow slowly, test changes | Guide and template change often, untested; changes reach every repo at the next restart. | Medium. |

What we already do that she recommends: worktree isolation, fresh-agent review, a human gate before anything leaves the machine, self-contained briefs, small vertical slices, and a sandbox that turns "don't touch X" from prose into structure (her level 1, done well).

## 3. A ladder

Each rung is usable on its own and makes the next one cheaper. Bottom first.

1. **Correction → check, as a rule of the coordinator's own.** When Joakim corrects a repo for the second time on the same thing, the fix is a check (a `just` recipe, a lint, a test, a Ludwig check) and not a guide line; the check must fail on the real past mistake. Start with today's: issue status that isn't true (`ludwig issues` can flag a `doing` issue with no branch or session working on it), and roadmap ties (already checked). Cost: low. Lets: corrections stop recurring.
2. **Prove it with an artifact.** Briefs and the reviewer ask for proof that can be inspected: a test that failed before and passes after, command output, a screenshot via `ludwig show`. "Green" is not proof of behaviour. The reviewer reruns the proof, not only reads the diff. Cost: low, agent files and template. Lets: Joakim reviews evidence, not claims.
3. **A verification recipe per repo.** `just verify` drives the real thing: the page in a headless browser for Ludwig (today's wide-column bug would have been caught), the console for MDMA, the CLI for hicli and mikado-test. Cost: medium, one per repo, on its roadmap. Lets: agents check their own work the way Joakim would.
4. **Prune the prose.** Go through CLAUDE.md, the template and the guide: what a check now enforces goes, what changes nothing goes, what remains gets a short name to steer by. Cost: low once rungs 1–3 exist. Lets: shorter context, fewer ignored rules.
5. **Prototype before approving a plan, for open technical questions.** When the architect's design hinges on an unknown, a minion builds the throwaway options first and the plan Joakim approves shows what they found. Plan approval stays. Cost: medium per use. Lets: fewer plans that meet reality badly.
6. **Earned autonomy.** A new repo starts supervised: small tasks, Joakim reads its first transcripts (or a reviewer summarizes them), and it gets longer unattended runs as its checks and verify recipe come up. The page could show each repo's level. Cost: medium (a little Ludwig work). Lets: new repos stop costing a day of corrections.
7. **Overnight contract and decision log, for long runs.** A task meant to run unattended carries a finish check and writes one log row per iteration; the page shows the Attention rows first. Cost: medium (Ludwig work: the log is progress, so in memory or a file, not facts). Lets: the budget window is used without morning surprises.
8. **Test changes to the guide and template.** A change to standing rules is tried on one repo, or judged blind against the old text on a recorded task, before it reaches all. Cost: higher; last on purpose.

Suggested start: rungs 1 and 2 now, as changes to the guide, template and agent files (one Ludwig slice); rung 3 as one issue on each repo's roadmap, Ludwig first.

## Sources and limits

- Read: the pstack [README](https://github.com/cursor/plugins/blob/main/pstack/README.md) and guide chapters 02 and 04–10 (no byline; attributed to her because she authored the pstack commits, the latest 2026-12-04); her GitHub profile; [no.lol](https://www.no.lol/) (identity only).
- Talk "All Code Is Slop (Except Mine)": content read only in an auto-generated, partly garbled transcript (secondary). Talk "How I Shipped 2000 PRs Last Month": title only.
- Not read: her X posts and X Articles, which are most of her late-2026 writing (x.com refused automated reading), and her interviews (Matt Pocock Q&A, Latent Space). Titles known: "Coding is dead, long live Coding", "The Complete Guide to pstack Pt. 2", "Vocabulary is capability". If they matter, Joakim could paste one, and this document gets a second pass.
- PR counts vary across sources (2,000 to 3,000 a month) and are left out.

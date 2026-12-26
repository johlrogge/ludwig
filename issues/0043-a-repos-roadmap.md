---
status: doing
needs: [12]
---

# A repo's roadmap on the page, with its issues under it

Joakim, 2026-12-23 (question 590): "Glenn C's roadmap for each repo should be expandable for each repo in the overview. That will give a structure to all the many issues. If issues could be tied to sections of the plan as well and Glenn C should be quite ruthless in scoping out issues. The theory: if it is important it will come back. Huge backlogs create more anxiety than value. And Glenn C's job is to keep it tight and focused on releasing incremental value. Every repo should have its Glenn C (product owner)."

Glenn C is his name for a repo's product owner (`.claude/agents/product-owner.md`), which already reads `ROADMAP.md` if there is one.

## Done when

- Every repo can have a `ROADMAP.md` that its product owner keeps, in sections the page can name.
- An issue can name the roadmap section it serves, in its front matter.
- The overview shows each repo's roadmap folded; unfolded, its sections in order, each with its issues and how many are done.
- An issue that names no section, or a section that doesn't exist, shows as such: a hint for the product owner to tie it or close it.
- The product owner is ruthless: an issue that serves no section of the roadmap is closed with a line saying why, not kept. The agent's text says so, the same in every repo.

## To settle in the plan

- The roadmap's format: headings with a stable name, so that renaming a heading doesn't orphan issues.
- What closing an issue for scope is: `status: done` with a reason, or a status of its own (`dropped`), so that the page can count it apart.
- Whether the roadmap is read from the repo like `issues/` (a source, not facts), as #39 (a repo's goals) reads its goals.
- How it sits next to #39's goal tree on the deck.
- Multi-part questions (#12) make the product owner's interviews one form, so this comes after them.

---
status: done
---

# Make the view layer the first repo Ludwig manages

The TypeScript view layer from #1 (kick bike bus) becomes a project of its own, with its own vision, kickoff, architect, product-owner, minion and reviewer, in its own devenv. Decided by Joakim on 2026-12-21. It is called **utsikt** (Swedish for a view) and lives in `~/projects/utsikt`. Its coordinator is the first agent that Ludwig's coordinator talks to, see #9 (sessions talk to each other).

## Done when

- The repo exists, set up through #4 (bootstrap a repo), with a `VISION.md` drawn out of Joakim.
- `view.ts`, `reconcile.ts`, `app.ts` and their tests have moved there. Ludwig uses them from there. It has them as marked copies of a release, which nobody edits here: approved by Joakim on 2026-12-21.
- A change that Ludwig needs is asked for over the bus, made by that repo's agents, and taken into use here.

## Notes

- The three files import nothing from Ludwig's page. `state.ts`, `effects.ts` and `page.ts` stay here.
- Prior art and Joakim's earlier decisions: ADR-068 in MDMA. No JSX, views as data, typed.
- MDMA's console is the likely second user.

## Taking a new release into use

Files that start with `// Copied from utsikt` are changed in utsikt, never here: ask for the change with `ludwig ask --to utsikt`. A new release, from the repo root in the devenv shell:

    just --justfile ~/projects/utsikt/justfile install <tag> components/page/web

## Vision, in Joakim's words

- **Who it is for** (2026-12-21): "It is for me first and foremost. I would like it to be usable by others but first scratch my own itch."
- **Its next users** (2026-12-21): "mdma console is the next client, maybe also mdma beacon."
- **Why, and what it should feel like** (2026-12-21): "It needs to be tiny, and easy to reason about. I didn't really like the event centric way of knockout.js and I don't really like magic strings as templates."
- **What it is not, and what it is** (2026-12-21): "no npm no bundler, no serverside, no big component collection. It should be the neural system of the web page making it easy to make consistent UX with high levels of AI assisted tailored code."

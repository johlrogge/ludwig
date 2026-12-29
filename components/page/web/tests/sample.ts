import type {
  Deck,
  Item,
  Managed,
  Part,
  Run,
  Stage,
  View,
} from "../src/api.ts";
import {
  type Action,
  initWith,
  NO_DRAFTS,
  type State,
  update,
} from "../src/state.ts";
import json from "./view.json" with { type: "json" };

/** The sample both sides test against: question 3 and document 5 wait, 4 is put off. */
export const sample = json as View;

export const question = (id: number): Item => ({
  kind: "question",
  id,
  session: "mdma",
  color: "sky",
  proven: true,
  at: "21 Dec 12:04",
  text: `Question ${id}`,
  files: [],
  issue: null,
  inParts: false,
  parts: [onePart()],
});

/** The one part of a question that has no parts of its own, with these options. */
export function onePart(options: readonly string[] = []): Part {
  return {
    part: 1,
    text: null,
    options,
    answer: null,
    answeredAt: null,
    draft: null,
    amended: null,
    amendable: false,
  };
}

/** A part of a question in several, open unless it has an answer. */
export function part(
  n: number,
  change: Partial<Part> = {},
): Part {
  return {
    part: n,
    text: `Part ${n}?`,
    options: [],
    answer: null,
    answeredAt: null,
    draft: null,
    amended: null,
    amendable: false,
    ...change,
  };
}

/**
 * The sample with these items, and no runs to answer, messages, managed repos, decks or
 * devices.
 */
export const withItems = (
  waiting: readonly Item[],
  later: readonly Item[] = [],
): View => ({
  ...sample,
  waiting,
  later,
  runs: [],
  pushes: [],
  messages: [],
  managed: [],
  decks: [],
  devices: [],
});

export const running = (
  since: string,
  memory = "1.2 GB",
  id = `run of ${since}`,
): Extract<Run, { state: "running" }> => ({
  state: "running",
  id,
  since,
  memory,
  processes: 14,
  join: "ludwig join utsikt",
  isolated: true,
});

/** The sample where these runs are all that is managed, of listed repos if not told. */
export const withRuns = (
  runs: Readonly<Record<string, Run>>,
  change: Partial<Managed> = {},
): View => ({
  ...sample,
  managed: Object.entries(runs).map(([name, run]) => ({
    name,
    dir: `/projects/${name}`,
    limit: "8 GB",
    listed: true,
    stale: false,
    run,
    disk: null,
    ...change,
  })),
});

/** The version of the page in the tests. */
export const VERSION = "a";

/** The start of a page without drafts. */
export const init = initWith(VERSION, NO_DRAFTS, "auto");

/** The state after the actions, from the start. */
export const after = (...actions: Action[]): State =>
  actions.reduce((state, action) => update(state, action).state, init.state);

/** The sample where beacon's card for this issue is at this stage. */
export const withStage = (issue: number, stage: Stage): View => ({
  ...sample,
  decks: sample.decks.map((deck) =>
    deck.repo === "beacon" && deck.issues.state === "read"
      ? {
        ...deck,
        issues: {
          ...deck.issues,
          cards: deck.issues.cards.map((card) =>
            card.number === issue ? { ...card, stage } : card
          ),
        },
      }
      : deck
  ),
});

/** The sample with only this deck, made from beacon's. */
export const withDeck = (change: Partial<Deck>): View => ({
  ...sample,
  decks: sample.decks
    .filter(({ repo }) => repo === "beacon")
    .map((deck) => ({ ...deck, ...change })),
});

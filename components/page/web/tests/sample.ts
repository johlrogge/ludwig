import type { Item, View } from "../src/api.ts";
import { type Action, init, type State, update } from "../src/state.ts";
import json from "./view.json" with { type: "json" };

/** The sample both sides test against: question 3 and document 5 wait, 4 is put off. */
export const sample = json as View;

export const question = (id: number): Item => ({
  kind: "question",
  id,
  session: "mdma",
  at: "21 Dec 12:04",
  text: `Question ${id}`,
  files: [],
});

/** The sample with these items, and no messages. */
export const withItems = (
  waiting: readonly Item[],
  later: readonly Item[] = [],
): View => ({ ...sample, waiting, later, messages: [] });

/** The state after the actions, from the start. */
export const after = (...actions: Action[]): State =>
  actions.reduce((state, action) => update(state, action).state, init.state);

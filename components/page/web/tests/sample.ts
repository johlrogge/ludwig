import type { Question, View } from "../src/api.ts";
import { type Action, init, type State, update } from "../src/state.ts";
import json from "./view.json" with { type: "json" };

/** The sample both sides test against. Its open question has id 3. */
export const sample = json as View;

export const question = (id: number): Question => ({
  id,
  session: "mdma",
  at: "21 Dec 12:04",
  text: `Question ${id}`,
});

export const withQuestions = (...questions: Question[]): View => ({
  ...sample,
  questions,
});

/** The state after the actions, from the start. */
export const after = (...actions: Action[]): State =>
  actions.reduce((state, action) => update(state, action).state, init.state);

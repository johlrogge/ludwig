import type { Item, Managed, Run, View } from "../src/api.ts";
import { type Action, init, type State, update } from "../src/state.ts";
import json from "./view.json" with { type: "json" };

/** The sample both sides test against: question 3 and document 5 wait, 4 is put off. */
export const sample = json as View;

export const question = (id: number): Item => ({
  kind: "question",
  id,
  session: "mdma",
  proven: true,
  at: "21 Dec 12:04",
  text: `Question ${id}`,
  files: [],
  issue: null,
});

/** The sample with these items, and no messages or managed repos. */
export const withItems = (
  waiting: readonly Item[],
  later: readonly Item[] = [],
): View => ({ ...sample, waiting, later, messages: [], managed: [] });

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
    ...change,
  })),
});

/** The state after the actions, from the start. */
export const after = (...actions: Action[]): State =>
  actions.reduce((state, action) => update(state, action).state, init.state);

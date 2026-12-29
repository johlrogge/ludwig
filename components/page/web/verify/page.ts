// The page as `just verify` renders it in a browser: the page tests' sample, with no
// daemon behind it. Effects are dropped, so nothing is fetched.

import { start } from "../src/app.ts";
import type { Message } from "../src/api.ts";
import { page } from "../src/page.ts";
import { renderer } from "../src/reconcile.ts";
import { type Action, update } from "../src/state.ts";
import { init, sample } from "../tests/sample.ts";

/** Markdown with a verbatim line far longer than any column, as on 2026-12-28. */
const LONG = [
  "The build fails with:",
  "",
  "```",
  `error[E0308]: mismatched types ${
    "--> components/page/src/lib.rs:42:7 ".repeat(8)
  }`,
  "```",
  "",
  `And inline: \`${"a_very_long_identifier_".repeat(10)}\``,
].join("\n");

/** Ends the first of these with the long lines. */
const longFirst = <T extends { readonly text: string }>(
  [first, ...rest]: readonly T[],
): T[] =>
  first === undefined
    ? []
    : [{ ...first, text: `${first.text}\n\n${LONG}` }, ...rest];

/** A message of its own, with nothing but the long lines and a question. */
const longLine: Message = {
  id: 99,
  from: "utsikt",
  ludwig: false,
  to: "ludwig",
  color: "sky",
  at: "28 Dec 21:40",
  text: LONG,
  files: [],
  taken: false,
  open: true,
  reply: null,
  proven: true,
  issue: null,
};

const view = {
  ...sample,
  waiting: longFirst(sample.waiting),
  later: longFirst(sample.later),
  messages: [longLine, ...longFirst(sample.messages)],
};

/** Every repo's issues, goals and roadmap unfolded, so that all of it is laid out. */
const repos = new Set(
  [...sample.managed, ...sample.decks].map((r) =>
    "name" in r ? r.name : r.repo
  ),
);
const unfolded: Action[] = [...repos].flatMap((repo) => [
  { type: "issuesUnfolded", repo, open: true },
  { type: "goalsUnfolded", repo, open: true },
  { type: "roadmapUnfolded", repo, open: true },
]);

const root = document.getElementById("app")!;
const dispatch = start({ init, update, view: page }, {
  mount: (dispatch) => {
    const render = renderer<Action>(root, document, dispatch);
    return ({ title, body }) => {
      document.title = title;
      render(body);
    };
  },
  run: () => {},
  schedule: (draw) => draw(),
});
[{ type: "view", view } as Action, ...unfolded].forEach(dispatch);
document.documentElement.dataset.rendered = "yes";

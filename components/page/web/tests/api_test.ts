import assert from "node:assert/strict";
import type { View } from "../src/api.ts";
import sample from "./view.json" with { type: "json" };

/**
 * JSON imports widen "question" to string, so kinds, states, colors and a deck's session
 * are checked at run time.
 */
type Widened<T> = T extends readonly (infer E)[] ? readonly Widened<E>[]
  : T extends object ? {
      [K in keyof T]: K extends "kind" | "state" | "session" ? string
        : K extends "color" ? string | null
        : Widened<T[K]>;
    }
  : T;

Deno.test("the sample view has the shape the page expects", () => {
  const {
    waiting,
    later,
    history,
    messages,
    managed,
    sessions,
    decks,
    runs,
    pushes,
  }: Widened<View> = sample;
  const items = [...waiting, ...later];
  const files = [...items, ...history, ...messages]
    .flatMap((entry) => entry.files);
  const kinds = (of: readonly { kind: string }[]) =>
    [...new Set(of.map(({ kind }) => kind))].sort();
  assert.deepEqual(kinds(items), ["document", "question"]);
  assert.deepEqual(kinds(history), ["document", "question", "status"]);
  assert.deepEqual(kinds(files), ["picture", "text"]);
  assert.deepEqual(
    managed.map(({ run }) => run.state),
    ["running", "stopped", "failed", "unknown", "leftBehind", "running"],
  );
  assert.deepEqual(
    managed.map(({ listed, stale }) => [listed, stale]),
    [
      [true, false],
      [true, true],
      [true, false],
      [true, false],
      [true, false],
      [false, false],
    ],
  );
  assert.deepEqual(
    sessions.map(({ activity, lastSeen }) => [activity.state, lastSeen]),
    [
      ["working", "21 Dec 12:12"],
      ["waiting", "21 Dec 12:09"],
      ["unknown", null],
      ["idle", null],
      ["ended", "21 Dec 12:00"],
    ],
  );
  assert.deepEqual(
    decks.map(({ repo, session, issues }) => [repo, session, issues.state]),
    [
      ["ludwig", "runs", "read"],
      ["utsikt", "runs", "read"],
      ["mdma", "runs", "none"],
      ["beacon", "none", "read"],
      ["kiosk", "unknown", "bad"],
    ],
  );
  assert.deepEqual(
    decks.map(({ toPush }) => toPush),
    [
      null,
      null,
      "to push: develop +3, master +1, tag 0.69.1",
      "never pushed to origin",
      null,
    ],
  );
  assert.deepEqual(
    pushes.map(({ repo, warning }) => [repo, warning !== null]),
    [["mdma", true]],
    "one push waits, with a warning",
  );
  assert.deepEqual(
    decks.map(({ roadmap }) => roadmap.state),
    ["read", "none", "none", "none", "bad"],
  );
  const beacon = decks[3]?.issues;
  assert.deepEqual(
    beacon && "cards" in beacon ? beacon.cards.map(({ stage }) => stage) : [],
    [
      { state: "doing", session: "none", stale: true },
      { state: "handed", message: 10, taken: false },
      { state: "waiting" },
    ],
  );
  assert.deepEqual(
    decks.map(({ onIssues }) =>
      onIssues.map(({ number, stale }) => [number, stale])
    ),
    [[[13, false]], [], [], [[1, true]], []],
    "ludwig's session names #13; nobody names beacon's #1",
  );
  const needs = decks.flatMap(({ issues }) =>
    "cards" in issues ? issues.cards.flatMap(({ needs }) => needs) : []
  );
  assert.deepEqual(
    [...new Set(needs.map(({ state }) => state))].sort(),
    ["done", "open", "unknown"],
  );
  assert.deepEqual(
    decks.map(({ color }) => color),
    ["amber", "teal", "sky", "red", "violet"],
  );
  assert.deepEqual(
    messages.map(({ from, color }) => from === null ? color : "listed"),
    messages.map(({ from }) => from === null ? null : "listed"),
  );
  assert.deepEqual(
    decks.map(({ ssh }) => ssh),
    [[], [], ["admin@mdma-stage2.local"], [], []],
  );
  assert.deepEqual(
    decks.map(({ blocked }) => blocked?.issue ?? blocked),
    [13, null, null, null, null],
  );
  const cards = decks.flatMap(({ issues }) =>
    "cards" in issues ? issues.cards : []
  );
  assert.deepEqual(
    cards.filter(({ blocked }) => blocked !== null).map(({ number }) => number),
    [13],
  );
  assert.deepEqual(cards[0]?.blocked, decks[0]?.blocked);
  assert.deepEqual(decks[0]?.blocked?.waits, {
    kind: "held",
    awaited: [
      { id: 3, kind: "question" },
      { id: 5, kind: "document" },
      { id: 11, kind: "question" },
    ],
  });
  assert.deepEqual(
    decks.map(({ runs }) => runs.map(({ id, stage }) => [id, stage.state])),
    [[[2, "waiting"], [1, "exited"]], [], [], [], []],
  );
  assert.deepEqual(
    runs.map(({ id, repo, argv }) => [id, repo, argv.join(" ")]),
    [[2, "ludwig", "/nix/store/abc-gh/bin/gh run view 4021"]],
  );
  const parts = [...items, ...history].flatMap((entry) =>
    entry.parts.map(({ answer, amended, amendable }) => ({
      id: entry.id,
      answered: answer !== null,
      amended: amended && [amended.was.length, amended.notice],
      amendable,
    }))
  );
  assert.ok(
    parts.every(({ answered, amendable }) => answered || !amendable),
    "only an answer can be amended",
  );
  assert.deepEqual(
    parts.filter(({ amended }) => amended !== null),
    [{ id: 12, answered: true, amended: [1, 13], amendable: true }],
  );
  assert.ok(messages.some(({ id }) => id === 13), "its notice is a message");
});

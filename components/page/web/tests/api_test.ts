import assert from "node:assert/strict";
import type { View } from "../src/api.ts";
import sample from "./view.json" with { type: "json" };

/** JSON imports widen "question" to string, so kinds and states are checked at run time. */
type Widened<T> = T extends readonly (infer E)[] ? readonly Widened<E>[]
  : T extends object
    ? { [K in keyof T]: K extends "kind" | "state" ? string : Widened<T[K]> }
  : T;

Deno.test("the sample view has the shape the page expects", () => {
  const { waiting, later, history, messages, managed }: Widened<View> = sample;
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
});

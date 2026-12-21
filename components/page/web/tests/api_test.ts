import assert from "node:assert/strict";
import type { FileLink, HistoryEntry, Item, View } from "../src/api.ts";
import sample from "./view.json" with { type: "json" };

/** JSON imports widen "question" to string, so the kinds are checked at run time. */
type Widened<T> = T extends { kind: string }
  ? { [K in keyof T]: K extends "kind" ? string : Widened<T[K]> }
  : T extends readonly (infer E)[] ? readonly Widened<E>[]
  : T;

Deno.test("the sample view has the shape the page expects", () => {
  const items: readonly Widened<Item>[] = [...sample.waiting, ...sample.later];
  const history: readonly Widened<HistoryEntry>[] = sample.history;
  const _rest: Omit<View, "waiting" | "later" | "history"> = sample;
  const files: readonly Widened<FileLink>[] = [...items, ...history]
    .flatMap((entry) => entry.files);
  const kinds = (of: readonly { kind: string }[]) =>
    [...new Set(of.map(({ kind }) => kind))].sort();
  assert.deepEqual(kinds(items), ["document", "question"]);
  assert.deepEqual(kinds(history), ["document", "question", "status"]);
  assert.deepEqual(kinds(files), ["picture", "text"]);
});

import type { View } from "../src/api.ts";
import sample from "./view.json" with { type: "json" };

// JSON imports widen "status" to string, so the kinds are checked at run time.
Deno.test("the sample view has the shape the page expects", () => {
  const kinds = sample.history.map((entry) => entry.kind);
  if (kinds.join() !== "status,answered") throw new Error(kinds.join());
  const _view: Omit<View, "history"> = sample;
});

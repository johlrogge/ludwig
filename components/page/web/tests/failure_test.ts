import assert from "node:assert/strict";
import { start } from "../src/app.ts";
import { FAILED, reporter } from "../src/failure.ts";
import { page } from "../src/page.ts";
import { renderer } from "../src/reconcile.ts";
import { type Action, type State, update } from "../src/state.ts";
import { FakeDocument } from "./dom.ts";
import { init, sample, withItems } from "./sample.ts";

Deno.test("a view that throws keeps the last page and shows the line", () => {
  const doc = new FakeDocument();
  const root = doc.createElement("main");
  const line = { textContent: null as string | null, hidden: true };
  const logged: unknown[] = [];
  const broken = new Error("view broke");
  let failing = false;
  const view = (state: State) => {
    if (failing) throw broken;
    return page(state);
  };
  const dispatch = start({ init, update, view }, {
    mount: (dispatch) => {
      const render = renderer<Action>(root, doc, dispatch);
      return ({ body }) => render(body);
    },
    run: () => {},
    schedule: (draw) => draw(),
    report: reporter(line, (error) => logged.push(error)),
  });
  dispatch({ type: "view", view: sample });
  const last = root.text;
  assert.equal(line.hidden, true);

  failing = true;
  dispatch({ type: "view", view: withItems([]) });

  assert.equal(root.text, last);
  assert.equal(line.hidden, false);
  assert.equal(line.textContent, FAILED);
  assert.deepEqual(logged, [broken]);
});

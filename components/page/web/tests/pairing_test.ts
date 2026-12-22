import assert from "node:assert/strict";
import { start } from "../src/app.ts";
import {
  init,
  type PairAction,
  type PairEffect,
  type PairScreen,
  runner,
  update,
  view,
} from "../src/pairing.ts";
import { renderer } from "../src/reconcile.ts";
import { FakeDocument, type FakeElement } from "./dom.ts";

function open(hash: string) {
  const doc = new FakeDocument();
  const root = doc.createElement("main");
  const effects: PairEffect[] = [];
  const dispatch = start({ init: init(hash), update, view }, {
    mount: (dispatch) => {
      const render = renderer<PairAction>(root, doc, dispatch);
      return ({ body }: PairScreen) => render(body);
    },
    run: (effect) => effects.push(effect),
    schedule: (draw) => draw(),
  });
  return { root, effects, dispatch };
}

const field = (root: FakeElement, name: string) =>
  root.all("input").find((input) => input.name === name)!;
const pairButton = (root: FakeElement) => root.all("button")[0]!;

Deno.test("the code comes from the link, and a name is needed to pair", () => {
  const { root, effects, dispatch } = open("#AAAQEAYE");
  assert.equal(field(root, "code").value, "AAAQEAYE");
  assert.notEqual(pairButton(root).getAttribute("disabled"), null);
  field(root, "name").type(" Phone ");
  pairButton(root).fire("click");
  assert.deepEqual(effects, [{
    type: "send",
    body: { code: "AAAQEAYE", name: "Phone" },
  }]);
  assert.equal(pairButton(root).text, "Pairing…");
  pairButton(root).fire("click");
  assert.equal(effects.length, 1, "sent once");

  dispatch({ type: "failed", error: "that is not the code" });
  assert.match(root.text, /that is not the code/);
  field(root, "code").type("aaaq eaye");
  field(root, "name").fire("keydown", { key: "Enter" });
  assert.deepEqual(effects.at(-1), {
    type: "send",
    body: { code: "aaaq eaye", name: "Phone" },
  });
  dispatch({ type: "paired" });
  assert.deepEqual(effects.at(-1), { type: "enter" });
});

Deno.test("pairing posts the code and says why it failed", async () => {
  const pairing = (response: Response | null) =>
    new Promise<PairAction>((resolve) =>
      runner({
        fetch: (url, init) => {
          assert.equal(url, "/pair");
          assert.equal(init.method, "POST");
          assert.equal(init.body, '{"code":"AAAQEAYE","name":"Phone"}');
          return response === null
            ? Promise.reject(new TypeError("offline"))
            : Promise.resolve(response);
        },
        enter: () => assert.fail("not expected"),
      })({
        type: "send",
        body: { code: "AAAQEAYE", name: "Phone" },
      }, resolve)
    );
  assert.deepEqual(await pairing(new Response(null, { status: 204 })), {
    type: "paired",
  });
  const gone = '{"error":"the code has expired"}';
  assert.deepEqual(await pairing(new Response(gone, { status: 410 })), {
    type: "failed",
    error: "the code has expired",
  });
  assert.deepEqual(await pairing(new Response("<html>", { status: 502 })), {
    type: "failed",
    error: "The daemon replied with HTTP 502.",
  });
  assert.deepEqual(await pairing(null), {
    type: "failed",
    error: "No response from the daemon.",
  });
});

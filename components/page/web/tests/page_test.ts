import assert from "node:assert/strict";
import { start } from "../src/app.ts";
import { page } from "../src/page.ts";
import { renderer } from "../src/reconcile.ts";
import { type Action, type Effect, init, update } from "../src/state.ts";
import { FakeDocument, type FakeElement } from "./dom.ts";
import { question, sample, withQuestions } from "./sample.ts";

/** The whole page in memory; every action is drawn at once. */
function open(...actions: Action[]) {
  const doc = new FakeDocument();
  const root = doc.createElement("main");
  const effects: Effect[] = [];
  const shown = { title: "" };
  const dispatch = start({ init, update, view: page }, {
    mount: (dispatch) => {
      const render = renderer<Action>(root, doc, dispatch);
      return ({ title, body }) => {
        shown.title = title;
        render(body);
      };
    },
    run: (effect) => effects.push(effect),
    schedule: (draw) => draw(),
  });
  actions.forEach(dispatch);
  return { doc, root, effects, shown, dispatch };
}

const arrived = (view = sample): Action => ({ type: "view", view });
const texts = (nodes: FakeElement[]) => nodes.map((node) => node.text);

Deno.test("the sample view is shown in full, questions first", () => {
  const { root, shown } = open(arrived());
  assert.equal(shown.title, "(1) Ludwig");
  assert.deepEqual(texts(root.all("h2")), [
    "Open questions",
    "Sessions",
    "History",
  ]);
  const [asked] = root.all("article");
  assert.deepEqual(texts(asked!.all("p")), [
    "ludwig 21 Dec 12:03",
    "Merge the page branch?",
  ]);
  assert.deepEqual(root.all("li").map((li) => texts(li.all("p"))), [
    [
      "ludwig 21 Dec 12:03",
      "Building the page",
      "/home/joakim/projects/ludwig",
      "Open questions: 1",
    ],
    ["mdma 21 Dec 12:01", "No status yet", "/home/joakim/projects/mdma"],
    ["ludwig 21 Dec 12:02", "Building the page"],
    ["mdma 21 Dec 12:01", "Which port?", "Answer: 5839"],
  ]);
});

Deno.test("the answer box is labelled", () => {
  const { root } = open(arrived());
  const id = root.all("textarea")[0]!.getAttribute("id");
  assert.equal(root.all("label")[0]!.getAttribute("for"), id);
});

Deno.test("without questions the page says that nothing is waiting", () => {
  const { root, shown } = open(arrived(withQuestions()));
  assert.equal(shown.title, "Ludwig");
  assert.match(root.text, /Nothing is waiting for you/);
});

Deno.test("a lost connection shows, and nothing claims to be current", () => {
  const { root, shown, dispatch } = open(
    arrived(withQuestions()),
    { type: "disconnected", retrying: true },
  );
  assert.equal(shown.title, "Not connected: Ludwig");
  assert.match(root.text, /Not connected to the daemon/);
  assert.doesNotMatch(root.text, /Nothing is waiting/);
  dispatch(arrived());
  assert.equal(shown.title, "(1) Ludwig");
  assert.doesNotMatch(root.text, /Not connected/);
});

Deno.test("text from sessions stays text", () => {
  const text = "<b>bold</b>\nsecond line";
  const { root } = open(arrived(withQuestions({ ...question(3), text })));
  assert.equal(root.all("article")[0]!.all("p")[1]!.text, text);
  assert.deepEqual(root.all("b"), []);
});

Deno.test("typing survives questions that come and go", () => {
  const { doc, root, dispatch } = open(
    arrived(withQuestions(question(3), question(4), question(5))),
  );
  const box = root.all("textarea")[1]!;
  box.type("half an ans");
  dispatch(arrived(withQuestions(question(4), question(6))));
  dispatch(arrived(withQuestions(question(7), question(6), question(4))));
  assert.equal(root.all("textarea")[2], box);
  assert.equal(doc.activeElement, box);
  assert.equal(box.value, "half an ans");
  assert.equal(box.valueWrites, 0);
});

Deno.test("the button sends, and is disabled when there is nothing to send", () => {
  const { root, effects, dispatch } = open(arrived());
  const [button] = root.all("button");
  const [box] = root.all("textarea");
  const disabled = () => button!.getAttribute("disabled") !== null;
  assert.ok(disabled());
  box!.type(" ");
  assert.ok(disabled());
  box!.type("yes");
  assert.ok(!disabled());
  button!.fire("click");
  assert.ok(disabled());
  assert.equal(box!.getAttribute("readonly"), "");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { question: 3, text: "yes" },
  });

  dispatch({ type: "failed", question: 3, error: "Disk full" });
  assert.ok(!disabled());
  assert.equal(box!.value, "yes");
  assert.equal(root.all("article")[0]!.all("p").at(-1)!.text, "Disk full");
});

Deno.test("Ctrl+Enter sends, Enter alone doesn't", () => {
  const { root, effects } = open(arrived());
  const [box] = root.all("textarea");
  const sends = () => effects.filter((effect) => effect.type === "send").length;
  box!.type("yes");
  box!.fire("keydown", { key: "Enter", ctrlKey: false });
  assert.equal(sends(), 0);
  box!.fire("keydown", { key: "Enter", ctrlKey: true });
  assert.equal(sends(), 1);
});

Deno.test("text for a question that closed elsewhere is shown until dismissed", () => {
  const { root, dispatch } = open(arrived());
  root.all("textarea")[0]!.type("half an ans");
  dispatch({ type: "view", view: { ...sample, questions: [] } });
  const texts = root.all("article")[0]!.all("p").map((p) => p.text);
  assert.deepEqual(texts.slice(1), ["Merge the page branch?", "half an ans"]);
  root.all("button")[0]!.fire("click");
  assert.equal(root.all("article").length, 0);
});

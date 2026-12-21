import assert from "node:assert/strict";
import { start } from "../src/app.ts";
import { page } from "../src/page.ts";
import { renderer } from "../src/reconcile.ts";
import { type Action, type Effect, init, update } from "../src/state.ts";
import { FakeDocument, type FakeElement } from "./dom.ts";
import { question, sample, withItems } from "./sample.ts";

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

const button = (node: FakeElement, label: string) => {
  const found = node.all("button").find(({ text }) => text === label);
  assert.ok(found, `no button "${label}" in: ${node.text}`);
  return found;
};
const isDisabled = (node: FakeElement) =>
  node.getAttribute("disabled") !== null;

Deno.test("the sample view is shown in full, what waits first", () => {
  const { root, shown } = open(arrived());
  assert.equal(shown.title, "(2) Ludwig");
  assert.deepEqual(texts(root.all("h2")), [
    "Waiting for you",
    "Write to a repo",
    "Later",
    "Sessions",
    "Messages",
    "History",
  ]);
  assert.deepEqual(root.all("article").map((item) => texts(item.all("p"))), [
    ["ludwig 21 Dec 12:03", "Is this the right vision?", "VISION.md"],
    ["ludwig 21 Dec 12:05", "shots/dark.png"],
  ]);
  assert.deepEqual(root.all("li").map((li) => texts(li.all("p"))), [
    ["mdma 21 Dec 12:04", "Which port?"],
    [
      "ludwig 21 Dec 12:11",
      "Building the page",
      "/home/nannette/projects/ludwig",
      "Waiting for you: 2",
    ],
    ["mdma 21 Dec 12:09", "No status yet", "/home/nannette/projects/mdma"],
    [
      "You to repo utsikt 21 Dec 12:10",
      "Not taken yet",
      "Start with the README",
    ],
    [
      "repo mdma to repo ludwig 21 Dec 12:09",
      "Which version runs?",
      "repo ludwig 21 Dec 12:11",
      "0.1.0",
    ],
    [
      "repo ludwig to repo mdma 21 Dec 12:08",
      "Can you use this view?",
      "view.ts",
    ],
    ["mdma 21 Dec 12:07", "The release notes", "NOTES.md", "Read"],
    ["ludwig 21 Dec 12:06", "Merge the page branch?", "You: Yes"],
    ["ludwig 21 Dec 12:02", "Building the page"],
  ]);
});

Deno.test("a question can be answered, a document read or replied to", () => {
  const { root } = open(arrived());
  assert.deepEqual(
    root.all("article").map((item) => texts(item.all("button"))),
    [
      ["Send answer", "Later"],
      ["Mark as read", "Send reply", "Later"],
    ],
  );
});

Deno.test("files open in a new tab, and a picture is shown in its link", () => {
  const { root } = open(arrived());
  assert.deepEqual(
    root.all("a").map((a) => [
      a.text,
      a.getAttribute("href"),
      a.getAttribute("target"),
      a.all("img").map((img) => [
        img.getAttribute("src"),
        img.getAttribute("alt"),
      ]),
    ]),
    [
      ["VISION.md", "/files/3/0", "_blank", []],
      ["shots/dark.png", "/files/5/0", "_blank", [
        ["/files/5/0", "shots/dark.png"],
      ]],
      ["view.ts", "/files/7/0", "_blank", []],
      ["NOTES.md", "/files/6/0", "_blank", []],
    ],
  );
});

Deno.test("the boxes are labelled", () => {
  const { root } = open(arrived());
  const labels = root.all("label");
  assert.deepEqual(texts(labels), [
    "Your answer",
    "Your reply",
    "Repo",
    "Message",
    "Answer it yourself (optional)",
  ]);
  const boxes = [...root.all("input"), ...root.all("textarea")];
  assert.deepEqual(
    labels.map((label) => label.getAttribute("for")).sort(),
    boxes.map((box) => box.getAttribute("id")).sort(),
  );
});

Deno.test("without items the page says that nothing is waiting", () => {
  const { root, shown } = open(arrived(withItems([])));
  assert.equal(shown.title, "Ludwig");
  assert.match(root.text, /Nothing is waiting for you/);
});

Deno.test("a lost connection shows, and nothing claims to be current", () => {
  const { root, shown, dispatch } = open(
    arrived(withItems([])),
    { type: "disconnected", retrying: true },
  );
  assert.equal(shown.title, "Not connected: Ludwig");
  assert.match(root.text, /Not connected to the daemon/);
  assert.doesNotMatch(root.text, /Nothing is waiting/);
  dispatch(arrived());
  assert.equal(shown.title, "(2) Ludwig");
  assert.doesNotMatch(root.text, /Not connected/);
});

Deno.test("a repo called You doesn't look like the operator", () => {
  const bylines = (party: string | null) => {
    const reply = { from: party, at: "12:01", text: "Yes" };
    const sent = sample.messages.slice(0, 1).map((message) => ({
      ...message,
      from: party,
      at: "12:00",
      reply,
    }));
    const { root } = open(arrived({ ...withItems([]), messages: sent }));
    const shown = texts(root.all("p"));
    return shown.filter((text) => /12:0[01]$/.test(text));
  };
  assert.deepEqual(bylines(null), ["You to repo utsikt 12:00", "You 12:01"]);
  assert.deepEqual(bylines("You"), [
    "repo You to repo utsikt 12:00",
    "repo You 12:01",
  ]);
});

Deno.test("text from sessions stays text", () => {
  const text = "<b>bold</b>\nsecond line";
  const { root } = open(arrived(withItems([{ ...question(3), text }])));
  assert.equal(root.all("article")[0]!.all("p")[1]!.text, text);
  assert.deepEqual(root.all("b"), []);
});

Deno.test("typing survives questions that come and go", () => {
  const { doc, root, dispatch } = open(
    arrived(withItems([question(3), question(4), question(5)])),
  );
  const box = root.all("textarea")[1]!;
  box.type("half an ans");
  dispatch(arrived(withItems([question(4), question(6)])));
  dispatch(arrived(withItems([question(7), question(6), question(4)])));
  assert.equal(root.all("textarea")[2], box);
  assert.equal(doc.activeElement, box);
  assert.equal(box.value, "half an ans");
  assert.equal(box.valueWrites, 0);
});

Deno.test("the button sends, and is disabled when there is nothing to send", () => {
  const { root, effects, dispatch } = open(arrived());
  const [box] = root.all("textarea");
  const send = button(root, "Send answer");
  assert.ok(isDisabled(send));
  box!.type(" ");
  assert.ok(isDisabled(send));
  box!.type("yes");
  assert.ok(!isDisabled(send));
  send.fire("click");
  assert.equal(send.text, "Sending…");
  assert.ok(root.all("article")[0]!.all("button").every(isDisabled));
  assert.equal(box!.getAttribute("readonly"), "");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/replies", body: { item: 3, text: "yes" } },
  });

  dispatch({ type: "failed", item: 3, error: "Disk full" });
  assert.ok(!isDisabled(send));
  assert.equal(box!.value, "yes");
  assert.equal(root.all("article")[0]!.all("p").at(-1)!.text, "Disk full");
});

Deno.test("an item is put off and taken back with its draft", () => {
  const { root, shown, effects, dispatch } = open(
    arrived(withItems([question(3)])),
  );
  root.all("textarea")[0]!.type("half an ans");
  button(root, "Later").fire("click");
  dispatch({ type: "sent", item: 3 });
  dispatch(arrived(withItems([], [question(3)])));
  assert.equal(shown.title, "Ludwig");
  assert.equal(root.all("article").length, 0);

  button(root, "Take back").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/later", body: { item: 3, later: false } },
  });
  dispatch({ type: "failed", item: 3, error: "Disk full" });
  assert.equal(root.all("li")[0]!.all("p").at(-1)!.text, "Disk full");
  button(root, "Take back").fire("click");
  dispatch({ type: "sent", item: 3 });
  dispatch(arrived(withItems([question(3)])));
  assert.equal(root.all("textarea")[0]!.value, "half an ans");
  assert.ok(!isDisabled(button(root, "Send answer")));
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

Deno.test("text for an item that closed elsewhere is shown until dismissed", () => {
  const { root, dispatch } = open(arrived());
  root.all("textarea")[0]!.type("half an ans");
  dispatch({ type: "view", view: withItems([]) });
  const texts = root.all("article")[0]!.all("p").map((p) => p.text);
  assert.deepEqual(texts.slice(1), [
    "Is this the right vision?",
    "VISION.md",
    "half an ans",
  ]);
  button(root, "Dismiss").fire("click");
  assert.equal(root.all("article").length, 0);
});

const boxNamed = (root: FakeElement, name: string) =>
  [...root.all("input"), ...root.all("textarea")]
    .find((box) => box.name === name)!;
const section = (root: FakeElement, name: string) =>
  root.all("section").find((s) => s.getAttribute("class") === name)!;

Deno.test("the repos are suggested in the order they came", () => {
  const { root, dispatch } = open(arrived());
  const suggested = () => root.all("option").map((option) => option.value);
  assert.equal(
    boxNamed(root, "to").getAttribute("list"),
    root.all("datalist")[0]!.getAttribute("id"),
  );
  assert.deepEqual(suggested(), ["ludwig", "mdma"]);
  dispatch(arrived({ ...sample, repos: ["utsikt", "mdma", "ludwig"] }));
  assert.deepEqual(suggested(), ["utsikt", "mdma", "ludwig"]);
});

Deno.test("a message is written to any repo and sent with the button", () => {
  const { root, effects, dispatch } = open(arrived());
  const to = boxNamed(root, "to");
  const text = boxNamed(root, "text");
  const send = button(root, "Send message");
  text.type("Hello");
  assert.ok(isDisabled(send));
  to.type("a-new-repo");
  assert.ok(!isDisabled(send));
  send.fire("click");
  assert.equal(send.text, "Sending…");
  assert.ok(isDisabled(send));
  assert.equal(text.getAttribute("readonly"), "");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/messages", body: { to: "a-new-repo", text: "Hello" } },
  });

  dispatch({ type: "failed", item: "outgoing", error: "Disk full" });
  assert.equal(section(root, "write").all("p").at(-1)!.text, "Disk full");
  assert.equal(text.value, "Hello");
  button(root, "Send message").fire("click");
  dispatch({ type: "sent", item: "outgoing" });
  assert.equal(to.value, "a-new-repo");
  assert.equal(text.value, "");
  assert.equal(section(root, "write").all("p").length, 0);
});

Deno.test("Ctrl+Enter sends a message from both of its fields", () => {
  for (const name of ["to", "text"]) {
    const { root, effects } = open(arrived());
    boxNamed(root, "to").type("mdma");
    boxNamed(root, "text").type("Hello");
    const sends = () => effects.filter(({ type }) => type === "send").length;
    boxNamed(root, name).fire("keydown", { key: "Enter", ctrlKey: false });
    assert.equal(sends(), 0);
    boxNamed(root, name).fire("keydown", { key: "Enter", ctrlKey: true });
    assert.equal(sends(), 1);
  }
});

Deno.test("typing to or about a repo survives sections and messages that come and go", () => {
  const [newest, ...rest] = sample.messages;
  for (const name of ["to", "text", "7"]) {
    const { doc, root, dispatch } = open(arrived({ ...sample, later: [] }));
    const box = boxNamed(root, name);
    box.type("half a mess");
    const { valueWrites } = box;
    dispatch(arrived());
    dispatch(arrived({
      ...sample,
      waiting: [],
      messages: [{ ...newest!, id: 20 }, ...rest.toReversed()],
      repos: ["mdma", "utsikt"],
    }));
    dispatch(arrived({ ...sample, later: [] }));
    assert.equal(boxNamed(root, name), box);
    assert.equal(doc.activeElement, box);
    assert.equal(box.value, "half a mess");
    assert.equal(box.valueWrites, valueWrites);
  }
});

Deno.test("only an open message can be answered, and it doesn't wait for the operator", () => {
  const { root, shown, effects } = open(
    arrived({ ...sample, waiting: [] }),
  );
  assert.equal(shown.title, "Ludwig");
  assert.match(root.text, /Nothing is waiting for you/);
  const list = section(root, "messages");
  assert.deepEqual(list.all("textarea").map((box) => box.name), ["7"]);
  boxNamed(root, "7").type("Yes");
  button(list, "Send answer").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/replies", body: { item: 7, text: "Yes" } },
  });
});

Deno.test("text for a message answered elsewhere is shown with the messages", () => {
  const { root, dispatch } = open(arrived(withItems([])), arrived());
  boxNamed(root, "7").type("half an ans");
  dispatch(arrived(withItems([])));
  assert.equal(section(root, "waiting").all("article").length, 0);
  const [closed] = section(root, "messages").all("article");
  assert.deepEqual(texts(closed!.all("p")).slice(1), [
    "Can you use this view?",
    "view.ts",
    "half an ans",
  ]);
  button(root, "Dismiss").fire("click");
  assert.equal(root.all("article").length, 0);
});

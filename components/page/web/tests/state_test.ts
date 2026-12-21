import assert from "node:assert/strict";
import {
  type Act,
  type Action,
  init,
  type Request,
  type State,
  update,
  workOn,
} from "../src/state.ts";
import { after, question, sample, withItems } from "./sample.ts";

const arrived: Action = { type: "view", view: sample };
const nothingOpen: Action = { type: "view", view: withItems([]) };
const draft = (item: number, text: string): Action => ({
  type: "draft",
  item,
  text,
});
const act = (act: Act, item = 3): Action => ({ type: "act", item, act });
const sent: Action = { type: "sent", item: 3 };
const failed: Action = { type: "failed", item: 3, error: "Disk full" };

const REQUESTS: [Act, Request][] = [
  ["reply", { path: "/replies", body: { item: 3, text: "yes\n" } }],
  ["read", { path: "/read", body: { item: 3 } }],
  ["putOff", { path: "/later", body: { item: 3, later: true } }],
  ["takeBack", { path: "/later", body: { item: 3, later: false } }],
];

Deno.test("the page connects at the start, and is live once a view arrives", () => {
  assert.deepEqual(init.effects, [{ type: "connect", delayMs: 0 }]);
  assert.equal(init.state.connection, "connecting");
  const state = after(arrived);
  assert.equal(state.connection, "live");
  assert.equal(state.view, sample);
});

Deno.test("a lost connection keeps the view and drafts, until a view arrives", () => {
  const lost: Action = { type: "disconnected", retrying: true };
  const state = after(arrived, draft(3, "yes"), lost);
  assert.equal(state.connection, "lost");
  assert.equal(state.view, sample);
  assert.equal(workOn(state, 3).text, "yes");
  assert.equal(update(state, arrived).state.connection, "live");
});

Deno.test("the page reconnects itself only when the browser has given up", () => {
  const disconnect = (retrying: boolean) =>
    update(init.state, { type: "disconnected", retrying }).effects;
  assert.deepEqual(disconnect(true), []);
  assert.deepEqual(disconnect(false), [{ type: "connect", delayMs: 3000 }]);
});

Deno.test("drafts are kept per item, and go when the item does", () => {
  const state = after(
    { type: "view", view: withItems([question(3), question(4)]) },
    draft(3, "three"),
    draft(4, "four"),
    { type: "view", view: withItems([question(5), question(4)]) },
  );
  assert.equal(workOn(state, 4).text, "four");
  assert.deepEqual(Object.keys(state.work), ["4", "5"]);
});

for (const [name, request] of REQUESTS) {
  Deno.test(`${name} is sent once, and nothing else meanwhile`, () => {
    const step = update(after(arrived, draft(3, "yes\n")), act(name));
    assert.deepEqual(step.effects, [{ type: "send", request }]);
    // An unrelated view changes nothing for an act in flight.
    const again = update(step.state, arrived).state;
    for (const [other] of REQUESTS) {
      assert.deepEqual(update(again, act(other)).effects, []);
    }
  });

  Deno.test(`a failed ${name} keeps the text and can be retried`, () => {
    const state = after(
      { type: "view", view: withItems([question(3)], [question(4)]) },
      draft(3, "yes"),
      { type: "act", item: 3, act: name === "takeBack" ? "putOff" : name },
      failed,
    );
    assert.equal(workOn(state, 3).text, "yes");
    assert.equal(workOn(state, 3).attempt?.phase, "failed");
    const retry = update(state, act(name));
    assert.equal(retry.effects.length, 1);
    assert.equal(workOn(retry.state, 3).attempt?.phase, "sending");
  });
}

Deno.test("a blank reply is not sent", () => {
  assert.deepEqual(update(after(arrived), act("reply")).effects, []);
  const blank = after(arrived, draft(3, " \n"));
  assert.deepEqual(update(blank, act("reply")).effects, []);
});

Deno.test("nothing is sent for an item that isn't open", () => {
  assert.deepEqual(update(after(arrived), act("read", 99)).effects, []);
});

Deno.test("a recorded reply can't be sent again before the view shows it", () => {
  const state = after(arrived, draft(3, "yes"), act("reply"), sent, arrived);
  assert.deepEqual(update(state, act("reply")).effects, []);
});

Deno.test("an item put off and taken back keeps its draft, in either order of view and response", () => {
  const putOff: Action = { type: "view", view: withItems([], [question(3)]) };
  const back: Action = { type: "view", view: withItems([question(3)]) };
  const free = { text: "half", attempt: null };
  for (
    const order of [
      (view: Action) => [sent, view],
      (view: Action) => [view, sent],
      // Recorded, but the response was lost.
      (view: Action) => [failed, view],
      (view: Action) => [view, failed],
    ]
  ) {
    const away = after(
      back,
      draft(3, "half"),
      act("putOff"),
      ...order(putOff),
    );
    assert.deepEqual(workOn(away, 3), free);
    const returned: State = [act("takeBack"), ...order(back)]
      .reduce((state, action) => update(state, action).state, away);
    assert.deepEqual(workOn(returned, 3), free);
  }
});

Deno.test("a draft for an item that closes is kept until dismissed", () => {
  // A question, a document and a put-off question.
  for (const id of [3, 5, 4]) {
    const state = after(arrived, draft(id, "yes"), nothingOpen);
    assert.deepEqual(
      state.closed.map(({ item, text, phase }) => [item.id, text, phase]),
      [[id, "yes", "unsent"]],
    );
    const dismissed = update(state, { type: "dismiss", item: id }).state;
    assert.deepEqual(dismissed.closed, []);
  }
});

Deno.test("when an item closes during a reply, the response decides", () => {
  const state = after(arrived, draft(3, "yes"), act("reply"), nothingOpen);
  assert.equal(state.closed[0]?.phase, "sending");
  assert.deepEqual(update(state, sent).state.closed, []);
  assert.equal(update(state, failed).state.closed[0]?.phase, "unsent");
});

Deno.test("marking as read doesn't lose what was typed", () => {
  const read = [arrived, draft(3, "but"), act("read")];
  for (const end of [[sent, nothingOpen], [nothingOpen, sent]]) {
    const { closed } = after(...read, ...end);
    assert.deepEqual(closed.map((c) => [c.text, c.phase]), [["but", "unsent"]]);
  }
});

Deno.test("nothing is kept for an untouched item or a recorded reply", () => {
  assert.deepEqual(after(arrived, nothingOpen).closed, []);
  assert.deepEqual(
    after(arrived, draft(3, "yes"), act("reply"), sent, nothingOpen).closed,
    [],
  );
});

for (const act of ["putOff", "takeBack"] as const) {
  const here = act === "putOff"
    ? withItems([question(3)])
    : withItems([], [question(3)]);
  const there = act === "putOff"
    ? withItems([], [question(3)])
    : withItems([question(3)]);
  const start: Action[] = [
    { type: "view", view: here },
    draft(3, "half"),
    { type: "act", item: 3, act },
  ];
  const usable = (state: ReturnType<typeof after>) =>
    assert.deepEqual(workOn(state, 3), { text: "half", attempt: null });

  Deno.test(`${act}, undone elsewhere before any view shows it, leaves the item usable`, () => {
    usable(after(...start, sent, { type: "view", view: here }));
  });

  Deno.test(`${act}, undone elsewhere before the response, leaves the item usable`, () => {
    usable(after(
      ...start,
      { type: "view", view: there },
      { type: "view", view: here },
      sent,
    ));
  });
}

const answered: Action = {
  type: "view",
  view: { ...sample, messages: sample.messages.filter(({ id }) => id !== 7) },
};

Deno.test("an open message is answered like a question", () => {
  const step = update(after(arrived, draft(7, "Yes")), act("reply", 7));
  assert.deepEqual(step.effects, [{
    type: "send",
    request: { path: "/replies", body: { item: 7, text: "Yes" } },
  }]);
  const recorded = update(step.state, { type: "sent", item: 7 }).state;
  assert.deepEqual(update(recorded, act("reply", 7)).effects, []);
  assert.deepEqual(update(recorded, answered).state.closed, []);
});

Deno.test("only an open message can be answered", () => {
  for (const id of [8, 9]) {
    const state = after(arrived, draft(id, "Yes"));
    assert.deepEqual(update(state, act("reply", id)).effects, []);
  }
});

Deno.test("a draft for a message answered elsewhere is kept until dismissed", () => {
  const closed = after(arrived, draft(7, "Yes"), {
    type: "view",
    view: {
      ...sample,
      messages: sample.messages.map((m) => ({ ...m, open: false })),
    },
  });
  assert.deepEqual(
    closed.closed.map(({ item, from, text }) => [item.id, from, text]),
    [[7, "messages", "Yes"]],
  );
  const dismissed = update(closed, { type: "dismiss", item: 7 }).state;
  assert.deepEqual(dismissed.closed, []);
});

const write = (to: string, text: string): Action => ({
  type: "write",
  change: { to, text },
});
const send: Action = { type: "sendOutgoing" };

Deno.test("a message is sent once, then its text goes and its repo stays", () => {
  const step = update(after(arrived, write(" utsikt ", "Hello\n")), send);
  assert.deepEqual(step.effects, [{
    type: "send",
    request: { path: "/messages", body: { to: "utsikt", text: "Hello\n" } },
  }]);
  assert.deepEqual(update(step.state, send).effects, []);
  const { outgoing } = update(step.state, { type: "sent", item: "outgoing" })
    .state;
  assert.deepEqual(outgoing, { to: " utsikt ", text: "", attempt: null });
});

Deno.test("a message without a repo or a text is not sent", () => {
  for (const [to, text] of [["", "Hello"], [" ", "Hello"], ["mdma", " \n"]]) {
    const state = after(arrived, write(to!, text!));
    assert.deepEqual(update(state, send).effects, []);
  }
});

Deno.test("a failed message keeps its repo and text, and can be sent again", () => {
  const state = after(arrived, write("utsikt", "Hello"), send, {
    type: "failed",
    item: "outgoing",
    error: "Disk full",
  });
  assert.deepEqual(state.outgoing, {
    to: "utsikt",
    text: "Hello",
    attempt: { phase: "failed", error: "Disk full" },
  });
  assert.equal(update(state, send).effects.length, 1);
});

Deno.test("an outgoing message survives views and a lost connection", () => {
  const state = after(
    arrived,
    write("utsikt", "Hel"),
    { type: "disconnected", retrying: true },
    nothingOpen,
  );
  assert.deepEqual(state.outgoing, {
    to: "utsikt",
    text: "Hel",
    attempt: null,
  });
});

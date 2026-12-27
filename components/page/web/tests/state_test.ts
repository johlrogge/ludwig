import assert from "node:assert/strict";
import type { Run } from "../src/api.ts";
import {
  type Act,
  type Action,
  amendingOf,
  amendRequest,
  boxOf,
  draftsOf,
  handingOf,
  initWith,
  isOpened,
  NO_DRAFTS,
  type Request,
  revokingOf,
  type RunAct,
  runWorkOn,
  shownFile,
  type State,
  subjectOf,
  update,
  workOn,
  workRequest,
} from "../src/state.ts";
import {
  after,
  init,
  part,
  question,
  running,
  sample,
  withItems,
  withRuns,
  withStage,
} from "./sample.ts";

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

const page = (version: string): Action => ({ type: "page", version });

Deno.test("a daemon that serves this page changes nothing", () => {
  const state = after(page("a"), arrived);
  const step = update(state, page("a"));
  assert.equal(step.state, state);
  assert.deepEqual(step.effects, []);
});

Deno.test("a daemon that changed before the stream connected reloads the page", () => {
  // Served by one build, connected to the next: the first version it hears is not its own.
  const step = update(initWith("a", NO_DRAFTS, "auto").state, page("b"));
  assert.equal(step.state.outdated, true);
  assert.deepEqual(step.effects, [{ type: "reload", drafts: NO_DRAFTS }]);
});

Deno.test("a daemon that serves another page reloads this one, drafts and all", () => {
  // Issue #32: code that can't show the new view froze the page, Send dark and all.
  const state = after(
    page("a"),
    { type: "view", view: withItems([question(3), question(4)]) },
    draft(3, "yes"),
    { type: "choose", item: 4, text: "Option" },
    { type: "write", change: { to: "utsikt", text: "Hi" } },
  );
  const step = update(state, page("b"));
  assert.equal(step.state.outdated, true);
  assert.deepEqual(step.effects, [{
    type: "reload",
    drafts: {
      items: { 3: "yes" },
      parts: {},
      outgoing: { to: "utsikt", text: "Hi" },
    },
  }]);
  const newer = { type: "view", view: withItems([question(9)]) } as const;
  assert.equal(update(step.state, newer).state, step.state);
});

Deno.test("the drafts of a reload stay for the items still open", () => {
  const drafts = {
    items: { 3: "yes", 8: "gone" },
    parts: {},
    outgoing: { to: "utsikt", text: "Hi" },
  };
  const start = initWith("a", drafts, "auto");
  assert.deepEqual(start.effects, init.effects);
  const state = update(start.state, {
    type: "view",
    view: withItems([question(3)]),
  }).state;
  assert.equal(workOn(state, 3).text, "yes");
  assert.deepEqual(Object.keys(state.work), ["3"]);
  assert.deepEqual(state.outgoing, { to: "utsikt", text: "Hi", attempt: null });
  assert.deepEqual(draftsOf(state), {
    items: { 3: "yes" },
    parts: {},
    outgoing: { to: "utsikt", text: "Hi" },
  });
});

Deno.test("what was typed in parts outlasts a reload, and an answered part's goes", () => {
  const view = (answer: string | null) =>
    withItems([{
      ...question(11),
      inParts: true,
      parts: [part(1, { answer }), part(2, { draft: "saved" })],
    }]);
  const typed: Action = { type: "draftPart", item: 11, part: 1, text: "Me" };
  const state = after({ type: "view", view: view(null) }, typed);
  assert.deepEqual(workOn(state, 11).parts, { 1: "Me" });
  assert.deepEqual(boxOf(workOn(state, 11), 2), "saved");
  const drafts = draftsOf(state);
  assert.deepEqual(drafts.parts, { 11: { 1: "Me" } }, "only what isn't saved");
  const reloaded = update(initWith("a", drafts, "auto").state, {
    type: "view",
    view: view(null),
  }).state;
  assert.deepEqual(workOn(reloaded, 11).parts, { 1: "Me" });
  const answered = update(reloaded, { type: "view", view: view("Me") }).state;
  assert.deepEqual(workOn(answered, 11).parts, {});
  const late: Action = { type: "draftPart", item: 11, part: 1, text: "x" };
  assert.equal(
    update(answered, late).state,
    answered,
    "an answered part has no box",
  );
});

Deno.test("a newer draft from another device shows, unless something else is typed here", () => {
  const view = (one: string | null, two: string | null) => ({
    type: "view",
    view: withItems([{
      ...question(11),
      inParts: true,
      parts: [part(1, { draft: one }), part(2, { draft: two })],
    }]),
  } as const);
  const typed: Action = { type: "draftPart", item: 11, part: 2, text: "Mine" };
  const saving: Action = { type: "act", item: 11, act: "save" };
  const step = update(after(view("Phone", null), typed), saving);
  assert.deepEqual(step.effects, [{
    type: "send",
    request: {
      path: "/drafts",
      body: { item: 11, parts: [{ part: 2, text: "Mine" }] },
    },
  }], "only the part typed here");
  const saved = after(
    view("Phone", null),
    typed,
    saving,
    { type: "sent", item: 11 },
    view("Phone", "Mine"),
  );
  assert.deepEqual(workOn(saved, 11).parts, {});
  const newer = update(saved, view("Phone, later", "Mine")).state;
  assert.equal(boxOf(workOn(newer, 11), 1), "Phone, later");
  assert.equal(boxOf(workOn(newer, 11), 2), "Mine");
});

Deno.test("a question in one part has no boxes of parts, nor a submit", () => {
  const state = after(arrived, draft(3, "yes"));
  assert.deepEqual(workOn(state, 3).parts, {});
  assert.deepEqual(update(state, act("submit")).effects, []);
});

Deno.test("an outgoing message that is being sent or was is no draft", () => {
  // Saved, it would come back after the reload, to be sent twice.
  const write: Action = {
    type: "write",
    change: { to: "utsikt", text: "Hi" },
  };
  const send: Action = { type: "sendOutgoing" };
  const sent: Action = { type: "sent", item: "outgoing" };
  const failed: Action = { type: "failed", item: "outgoing", error: "Down" };
  const kept = (...actions: Action[]) => draftsOf(after(...actions)).outgoing;
  assert.deepEqual(kept(write), { to: "utsikt", text: "Hi" });
  assert.deepEqual(kept(write, send), { to: "utsikt", text: "" });
  assert.deepEqual(kept(write, send, sent), { to: "utsikt", text: "" });
  assert.deepEqual(kept(write, send, failed), { to: "utsikt", text: "Hi" });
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

Deno.test("an offered answer is sent as it is, in place of what was typed", () => {
  const choose: Action = { type: "choose", item: 3, text: "Not yet" };
  const step = update(after(arrived, draft(3, "half an ans")), choose);
  assert.deepEqual(step.effects, [{
    type: "send",
    request: { path: "/replies", body: { item: 3, text: "Not yet" } },
  }]);
  assert.equal(workOn(step.state, 3).text, "Not yet");
  assert.equal(workOn(step.state, 3).attempt?.act, "reply");
  assert.deepEqual(update(step.state, choose).effects, [], "once");
  const busy = update(after(arrived, draft(3, "yes"), act("putOff")), choose);
  assert.deepEqual(busy.effects, []);
  assert.equal(workOn(busy.state, 3).text, "yes", "the draft stays while busy");
  assert.deepEqual(update(after(nothingOpen), choose).effects, []);
});

Deno.test("an offered answer that isn't sent gives back what was typed", () => {
  const choose: Action = { type: "choose", item: 3, text: "Not yet" };
  const chosen = after(arrived, draft(3, "half an ans"), choose);
  const failed: Action = { type: "failed", item: 3, error: "Disk full" };
  const back = update(chosen, failed).state;
  assert.equal(workOn(back, 3).text, "half an ans");
  assert.equal(workOn(back, 3).attempt?.phase, "failed");
  const sent = update(chosen, { type: "sent", item: 3 }).state;
  assert.equal(workOn(sent, 3).text, "Not yet");
  assert.equal(workOn(sent, 3).typed, null);
});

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
  const free = {
    text: "half",
    parts: {},
    saved: {},
    open: [],
    attempt: null,
    typed: null,
  };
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
    assert.deepEqual(workOn(state, 3), {
      text: "half",
      parts: {},
      saved: {},
      open: [],
      attempt: null,
      typed: null,
    });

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

const STOPPED: Run = { state: "stopped" };
const FAILED: Run = {
  state: "failed",
  at: "12:05",
  why: "it ran out of memory",
  last: [],
  continueFailed: false,
};
const shows = (run: Run): Action => ({
  type: "view",
  view: withRuns({ utsikt: run }),
});
const run = (act: RunAct, repo = "utsikt"): Action => ({
  type: "run",
  repo,
  act,
});
const ask = (asking = true, repo = "utsikt"): Action => ({
  type: "askStop",
  repo,
  asking,
});
const accepted: Action = { type: "sent", item: { repo: "utsikt" } };
const refused: Action = {
  type: "failed",
  item: { repo: "utsikt" },
  error: "No systemd",
};
const idle = { asking: false, attempt: null };
const utsikt = (...actions: Action[]) => runWorkOn(after(...actions), "utsikt");

for (const [act, resume] of [["start", false], ["continue", true]] as const) {
  Deno.test(`${act} is sent once, for a repo that is stopped or failed`, () => {
    for (const from of [STOPPED, FAILED]) {
      const step = update(after(shows(from)), run(act));
      assert.deepEqual(step.effects, [{
        type: "send",
        request: { path: "/start", body: { repo: "utsikt", resume } },
      }]);
      for (const other of ["start", "continue"] as const) {
        assert.deepEqual(update(step.state, run(other)).effects, []);
      }
    }
  });
}

Deno.test("only a managed repo that doesn't run can be started", () => {
  assert.deepEqual(
    update(after(shows(running("12:00"))), run("start")).effects,
    [],
  );
  const state = after(shows(STOPPED));
  assert.deepEqual(update(state, run("start", "constructor")).effects, []);
});

Deno.test("nothing starts where something may run, or for a repo off the list", () => {
  const unlisted = { listed: false };
  for (
    const view of [
      withRuns({ utsikt: { state: "unknown" } }),
      withRuns({ utsikt: { state: "leftBehind", processes: 2 } }),
      withRuns({ utsikt: STOPPED }, unlisted),
      withRuns({ utsikt: FAILED }, unlisted),
    ]
  ) {
    const state = after({ type: "view", view });
    for (const act of ["start", "continue"] as const) {
      assert.deepEqual(update(state, run(act)).effects, []);
    }
    assert.deepEqual(update(state, run("stop")).effects, []);
  }
});

Deno.test("a session of a repo off the list can be stopped", () => {
  const view = withRuns({ utsikt: running("12:00") }, { listed: false });
  const state = after({ type: "view", view }, ask());
  assert.equal(update(state, run("stop")).effects.length, 1);
});

Deno.test("a stop is sent only after its question", () => {
  const state = after(shows(running("12:00")));
  assert.deepEqual(update(state, run("stop")).effects, []);
  const asked = update(state, ask());
  assert.deepEqual(asked.effects, []);
  const step = update(asked.state, run("stop"));
  assert.deepEqual(step.effects, [{
    type: "send",
    request: { path: "/stop", body: { repo: "utsikt", run: "run of 12:00" } },
  }]);
  // Neither the stop nor its question can be repeated meanwhile.
  const again = update(step.state, ask()).state;
  assert.deepEqual(update(again, run("stop")).effects, []);
  const kept = update(asked.state, ask(false)).state;
  assert.deepEqual(update(kept, run("stop")).effects, []);
});

Deno.test("nothing asks to stop a repo that doesn't run", () => {
  assert.deepEqual(utsikt(shows(STOPPED), ask()), idle);
});

Deno.test("the question stays while the same run goes on", () => {
  const state = after(
    shows(running("12:00", "1.2 GB")),
    ask(),
    shows(running("12:00", "3.4 GB")),
  );
  assert.equal(update(state, run("stop")).effects.length, 1);
});

Deno.test("the question goes when its run ends or is replaced, or its repo goes", () => {
  for (const next of [STOPPED, FAILED, running("12:09")]) {
    const state = after(shows(running("12:00")), ask(), shows(next));
    assert.deepEqual(runWorkOn(state, "utsikt"), idle);
    assert.deepEqual(update(state, run("stop")).effects, []);
  }
  const returned = after(
    shows(running("12:00")),
    ask(),
    nothingOpen,
    shows(running("12:00")),
  );
  assert.deepEqual(runWorkOn(returned, "utsikt"), idle);
});

Deno.test("a stop waits for the connection, since the run may be another by now", () => {
  const lost: Action = { type: "disconnected", retrying: true };
  const state = after(shows(running("12:00")), ask(), lost);
  assert.deepEqual(update(state, run("stop")).effects, []);
  const same = update(state, shows(running("12:00"))).state;
  assert.equal(update(same, run("stop")).effects.length, 1);
  const other = update(state, shows(running("12:09"))).state;
  assert.deepEqual(update(other, run("stop")).effects, []);
});

const BEGUN: [string, Run, Action[]][] = [
  ["start", STOPPED, [run("start")]],
  ["continue", FAILED, [run("continue")]],
  ["stop", running("12:00"), [ask(), run("stop")]],
];
for (const [name, before, begin] of BEGUN) {
  const start = [shows(before), ...begin];

  Deno.test(`an accepted ${name} is under way until the view shows any other run`, () => {
    const waiting = utsikt(...start, accepted, shows(before));
    assert.equal(waiting.attempt?.phase, "sent");
    const others = [STOPPED, FAILED, running("12:09")]
      .filter((other) => other !== before);
    for (const other of others) {
      assert.deepEqual(utsikt(...start, accepted, shows(other)), idle);
      assert.deepEqual(utsikt(...start, shows(other), accepted), idle);
      // It came and went before the response.
      assert.deepEqual(
        utsikt(...start, shows(other), shows(before), accepted),
        idle,
      );
    }
  });

  Deno.test(`an accepted ${name} that never shows can be tried again`, () => {
    const step = update(after(...start), accepted);
    const [effect] = step.effects;
    assert.ok(effect?.type === "expect");
    assert.equal(effect.delayMs, 30_000);
    const { item, attempt } = effect;
    assert.deepEqual(item, { repo: "utsikt" });
    const overdue: Action = { type: "overdue", item, attempt };
    // Views that show the same run don't make it another attempt.
    const state =
      update(update(step.state, shows(before)).state, overdue).state;
    assert.equal(runWorkOn(state, "utsikt").attempt?.phase, "failed");
    const retried = begin.reduce((s, a) => update(s, a).state, state);
    assert.equal(runWorkOn(retried, "utsikt").attempt?.phase, "sending");
    // An old deadline says nothing about a new attempt.
    const next = update(retried, accepted).state;
    assert.equal(update(next, overdue).state, next);
  });

  Deno.test(`a failed ${name} says why until it is retried or done after all`, () => {
    const state = after(...start, refused, shows(before));
    const { attempt } = runWorkOn(state, "utsikt");
    assert.ok(attempt?.phase === "failed");
    assert.equal(attempt.error, "No systemd");
    const retried = begin.reduce((s, a) => update(s, a).state, state);
    assert.equal(runWorkOn(retried, "utsikt").attempt?.phase, "sending");
    const done = name === "stop" ? STOPPED : running("12:09");
    assert.deepEqual(
      runWorkOn(update(state, shows(done)).state, "utsikt"),
      idle,
    );
  });
}

Deno.test("a failure is no failure if the view shows that it was done", () => {
  assert.deepEqual(
    utsikt(shows(STOPPED), run("start"), shows(running("12:00")), refused),
    idle,
  );
  const ended = utsikt(shows(STOPPED), run("start"), shows(FAILED), refused);
  assert.equal(ended.attempt?.phase, "failed");
  const replaced = utsikt(
    shows(running("12:00")),
    ask(),
    run("stop"),
    shows(running("12:09")),
    refused,
  );
  assert.equal(replaced.attempt?.phase, "failed");
});

Deno.test("each repo has its own question and attempt", () => {
  const view = withRuns({ mdma: running("12:00"), utsikt: STOPPED });
  const state = after(
    { type: "view", view },
    ask(true, "mdma"),
    run("start"),
  );
  assert.deepEqual(runWorkOn(state, "mdma"), { asking: true, attempt: null });
  assert.equal(runWorkOn(state, "utsikt").attempt?.phase, "sending");
});

Deno.test("a run replaced within the same minute is another run", () => {
  const first = running("12:00", "1.2 GB", "run-1");
  const second = running("12:00", "1.2 GB", "run-2");
  const state = after(shows(first), ask(), shows(second));
  assert.deepEqual(runWorkOn(state, "utsikt"), idle);
  assert.deepEqual(update(state, run("stop")).effects, []);
  const step = update(update(state, ask()).state, run("stop"));
  assert.deepEqual(step.effects, [{
    type: "send",
    request: { path: "/stop", body: { repo: "utsikt", run: "run-2" } },
  }]);
  assert.deepEqual(
    utsikt(shows(first), ask(), run("stop"), accepted, shows(second)),
    idle,
  );
});

Deno.test("a stop refused because of another run says so, whichever comes first", () => {
  const start = [shows(running("12:00")), ask(), run("stop")];
  const replaced = shows(running("12:09"));
  for (const end of [[refused, replaced], [replaced, refused]]) {
    const { asking, attempt } = utsikt(...start, ...end);
    assert.equal(asking, false);
    assert.ok(attempt?.phase === "failed");
    assert.equal(attempt.error, "No systemd");
  }
});

const BATTERY = { repo: "beacon", issue: 3 };
const workOnBattery: Action = { type: "work", card: BATTERY };
const handedOver = withStage(3, { state: "handed", message: 11, taken: false });
const showsBattery = (view = sample): Action => ({ type: "view", view });
const handedAction: Action = showsBattery(handedOver);
const handAccepted: Action = { type: "sent", item: BATTERY };
const handRefused: Action = {
  type: "failed",
  item: BATTERY,
  error: "beacon couldn't be started",
};
const battery = (...actions: Action[]) => handingOf(after(...actions), BATTERY);

Deno.test("work on an issue is sent once, with its repo and number", () => {
  const step = update(after(showsBattery()), workOnBattery);
  assert.deepEqual(step.effects, [{
    type: "send",
    request: { path: "/work", body: { repo: "beacon", issue: 3 } },
  }]);
  assert.deepEqual(update(step.state, workOnBattery).effects, []);
  assert.deepEqual(update(step.state, showsBattery()).state.handing.size, 1);
});

Deno.test("only a card that is next can be worked on", () => {
  const state = after(showsBattery());
  const tries = [
    { repo: "beacon", issue: 1 }, // doing
    { repo: "beacon", issue: 2 }, // handed
    { repo: "beacon", issue: 9 }, // not there
    { repo: "kiosk", issue: 7 }, // its issues can't be read
    { repo: "nowhere", issue: 3 },
  ];
  for (const card of tries) {
    assert.equal(workRequest(state, card), null);
    assert.deepEqual(update(state, { type: "work", card }).effects, []);
  }
  assert.equal(workRequest(init.state, BATTERY), null);
  assert.notEqual(workRequest(state, { repo: "ludwig", issue: 20 }), null);
});

Deno.test("accepted work is under way until a view shows the card handed", () => {
  const start = [showsBattery(), workOnBattery];
  assert.equal(battery(...start, handAccepted, showsBattery())?.phase, "sent");
  assert.equal(battery(...start, handAccepted, handedAction), null);
  assert.equal(battery(...start, handedAction, handAccepted), null);
  // It came and went before the response.
  assert.equal(
    battery(...start, handedAction, showsBattery(), handAccepted),
    null,
  );
  // Done elsewhere, or gone: any stage but next is the end of it.
  const doing = withStage(3, { state: "doing", session: "runs", stale: false });
  assert.equal(battery(...start, handAccepted, showsBattery(doing)), null);
});

Deno.test("accepted work that never shows can be tried again", () => {
  const step = update(after(showsBattery(), workOnBattery), handAccepted);
  const [effect] = step.effects;
  assert.ok(effect?.type === "expect");
  assert.equal(effect.delayMs, 30_000);
  assert.deepEqual(effect.item, BATTERY);
  const overdue: Action = {
    type: "overdue",
    item: effect.item,
    attempt: effect.attempt,
  };
  const state = update(update(step.state, showsBattery()).state, overdue).state;
  assert.equal(handingOf(state, BATTERY)?.phase, "failed");
  const retried = update(state, workOnBattery).state;
  assert.equal(handingOf(retried, BATTERY)?.phase, "sending");
  // An old deadline says nothing about a new attempt.
  const next = update(retried, handAccepted).state;
  assert.equal(update(next, overdue).state, next);
});

Deno.test("failed work says why until it is retried and succeeds", () => {
  const state = after(
    showsBattery(),
    workOnBattery,
    handRefused,
    showsBattery(),
  );
  const attempt = handingOf(state, BATTERY);
  assert.ok(attempt?.phase === "failed");
  assert.equal(attempt.error, "beacon couldn't be started");
  assert.equal(
    handingOf(update(state, workOnBattery).state, BATTERY)?.phase,
    "sending",
  );
  const retried = [workOnBattery, handAccepted, handedAction];
  const later = retried.reduce((s, action) => update(s, action).state, state);
  assert.equal(handingOf(later, BATTERY), null, "it succeeds later");
});

Deno.test("a failed start shows on a card that was handed over all the same", () => {
  // The message was recorded and shown before the start failed, or after it.
  for (
    const actions of [
      [showsBattery(), workOnBattery, handedAction, handRefused],
      [showsBattery(), workOnBattery, handRefused, handedAction],
    ]
  ) {
    const state = after(...actions);
    const attempt = handingOf(state, BATTERY);
    assert.ok(attempt?.phase === "failed");
    assert.equal(attempt.error, "beacon couldn't be started");
    const doing = withStage(3, {
      state: "doing",
      session: "none",
      stale: false,
    });
    const later = update(state, showsBattery(doing)).state;
    assert.equal(handingOf(later, BATTERY)?.phase, "failed", "any stage");
    const dismiss: Action = { type: "dismissHanding", card: BATTERY };
    assert.equal(handingOf(update(later, dismiss).state, BATTERY), null);
  }
  // Only a failure is dismissed.
  const sending = after(showsBattery(), workOnBattery);
  const dismiss: Action = { type: "dismissHanding", card: BATTERY };
  assert.equal(update(sending, dismiss).state, sending);
});

Deno.test("each card has its own attempt", () => {
  const other: Action = {
    type: "work",
    card: { repo: "ludwig", issue: 20 },
  };
  const state = after(showsBattery(), workOnBattery, other, handRefused);
  assert.equal(handingOf(state, BATTERY)?.phase, "failed");
  assert.equal(
    handingOf(state, { repo: "ludwig", issue: 20 })?.phase,
    "sending",
  );
});

Deno.test("a card is closed until opened, by repo and number, across views", () => {
  const card = (repo: string, issue: number) => ({ repo, issue });
  const opened = (repo: string, issue: number, open: boolean): Action => ({
    type: "opened",
    card: card(repo, issue),
    open,
  });
  assert.ok(!isOpened(after(arrived), card("beacon", 1)));
  const state = after(arrived, opened("beacon", 1, true), arrived);
  assert.ok(isOpened(state, card("beacon", 1)));
  assert.ok(!isOpened(state, card("ludwig", 1)));
  assert.ok(!isOpened(state, card("beacon", 2)));
  const closed = update(state, opened("beacon", 1, false));
  assert.deepEqual(closed.effects, []);
  assert.ok(!isOpened(closed.state, card("beacon", 1)));
});

Deno.test("a repo's issues are folded until unfolded, by repo, across views", () => {
  const unfolded = (repo: string, open: boolean): Action => ({
    type: "issuesUnfolded",
    repo,
    open,
  });
  assert.deepEqual([...after(arrived).issuesUnfolded], []);
  const state = after(arrived, unfolded("beacon", true), arrived);
  assert.deepEqual([...state.issuesUnfolded], ["beacon"]);
  const closed = update(state, unfolded("beacon", false));
  assert.deepEqual(closed.effects, []);
  assert.deepEqual([...closed.state.issuesUnfolded], []);
});

Deno.test("a repo's roadmap is folded until unfolded, by repo, across views", () => {
  const unfolded = (repo: string, open: boolean): Action => ({
    type: "roadmapUnfolded",
    repo,
    open,
  });
  assert.deepEqual([...after(arrived).roadmapUnfolded], []);
  const state = after(arrived, unfolded("ludwig", true), arrived);
  assert.deepEqual([...state.roadmapUnfolded], ["ludwig"]);
  assert.deepEqual([...state.goalsUnfolded], []);
  const closed = update(state, unfolded("ludwig", false));
  assert.deepEqual(closed.effects, []);
  assert.deepEqual([...closed.state.roadmapUnfolded], []);
});

Deno.test("a repo's goals are folded until unfolded, by repo, across views", () => {
  const unfolded = (repo: string, open: boolean): Action => ({
    type: "goalsUnfolded",
    repo,
    open,
  });
  assert.deepEqual([...after(arrived).goalsUnfolded], []);
  const state = after(arrived, unfolded("ludwig", true), arrived);
  assert.deepEqual([...state.goalsUnfolded], ["ludwig"]);
  assert.deepEqual([...state.issuesUnfolded], []);
  const closed = update(state, unfolded("ludwig", false));
  assert.deepEqual(closed.effects, []);
  assert.deepEqual([...closed.state.goalsUnfolded], []);
});

Deno.test("a text file loads when first opened, and stays loaded across views", () => {
  const show = (open: boolean): Action => ({
    type: "showFile",
    url: "/files/3/0",
    open,
  });
  const loaded: Action = {
    type: "fileLoaded",
    url: "/files/3/0",
    content: { state: "loaded", text: "# Vision" },
  };
  assert.equal(shownFile(after(arrived), "/files/3/0").open, false);
  const opening = update(after(arrived), show(true));
  assert.deepEqual(opening.effects, [{ type: "load", url: "/files/3/0" }]);
  assert.deepEqual(shownFile(opening.state, "/files/3/0"), {
    open: true,
    content: { state: "loading" },
  });
  // Opened again while it loads: one load is enough.
  const twice = update(opening.state, show(true));
  assert.deepEqual(twice.effects, []);

  const state = after(arrived, show(true), loaded, show(false), arrived);
  const again = update(state, show(true));
  assert.deepEqual(again.effects, []);
  assert.deepEqual(shownFile(again.state, "/files/3/0"), {
    open: true,
    content: { state: "loaded", text: "# Vision" },
  });
});

Deno.test("a file whose load failed is loaded again when opened again", () => {
  const show = (open: boolean): Action => ({
    type: "showFile",
    url: "/files/3/0",
    open,
  });
  const failed: Action = {
    type: "fileLoaded",
    url: "/files/3/0",
    content: { state: "failed", error: "The file can't be shown: gone" },
  };
  const state = after(arrived, show(true), failed, show(false));
  assert.deepEqual(shownFile(state, "/files/3/0"), {
    open: false,
    content: { state: "failed", error: "The file can't be shown: gone" },
  });
  const again = update(state, show(true));
  assert.deepEqual(again.effects, [{ type: "load", url: "/files/3/0" }]);
  assert.deepEqual(shownFile(again.state, "/files/3/0"), {
    open: true,
    content: { state: "loading" },
  });
});

Deno.test("a file that was never opened takes no content", () => {
  const state = after(arrived, {
    type: "fileLoaded",
    url: "/files/9/0",
    content: { state: "loaded", text: "unasked" },
  });
  assert.equal(state.files.size, 0);
});

Deno.test("a revoke's progress is kept by its subject until the view no longer lists it", () => {
  const listed = after({ type: "view", view: sample });
  const stale = update(listed, {
    type: "sent",
    item: { tracked: "revoke 2" },
  });
  assert.equal(stale.state, listed, "nothing was asked");
  const asked = update(listed, { type: "revoke", device: 2 });
  assert.deepEqual(revokingOf(asked.state, 2), { phase: "sending" });
  assert.deepEqual(
    update(asked.state, { type: "revoke", device: 2 }).effects,
    [],
  );
  const failed = update(asked.state, {
    type: "failed",
    item: { tracked: "revoke 2" },
    error: "Disk full",
  }).state;
  assert.deepEqual(revokingOf(failed, 2), {
    phase: "failed",
    error: "Disk full",
  });
  const sent = update(
    update(failed, { type: "revoke", device: 2 }).state,
    { type: "sent", item: { tracked: "revoke 2" } },
  ).state;
  assert.deepEqual(revokingOf(sent, 2), { phase: "sent" });
  const gone = update(sent, { type: "view", view: { ...sample, devices: [] } });
  assert.equal(revokingOf(gone.state, 2), null);
});

Deno.test("an amendment is of one answer that can be amended, and stays until it is recorded", () => {
  const merge = { item: 1, part: 1 };
  const amend = (answer = merge): Action => ({
    type: "amend",
    answer,
    open: true,
  });
  const typed: Action = { type: "amendText", answer: merge, text: "No" };
  assert.equal(amendingOf(after(amend()), merge), null, "no view yet");
  assert.equal(
    amendingOf(after(arrived, amend({ item: 1, part: 2 })), merge),
    null,
  );
  assert.equal(
    amendingOf(after(arrived, amend({ item: 11, part: 2 })), merge),
    null,
    "a part without an answer",
  );
  const state = after(arrived, amend(), typed);
  assert.deepEqual(amendingOf(state, merge), { text: "No", attempt: null });
  const request = amendRequest(state, merge);
  assert.deepEqual(request, {
    path: "/amendments",
    body: { item: 1, part: 1, text: "No" },
  });
  assert.deepEqual(subjectOf(request!), { amendment: "1:1" });

  const sending = update(state, { type: "sendAmend", answer: merge });
  assert.equal(sending.effects.length, 1);
  assert.equal(amendRequest(sending.state, merge), null, "once at a time");
  const again = update(sending.state, { type: "sendAmend", answer: merge });
  assert.deepEqual(again.effects, []);
  const close: Action = { type: "amend", answer: merge, open: false };
  const closing = update(sending.state, close);
  assert.notEqual(amendingOf(closing.state, merge), null, "not while sent");
  const viewed = update(sending.state, arrived);
  assert.equal(amendingOf(viewed.state, merge)?.attempt?.phase, "sending");

  const gone = {
    ...sample,
    history: sample.history.filter(({ id }) => id !== 1),
  };
  const left = update(state, { type: "view", view: gone });
  assert.equal(amendingOf(left.state, merge), null, "its answer is gone");
});

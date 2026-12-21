import assert from "node:assert/strict";
import { type Action, answerTo, init, update } from "../src/state.ts";
import { after, question, sample, withQuestions } from "./sample.ts";

const arrived: Action = { type: "view", view: sample };
const draft = (id: number, text: string): Action => ({
  type: "draft",
  question: id,
  text,
});
const send: Action = { type: "send", question: 3 };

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
  assert.equal(answerTo(state, 3).text, "yes");
  assert.equal(update(state, arrived).state.connection, "live");
});

Deno.test("the page reconnects itself only when the browser has given up", () => {
  const disconnect = (retrying: boolean) =>
    update(init.state, { type: "disconnected", retrying }).effects;
  assert.deepEqual(disconnect(true), []);
  assert.deepEqual(disconnect(false), [{ type: "connect", delayMs: 3000 }]);
});

Deno.test("drafts are kept per question, and go when the question does", () => {
  const both = withQuestions(question(3), question(4));
  const state = after(
    { type: "view", view: both },
    draft(3, "three"),
    draft(4, "four"),
    { type: "view", view: withQuestions(question(5), question(4)) },
  );
  assert.equal(answerTo(state, 4).text, "four");
  assert.deepEqual(Object.keys(state.answers), ["4", "5"]);
});

Deno.test("sending posts the text once", () => {
  const typed = after(arrived, draft(3, "yes\n"));
  const step = update(typed, send);
  assert.deepEqual(step.effects, [
    { type: "send", request: { question: 3, text: "yes\n" } },
  ]);
  assert.equal(answerTo(step.state, 3).phase, "sending");
  assert.deepEqual(update(step.state, send).effects, []);
  const sent = update(step.state, { type: "sent", question: 3 }).state;
  assert.deepEqual(update(sent, send).effects, []);
});

Deno.test("a blank answer is not sent", () => {
  assert.deepEqual(update(after(arrived), send).effects, []);
  assert.deepEqual(update(after(arrived, draft(3, " \n")), send).effects, []);
});

Deno.test("a failure keeps the text and can be retried", () => {
  const failed: Action = { type: "failed", question: 3, error: "Disk full" };
  const state = after(arrived, draft(3, "yes"), send, failed);
  assert.deepEqual(answerTo(state, 3), {
    text: "yes",
    phase: "editing",
    error: "Disk full",
  });
  const retry = update(state, send);
  assert.equal(retry.effects.length, 1);
  assert.equal(answerTo(retry.state, 3).error, null);
});

Deno.test("a draft for a question that closes is kept until dismissed", () => {
  const state = after(
    arrived,
    draft(3, "yes"),
    { type: "view", view: withQuestions() },
  );
  assert.deepEqual(
    state.closed.map(({ question, text, phase }) => [
      question,
      text,
      phase,
    ]),
    [[3, "yes", "unsent"]],
  );
  assert.deepEqual(
    update(state, { type: "dismiss", question: 3 }).state.closed,
    [],
  );
});

Deno.test("when a question closes during sending, the reply decides", () => {
  const state = after(
    arrived,
    draft(3, "yes"),
    send,
    { type: "view", view: withQuestions() },
  );
  assert.equal(state.closed[0]?.phase, "sending");
  const sent = update(state, { type: "sent", question: 3 }).state;
  assert.deepEqual(sent.closed, []);
  const failed = update(state, {
    type: "failed",
    question: 3,
    error: "Already answered",
  }).state;
  assert.equal(failed.closed[0]?.phase, "unsent");
});

Deno.test("nothing is kept for an untouched or recorded answer", () => {
  const gone: Action = { type: "view", view: withQuestions() };
  assert.deepEqual(after(arrived, gone).closed, []);
  assert.deepEqual(
    after(arrived, draft(3, "yes"), send, { type: "sent", question: 3 }, gone)
      .closed,
    [],
  );
});

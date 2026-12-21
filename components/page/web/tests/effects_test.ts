import assert from "node:assert/strict";
import { type Browser, type EventStream, runner } from "../src/effects.ts";
import type { Action } from "../src/state.ts";
import { sample } from "./sample.ts";

const unused = () => assert.fail("not expected");

/** The action that sending an answer gives, when the daemon replies like this. */
function sending(reply: () => Promise<Response>): Promise<Action> {
  const browser: Browser = {
    fetch: (url, init) => {
      assert.equal(url, "/answers");
      assert.equal(init.method, "POST");
      assert.equal(init.body, '{"question":3,"text":"yes"}');
      return reply();
    },
    openEvents: unused,
    later: unused,
  };
  const request = { question: 3, text: "yes" };
  return new Promise((resolve) =>
    runner(browser)({ type: "send", request }, resolve)
  );
}

const failed = (error: string) => ({ type: "failed", question: 3, error });

Deno.test("only a 204 counts as sent", async () => {
  const reply = (body: string | null, status: number) =>
    sending(() => Promise.resolve(new Response(body, { status })));
  assert.deepEqual(await reply(null, 204), { type: "sent", question: 3 });
  assert.deepEqual(
    await reply('{"error":"Already answered"}', 409),
    failed("Already answered"),
  );
  for (const [body, status] of [["", 200], ["oops", 500], ["{}", 400]]) {
    assert.deepEqual(
      await reply(body as string, status as number),
      failed(`The daemon replied with HTTP ${status}.`),
    );
  }
});

Deno.test("no reply is a failure", async () => {
  const action = await sending(() => Promise.reject(new TypeError("refused")));
  assert.equal(action.type, "failed");
});

Deno.test("the event stream gives views, and tells when it drops", () => {
  const listeners = new Map<string, (event: MessageEvent<string>) => void>();
  const stream = {
    readyState: 0,
    addEventListener: (type, listener) => void listeners.set(type, listener),
  } satisfies EventStream;
  const actions: Action[] = [];
  runner({
    fetch: unused,
    openEvents: (url) => {
      assert.equal(url, "/events");
      return stream;
    },
    later: (run) => run(),
  })({ type: "connect", delayMs: 0 }, (action) => actions.push(action));

  const event = (data: string) => new MessageEvent("view", { data });
  listeners.get("view")!(event(JSON.stringify(sample)));
  listeners.get("error")!(event(""));
  stream.readyState = 2;
  listeners.get("error")!(event(""));
  assert.deepEqual(actions, [
    { type: "view", view: sample },
    { type: "disconnected", retrying: true },
    { type: "disconnected", retrying: false },
  ]);
});

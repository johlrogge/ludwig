import assert from "node:assert/strict";
import {
  type Browser,
  type DraftStore,
  type EventStream,
  runner,
  save,
  saved,
} from "../src/effects.ts";
import {
  type Action,
  type Drafts,
  NO_DRAFTS,
  type Request,
  type RunAttempt,
  type Subject,
} from "../src/state.ts";
import { sample } from "./sample.ts";
import type { ThemeRoot } from "../src/theme.ts";

const unused = () => assert.fail("not expected");
const UNTOUCHED: ThemeRoot = { setAttribute: unused, removeAttribute: unused };

const REPLY: Request = { path: "/replies", body: { item: 3, text: "yes" } };
const MESSAGE: Request = {
  path: "/messages",
  body: { to: "utsikt", text: "Hello" },
};

/** The action that a request gives, when the daemon responds like this. */
function sending(
  respond: (init: RequestInit) => Promise<Response>,
  later: Browser["later"] = () => {},
  request = REPLY,
): Promise<Action> {
  const browser: Browser = {
    fetch: (url, init) => {
      assert.equal(url, request.path);
      assert.equal(init.method, "POST");
      assert.equal(init.body, JSON.stringify(request.body));
      return respond(init);
    },
    openEvents: unused,
    later,
    reload: unused,
    unpaired: unused,
    preferences: unused,
    root: UNTOUCHED,
  };
  return new Promise((resolve) =>
    runner(browser)({ type: "send", request }, resolve)
  );
}

const failed = (error: string) => ({ type: "failed", item: 3, error });
const recorded = () => Promise.resolve(new Response(null, { status: 204 }));

Deno.test("every request goes to its own path, and the result to its subject", async () => {
  const requests: [Request, Subject][] = [
    [REPLY, 3],
    [{ path: "/read", body: { item: 3 } }, 3],
    [{ path: "/later", body: { item: 3, later: true } }, 3],
    [MESSAGE, "outgoing"],
    [{ path: "/start", body: { repo: "utsikt", resume: true } }, {
      repo: "utsikt",
    }],
    [{ path: "/stop", body: { repo: "utsikt", run: "run-1" } }, {
      repo: "utsikt",
    }],
    [{ path: "/work", body: { repo: "beacon", issue: 3 } }, {
      repo: "beacon",
      issue: 3,
    }],
  ];
  for (const [request, item] of requests) {
    assert.deepEqual(await sending(recorded, undefined, request), {
      type: "sent",
      item,
    });
  }
});

Deno.test("a message that fails says so for the outgoing message", async () => {
  const refuse = () =>
    Promise.resolve(new Response('{"error":"Disk full"}', { status: 500 }));
  assert.deepEqual(await sending(refuse, undefined, MESSAGE), {
    type: "failed",
    item: "outgoing",
    error: "Disk full",
  });
});

Deno.test("only a 204 counts as sent", async () => {
  const reply = (body: string | null, status: number) =>
    sending(() => Promise.resolve(new Response(body, { status })));
  assert.deepEqual(
    await reply('{"error":"Already closed"}', 409),
    failed("Already closed"),
  );
  for (const [body, status] of [["", 200], ["oops", 500], ["{}", 400]]) {
    assert.deepEqual(
      await reply(body as string, status as number),
      failed(`The daemon replied with HTTP ${status}.`),
    );
  }
});

Deno.test("no response is a failure", async () => {
  const action = await sending(() => Promise.reject(new TypeError("refused")));
  assert.equal(action.type, "failed");
});

Deno.test("a request without a response in time is aborted and fails", async () => {
  const timers: { run: () => void; delayMs: number }[] = [];
  const outcome = sending(
    ({ signal }) =>
      new Promise((_, reject) =>
        signal!.addEventListener("abort", () => reject(signal!.reason))
      ),
    (run, delayMs) => timers.push({ run, delayMs }),
  );
  assert.deepEqual(timers.map(({ delayMs }) => delayMs), [10_000]);
  timers[0]!.run();
  const action = await outcome;
  assert.ok(action.type === "failed");
  assert.match(action.error, /may or may not have been recorded/);
});

Deno.test("an accepted act that is expected to show is overdue after its delay", () => {
  const attempt: RunAttempt = { act: "start", shown: false, phase: "sent" };
  const timers: { run: () => void; delayMs: number }[] = [];
  const actions: Action[] = [];
  runner({
    fetch: unused,
    openEvents: unused,
    later: (run, delayMs) => timers.push({ run, delayMs }),
    reload: unused,
    unpaired: unused,
    preferences: unused,
    root: UNTOUCHED,
  })(
    { type: "expect", item: { repo: "utsikt" }, attempt, delayMs: 500 },
    (action) => actions.push(action),
  );
  assert.deepEqual(timers.map(({ delayMs }) => delayMs), [500]);
  assert.deepEqual(actions, []);
  timers[0]!.run();
  assert.deepEqual(actions, [{
    type: "overdue",
    item: { repo: "utsikt" },
    attempt,
  }]);
});

Deno.test("the event stream gives the page's version, door and views, and tells when it drops", async () => {
  const listeners = new Map<string, (event: MessageEvent<string>) => void>();
  const stream = {
    readyState: 0,
    addEventListener: (type, listener) => void listeners.set(type, listener),
  } satisfies EventStream;
  const actions: Action[] = [];
  const asked: string[] = [];
  let unpaired = 0;
  runner({
    fetch: (url, init) => {
      asked.push(`${init.method} ${url}`);
      return Promise.resolve(new Response(null, { status: 200 }));
    },
    openEvents: (url) => {
      assert.equal(url, "/events");
      return stream;
    },
    later: (run) => run(),
    reload: unused,
    unpaired: () => void unpaired++,
    preferences: unused,
    root: UNTOUCHED,
  })({ type: "connect", delayMs: 0 }, (action) => actions.push(action));

  const event = (data: string) => new MessageEvent("view", { data });
  listeners.get("page")!(event("0123abcd"));
  listeners.get("door")!(event("lan"));
  listeners.get("view")!(event(JSON.stringify(sample)));
  listeners.get("error")!(event(""));
  assert.deepEqual(asked, [], "a stream that retries was not refused");
  stream.readyState = 2;
  listeners.get("error")!(event(""));
  assert.deepEqual(actions, [
    { type: "page", version: "0123abcd" },
    { type: "door", door: "lan" },
    { type: "view", view: sample },
    { type: "disconnected", retrying: true },
    { type: "disconnected", retrying: false },
  ]);
  await Promise.resolve();
  assert.deepEqual(asked, ["HEAD /"]);
  assert.equal(unpaired, 0, "paired, or on this computer");
});

Deno.test("a device that isn't paired is sent to pairing", async () => {
  const unauthorized = () =>
    Promise.resolve(
      new Response('{"error":"this device is not paired"}', { status: 401 }),
    );
  let unpaired = 0;
  const browser: Browser = {
    fetch: unauthorized,
    openEvents: () => ({
      readyState: 2,
      addEventListener: (type, listener) => {
        if (type === "error") listener(new MessageEvent("error"));
      },
    }),
    later: (run) => run(),
    reload: unused,
    unpaired: () => void unpaired++,
    preferences: unused,
    root: UNTOUCHED,
  };
  const actions: Action[] = [];
  runner(browser)({ type: "connect", delayMs: 0 }, (a) => actions.push(a));
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(unpaired, 1);
  const sent = await new Promise<Action>((resolve) =>
    runner({ ...browser, later: () => {} })({
      type: "send",
      request: REPLY,
    }, resolve)
  );
  assert.deepEqual(sent, failed("this device is not paired"));
  assert.equal(unpaired, 2);
});

Deno.test("a pairing code comes back, or why there is none", async () => {
  const invite = {
    code: "AAAQEAYE",
    url: "https://host.local:5840/pair#AAAQEAYE",
    fingerprint: "AB:CD",
    qr: ["1"],
  };
  const pairing = (response: Response | null) =>
    new Promise<Action>((resolve) =>
      runner({
        fetch: (url, init) => {
          assert.equal(url, "/pairing");
          assert.equal(init.method, "POST");
          assert.equal(init.body, "{}");
          return response === null
            ? Promise.reject(new TypeError("offline"))
            : Promise.resolve(response);
        },
        openEvents: unused,
        later: () => {},
        reload: unused,
        unpaired: unused,
        preferences: unused,
        root: UNTOUCHED,
      })({ type: "pair" }, resolve)
    );
  assert.deepEqual(
    await pairing(new Response(JSON.stringify(invite), { status: 200 })),
    { type: "pairing", pairing: { state: "shown", invite } },
  );
  const notOnTheNetwork = '{"error":"the page is not on the network"}';
  assert.deepEqual(
    await pairing(new Response(notOnTheNetwork, { status: 409 })),
    {
      type: "pairing",
      pairing: { state: "failed", error: "the page is not on the network" },
    },
  );
  assert.deepEqual(await pairing(null), {
    type: "pairing",
    pairing: { state: "failed", error: "No response from the daemon." },
  });
});

/** The action that loading a file gives, when the daemon responds like this. */
function loading(
  respond: (init: RequestInit) => Promise<Response>,
  later: Browser["later"] = () => {},
): Promise<Action> {
  const browser: Browser = {
    fetch: (url, init) => {
      assert.equal(url, "/files/3/0");
      assert.equal(init.method, undefined);
      return respond(init);
    },
    openEvents: unused,
    later,
    reload: unused,
    unpaired: unused,
    preferences: unused,
    root: UNTOUCHED,
  };
  return new Promise((resolve) =>
    runner(browser)({ type: "load", url: "/files/3/0" }, resolve)
  );
}

Deno.test("a file is loaded as text, or says why it isn't", async () => {
  const loaded = (content: object) => ({
    type: "fileLoaded",
    url: "/files/3/0",
    content,
  });
  const respond = (body: string, status: number) => () =>
    Promise.resolve(new Response(body, { status }));
  assert.deepEqual(
    await loading(respond("# Vision\n<b>x</b>", 200)),
    loaded({ state: "loaded", text: "# Vision\n<b>x</b>" }),
  );
  assert.deepEqual(
    await loading(respond('{"error":"no such file"}', 404)),
    loaded({
      state: "failed",
      error: "The file can't be shown: no such file",
    }),
  );
  assert.deepEqual(
    await loading(() => Promise.reject(new TypeError("refused"))),
    loaded({
      state: "failed",
      error: "The file can't be shown: no response from the daemon.",
    }),
  );
});

Deno.test("a file without a response in time is aborted", async () => {
  const timers: (() => void)[] = [];
  const outcome = loading(
    ({ signal }) =>
      new Promise((_, reject) =>
        signal!.addEventListener("abort", () => reject(signal!.reason))
      ),
    (run) => timers.push(run),
  );
  timers[0]!();
  const action = await outcome;
  assert.ok(action.type === "fileLoaded");
  assert.equal(action.content.state, "failed");
});

Deno.test("a reload takes the drafts with it", () => {
  const drafts: Drafts = {
    items: { 3: "yes" },
    parts: { 11: { 2: "8080" } },
    outgoing: { to: "utsikt", text: "Hi" },
  };
  const reloaded: Drafts[] = [];
  runner({
    fetch: unused,
    openEvents: unused,
    later: unused,
    reload: (drafts) => void reloaded.push(drafts),
    unpaired: unused,
    preferences: unused,
    root: UNTOUCHED,
  })({ type: "reload", drafts }, unused);
  assert.deepEqual(reloaded, [drafts]);
});

function memoryStore(): DraftStore & { readonly map: Map<string, string> } {
  const map = new Map<string, string>();
  return {
    map,
    getItem: (key) => map.get(key) ?? null,
    setItem: (key, value) => void map.set(key, value),
    removeItem: (key) => void map.delete(key),
  };
}

Deno.test("saved drafts are there for the next page, once", () => {
  const store = memoryStore();
  const drafts: Drafts = {
    items: { 3: "yes", 7: "no" },
    parts: { 11: { 1: "Me", 2: "" } },
    outgoing: { to: "utsikt", text: "Hi" },
  };
  save(() => store, drafts);
  assert.deepEqual(saved(() => store), drafts);
  assert.deepEqual(saved(() => store), NO_DRAFTS);
});

Deno.test("a store that throws loses the drafts, and nothing more", () => {
  // Storage that is off, full or not allowed must not keep the page from reloading.
  const drafts: Drafts = {
    items: { 3: "yes" },
    parts: {},
    outgoing: { to: "", text: "" },
  };
  const refuse = () => {
    throw new DOMException("No storage", "SecurityError");
  };
  const throwing: DraftStore = {
    getItem: refuse,
    setItem: refuse,
    removeItem: refuse,
  };
  for (const store of [() => throwing, refuse]) {
    assert.doesNotThrow(() => save(store, drafts));
    assert.deepEqual(saved(store), NO_DRAFTS);
  }
});

Deno.test("drafts from a page before parts have none", () => {
  const store = memoryStore();
  store.setItem(
    "ludwig.drafts",
    '{"items":{"3":"yes"},"outgoing":{"to":"","text":""}}',
  );
  assert.deepEqual(saved(() => store), {
    items: { 3: "yes" },
    parts: {},
    outgoing: { to: "", text: "" },
  });
});

Deno.test("anything but saved drafts is no drafts", () => {
  for (
    const json of [
      "not json",
      "null",
      "{}",
      '{"items":{"3":4},"outgoing":{"to":"","text":""}}',
      '{"items":{},"outgoing":{"to":1,"text":""}}',
      '{"items":{},"parts":{"11":{"1":2}},"outgoing":{"to":"","text":""}}',
      '{"items":{},"parts":null,"outgoing":{"to":"","text":""}}',
    ]
  ) {
    const store = memoryStore();
    store.setItem("ludwig.drafts", json);
    assert.deepEqual(saved(() => store), NO_DRAFTS, json);
    assert.equal(store.map.size, 0);
  }
});

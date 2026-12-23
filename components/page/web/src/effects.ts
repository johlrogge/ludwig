// Performs the page's effects: the event stream and posting what the operator does.

import type { Door, ErrorResponse, PairingResponse, View } from "./api.js";
import type { Dispatch } from "./app.js";
import {
  type Action,
  type Drafts,
  type Effect,
  NO_DRAFTS,
  type Request,
  subjectOf,
} from "./state.js";
import { apply, keep, type ThemeRoot, type ThemeStore } from "./theme.js";

/** The part of EventSource in use. */
export interface EventStream {
  readonly readyState: number;
  addEventListener(
    type: "page" | "door" | "view" | "error",
    listener: (event: MessageEvent<string>) => void,
  ): void;
}

export interface Browser {
  readonly fetch: (url: string, init: RequestInit) => Promise<Response>;
  readonly openEvents: (url: string) => EventStream;
  readonly later: (run: () => void, delayMs: number) => void;
  /** Loads the page again; `drafts` are what `saved` gives after it. */
  readonly reload: (drafts: Drafts) => void;
  /** Goes to the pairing page: this device is not, or no longer, paired. */
  readonly unpaired: () => void;
  /** Where this browser keeps the page's own preferences: `localStorage`. */
  readonly preferences: () => ThemeStore;
  /** `<html>`, whose attributes the stylesheet follows. */
  readonly root: ThemeRoot;
}

/** EventSource.CLOSED: the browser has given up and won't reconnect by itself. */
const CLOSED = 2;

const RESPONSE_MS = 10_000;

export function runner(
  browser: Browser,
): (effect: Effect, dispatch: Dispatch<Action>) => void {
  return (effect, dispatch) => {
    switch (effect.type) {
      case "connect":
        browser.later(() => connect(browser, dispatch), effect.delayMs);
        return;
      case "send":
        post(browser, effect.request).then(dispatch);
        return;
      case "load":
        load(browser, effect.url).then((content) =>
          dispatch({ type: "fileLoaded", url: effect.url, content })
        );
        return;
      case "reload":
        browser.reload(effect.drafts);
        return;
      case "theme":
        apply(browser.root, effect.theme);
        keep(browser.preferences, effect.theme);
        return;
      case "pair":
        pairing(browser).then((pairing) =>
          dispatch({ type: "pairing", pairing })
        );
        return;
      case "expect": {
        const { item, attempt, delayMs } = effect;
        browser.later(
          () => dispatch({ type: "overdue", item, attempt }),
          delayMs,
        );
        return;
      }
    }
  };
}

function connect(browser: Browser, dispatch: Dispatch<Action>): void {
  const events = browser.openEvents("/events");
  events.addEventListener("page", (event) => {
    dispatch({ type: "page", version: event.data });
  });
  events.addEventListener("door", (event) => {
    dispatch({ type: "door", door: event.data as Door });
  });
  events.addEventListener("view", (event) => {
    dispatch({ type: "view", view: JSON.parse(event.data) as View });
  });
  events.addEventListener("error", () => {
    const retrying = events.readyState !== CLOSED;
    dispatch({ type: "disconnected", retrying });
    // A stream that was refused doesn't say why; the page does, if it is for pairing.
    if (!retrying) whetherPaired(browser);
  });
}

const UNAUTHORIZED = 401;

/** Goes to pairing if the daemon says that this device isn't paired. */
async function whetherPaired(browser: Browser): Promise<void> {
  try {
    const response = await browser.fetch("/", { method: "HEAD" });
    if (response.status === UNAUTHORIZED) browser.unpaired();
  } catch {
    // No daemon to ask: the page goes on trying to connect.
  }
}

/** Always resolves, with a new pairing code or why there is none. */
async function pairing(
  browser: Browser,
): Promise<Extract<Action, { type: "pairing" }>["pairing"]> {
  const timeout = new AbortController();
  browser.later(() => timeout.abort(), RESPONSE_MS);
  try {
    const response = await browser.fetch("/pairing", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: "{}",
      signal: timeout.signal,
    });
    if (response.ok) {
      const invite = await response.json() as PairingResponse;
      return { state: "shown", invite };
    }
    return { state: "failed", error: await errorIn(response) };
  } catch {
    return { state: "failed", error: "No response from the daemon." };
  }
}

/**
 * Always resolves, with the action that tells how it went. A request without a response
 * in time is aborted, so one that still waits for a connection is never sent.
 */
async function post(
  browser: Browser,
  request: Request,
): Promise<Action> {
  const { path, body } = request;
  const item = subjectOf(request);
  const timeout = new AbortController();
  browser.later(() => timeout.abort(), RESPONSE_MS);
  try {
    const response = await browser.fetch(path, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
      signal: timeout.signal,
    });
    if (response.status === 204) return { type: "sent", item };
    if (response.status === UNAUTHORIZED) browser.unpaired();
    return { type: "failed", item, error: await errorIn(response) };
  } catch {
    const error =
      "No response from the daemon. This may or may not have been recorded. You can try again.";
    return { type: "failed", item, error };
  }
}

/** Always resolves, with the file's text or why there is none. */
async function load(
  browser: Browser,
  url: string,
): Promise<Extract<Action, { type: "fileLoaded" }>["content"]> {
  const timeout = new AbortController();
  browser.later(() => timeout.abort(), RESPONSE_MS);
  try {
    const response = await browser.fetch(url, { signal: timeout.signal });
    if (response.ok) return { state: "loaded", text: await response.text() };
    return {
      state: "failed",
      error: `The file can't be shown: ${await errorIn(response)}`,
    };
  } catch {
    return {
      state: "failed",
      error: "The file can't be shown: no response from the daemon.",
    };
  }
}

async function errorIn(response: Response): Promise<string> {
  const body = await response.text();
  try {
    const { error } = JSON.parse(body) as Partial<ErrorResponse>;
    if (error) return error;
  } catch {
    // Not from the daemon's own error path; the status is all there is to tell.
  }
  return `The daemon replied with HTTP ${response.status}.`;
}

/** Where drafts wait for the page that is loaded in place of this one. */
export interface DraftStore {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

const DRAFTS_KEY = "ludwig.drafts";

/**
 * Keeps drafts for the next page that is loaded, if the store lets it: one that is off or
 * full must not keep the page from loading. The store is a getter, since a browser that
 * keeps none throws already for `sessionStorage`.
 */
export function save(store: () => DraftStore, drafts: Drafts): void {
  try {
    store().setItem(DRAFTS_KEY, JSON.stringify(drafts));
  } catch {
    // The drafts are lost; the page that can show the daemon's views matters more.
  }
}

/**
 * Takes what the page before this one saved, once; anything else, a store that throws
 * included, is no drafts.
 */
export function saved(store: () => DraftStore): Drafts {
  try {
    const json = store().getItem(DRAFTS_KEY);
    store().removeItem(DRAFTS_KEY);
    if (json === null) return NO_DRAFTS;
    const { items, parts = {}, outgoing } = JSON.parse(json) as Partial<
      Drafts
    >;
    const isText = (value: unknown) => typeof value === "string";
    const isTexts = (value: unknown): value is Record<string, string> =>
      typeof value === "object" && value !== null &&
      Object.values(value).every(isText);
    // A page from before parts kept none.
    const valid = isTexts(items) && isTexts(outgoing) &&
      isText(outgoing?.to) && isText(outgoing?.text) &&
      typeof parts === "object" && parts !== null &&
      Object.values(parts).every(isTexts);
    return valid ? { items, parts, outgoing: outgoing! } : NO_DRAFTS;
  } catch {
    return NO_DRAFTS;
  }
}

// Performs the page's effects: the event stream and posting answers.

import type { AnswerRequest, ErrorResponse, View } from "./api.js";
import type { Dispatch } from "./app.js";
import type { Action, Effect } from "./state.js";

/** The part of EventSource in use. */
export interface EventStream {
  readonly readyState: number;
  addEventListener(
    type: "view" | "error",
    listener: (event: MessageEvent<string>) => void,
  ): void;
}

export interface Browser {
  readonly fetch: (url: string, init: RequestInit) => Promise<Response>;
  readonly openEvents: (url: string) => EventStream;
  readonly later: (run: () => void, delayMs: number) => void;
}

/** EventSource.CLOSED: the browser has given up and won't reconnect by itself. */
const CLOSED = 2;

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
    }
  };
}

function connect(browser: Browser, dispatch: Dispatch<Action>): void {
  const events = browser.openEvents("/events");
  events.addEventListener("view", (event) => {
    dispatch({ type: "view", view: JSON.parse(event.data) as View });
  });
  events.addEventListener("error", () => {
    dispatch({
      type: "disconnected",
      retrying: events.readyState !== CLOSED,
    });
  });
}

/** Always resolves, with the action that tells how it went. */
async function post(
  browser: Browser,
  request: AnswerRequest,
): Promise<Action> {
  const { question } = request;
  try {
    const response = await browser.fetch("/answers", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(request),
    });
    if (response.status === 204) return { type: "sent", question };
    return { type: "failed", question, error: await errorIn(response) };
  } catch {
    const error =
      "No reply from the daemon, so the answer may not be recorded.";
    return { type: "failed", question, error };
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

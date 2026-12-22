// The pairing page, which a device that isn't paired gets on the network door: the code
// that the page on Ludwig's computer shows, and a name for the device. Pure, like the page.

import type { ErrorResponse, PairRequest } from "./api.js";
import type { Step } from "./app.js";
import { type EventOn, type View, viewsOf } from "./view.js";

export interface PairState {
  readonly code: string;
  readonly name: string;
  readonly attempt: null | { readonly phase: "sending" } | {
    readonly phase: "failed";
    readonly error: string;
  };
}

export type PairAction =
  | { readonly type: "code"; readonly code: string }
  | { readonly type: "name"; readonly name: string }
  | { readonly type: "pair" }
  | { readonly type: "paired" }
  | { readonly type: "failed"; readonly error: string };

export type PairEffect =
  /** Gives "paired" or "failed". */
  | { readonly type: "send"; readonly body: PairRequest }
  /** Goes to the page, as a paired device. */
  | { readonly type: "enter" };

export interface PairScreen {
  readonly title: string;
  readonly body: readonly View<PairAction>[];
}

const h = viewsOf<PairAction>();

/** The code comes in the fragment of the link that Ludwig's page shows, `#<code>`. */
export function init(hash: string): Step<PairState, PairEffect> {
  const code = decodeURIComponent(hash.replace(/^#/, ""));
  return { state: { code, name: "", attempt: null }, effects: [] };
}

/** What is typed, or null when it can't be sent now. */
export function pairRequest(state: PairState): PairRequest | null {
  const code = state.code.trim();
  const name = state.name.trim();
  const sending = state.attempt?.phase === "sending";
  return sending || code === "" || name === "" ? null : { code, name };
}

export function update(
  state: PairState,
  action: PairAction,
): Step<PairState, PairEffect> {
  switch (action.type) {
    case "code":
      return still({ ...state, code: action.code });
    case "name":
      return still({ ...state, name: action.name });
    case "pair": {
      const body = pairRequest(state);
      if (body === null) return still(state);
      return {
        state: { ...state, attempt: { phase: "sending" } },
        effects: [{ type: "send", body }],
      };
    }
    case "paired":
      return { state, effects: [{ type: "enter" }] };
    case "failed":
      return still({
        ...state,
        attempt: { phase: "failed", error: action.error },
      });
  }
}

function still(state: PairState): Step<PairState, PairEffect> {
  return { state, effects: [] };
}

const onEnter = (event: EventOn<"input", "keydown">): PairAction | null =>
  event.key === "Enter" ? { type: "pair" } : null;

export function view(state: PairState): PairScreen {
  const { attempt } = state;
  return {
    title: "Pair this device: Ludwig",
    body: [
      h(
        "div",
        { class: "page pair" },
        h("header", { class: "top" }, h("h1", {}, "Ludwig")),
        h(
          "section",
          { class: "pairing", "aria-labelledby": "pair" },
          h("h2", { id: "pair" }, "Pair this device"),
          h(
            "p",
            { class: "note" },
            "Ludwig's page on its own computer shows the code, under Devices.",
          ),
          h("label", { for: "code" }, "Code"),
          h("input", {
            id: "code",
            name: "code",
            value: state.code,
            autocomplete: "off",
            on: {
              input: ({ currentTarget }) => ({
                type: "code",
                code: currentTarget.value,
              }),
              keydown: onEnter,
            },
          }),
          h("label", { for: "name" }, "This device's name"),
          h("input", {
            id: "name",
            name: "name",
            value: state.name,
            on: {
              input: ({ currentTarget }) => ({
                type: "name",
                name: currentTarget.value,
              }),
              keydown: onEnter,
            },
          }),
          h(
            "div",
            { class: "acts" },
            h("button", {
              type: "button",
              disabled: pairRequest(state) === null,
              on: { click: { type: "pair" } },
            }, attempt?.phase === "sending" ? "Pairing…" : "Pair"),
          ),
          attempt?.phase === "failed"
            ? h("p", { class: "error", role: "alert" }, attempt.error)
            : null,
        ),
      ),
    ],
  };
}

/** The part of the browser that pairing uses. */
export interface PairBrowser {
  readonly fetch: (url: string, init: RequestInit) => Promise<Response>;
  /** Goes to the page. */
  readonly enter: () => void;
}

export function runner(
  browser: PairBrowser,
): (effect: PairEffect, dispatch: (action: PairAction) => void) => void {
  return (effect, dispatch) => {
    switch (effect.type) {
      case "send":
        pair(browser, effect.body).then(dispatch);
        return;
      case "enter":
        browser.enter();
        return;
    }
  };
}

/** Always resolves, with how it went. */
async function pair(
  browser: PairBrowser,
  body: PairRequest,
): Promise<PairAction> {
  try {
    const response = await browser.fetch("/pair", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    if (response.status === 204) return { type: "paired" };
    const text = await response.text();
    try {
      const { error } = JSON.parse(text) as Partial<ErrorResponse>;
      if (error) return { type: "failed", error };
    } catch {
      // Not from the daemon's own error path.
    }
    return {
      type: "failed",
      error: `The daemon replied with HTTP ${response.status}.`,
    };
  } catch {
    return { type: "failed", error: "No response from the daemon." };
  }
}

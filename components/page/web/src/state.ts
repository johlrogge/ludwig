// The page's state: the daemon's latest view as it came, plus the page's own UI state.

import type {
  Item,
  LaterRequest,
  ReadRequest,
  ReplyRequest,
  View,
} from "./api.js";
import type { Step } from "./app.js";

export interface State {
  /** Null until the first view arrives. */
  readonly view: View | null;
  /** Live only once a view has arrived on the current connection. */
  readonly connection: "connecting" | "live" | "lost";
  /** The page's side of each open item, put off or not, by item id. */
  readonly work: Readonly<Record<number, Work>>;
  /** Text typed for items that closed before it was known to be recorded. */
  readonly closed: readonly ClosedDraft[];
}

export interface Work {
  /** What is typed in the item's box. */
  readonly text: string;
  /** The last thing done with the item, until it is over. */
  readonly attempt: Attempt | null;
}

export type Attempt =
  | { readonly act: Act; readonly phase: "sending" | "sent" }
  | { readonly act: Act; readonly phase: "failed"; readonly error: string };

export interface ClosedDraft {
  readonly item: Item;
  readonly text: string;
  /** While "sending", the response can still say that the text was recorded. */
  readonly phase: "sending" | "unsent";
}

/** What can be done with an item. */
export type Act = "reply" | "read" | "putOff" | "takeBack";

export type Request =
  | { readonly path: "/replies"; readonly body: ReplyRequest }
  | { readonly path: "/read"; readonly body: ReadRequest }
  | { readonly path: "/later"; readonly body: LaterRequest };

export type Action =
  | { readonly type: "view"; readonly view: View }
  | { readonly type: "disconnected"; readonly retrying: boolean }
  | { readonly type: "draft"; readonly item: number; readonly text: string }
  | { readonly type: "act"; readonly item: number; readonly act: Act }
  | { readonly type: "sent"; readonly item: number }
  | { readonly type: "failed"; readonly item: number; readonly error: string }
  | { readonly type: "dismiss"; readonly item: number };

export type Effect =
  | { readonly type: "connect"; readonly delayMs: number }
  | { readonly type: "send"; readonly request: Request };

const RECONNECT_MS = 3000;

export const init: Step<State, Effect> = {
  state: { view: null, connection: "connecting", work: {}, closed: [] },
  effects: [{ type: "connect", delayMs: 0 }],
};

type Place = "waiting" | "later" | "closed";

interface ActRules {
  /** Where the item is once the view shows the result. */
  readonly lands: Place;
  /** Null when there is nothing to send. */
  readonly request: (item: number, text: string) => Request | null;
}

const ACTS: Readonly<Record<Act, ActRules>> = {
  reply: {
    lands: "closed",
    request: (item, text) =>
      text.trim() === "" ? null : { path: "/replies", body: { item, text } },
  },
  read: {
    lands: "closed",
    request: (item) => ({ path: "/read", body: { item } }),
  },
  putOff: {
    lands: "later",
    request: (item) => ({ path: "/later", body: { item, later: true } }),
  },
  takeBack: {
    lands: "waiting",
    request: (item) => ({ path: "/later", body: { item, later: false } }),
  },
};

const UNTOUCHED: Work = { text: "", attempt: null };

export function workOn(state: State, item: number): Work {
  return state.work[item] ?? UNTOUCHED;
}

/** In flight, or closed but still in the view. */
export function isBusy({ attempt }: Work): boolean {
  return attempt !== null && attempt.phase !== "failed";
}

/** The request for an act, or null when it can't be done now. */
export function requestFor(
  item: number,
  act: Act,
  work: Work,
): Request | null {
  return isBusy(work) ? null : ACTS[act].request(item, work.text);
}

export function update(state: State, action: Action): Step<State, Effect> {
  switch (action.type) {
    case "view":
      return still({
        view: action.view,
        connection: "live",
        work: Object.fromEntries(
          openItems(action.view).map(({ id }) => [
            id,
            settled(workOn(state, id), placeOf(action.view, id)),
          ]),
        ),
        closed: [...state.closed, ...closedBy(state, action.view)],
      });
    case "disconnected":
      return {
        state: { ...state, connection: "lost" },
        effects: action.retrying
          ? []
          : [{ type: "connect", delayMs: RECONNECT_MS }],
      };
    case "draft":
      return still(withWork(state, action.item, { text: action.text }));
    case "act": {
      const { item, act } = action;
      const work = state.work[item];
      const request = work ? requestFor(item, act, work) : null;
      if (request === null) return still(state);
      return {
        state: withWork(state, item, { attempt: { act, phase: "sending" } }),
        effects: [{ type: "send", request }],
      };
    }
    case "sent":
      return still({
        ...withResult(state, action.item, { phase: "sent" }),
        closed: state.closed.filter((c) =>
          c.item.id !== action.item || c.phase !== "sending"
        ),
      });
    case "failed":
      return still({
        ...withResult(state, action.item, {
          phase: "failed",
          error: action.error,
        }),
        closed: state.closed.map((c) =>
          c.item.id === action.item ? { ...c, phase: "unsent" } : c
        ),
      });
    case "dismiss":
      return still({
        ...state,
        closed: state.closed.filter((c) => c.item.id !== action.item),
      });
  }
}

function still(state: State): Step<State, Effect> {
  return { state, effects: [] };
}

function openItems(view: View | null): readonly Item[] {
  return view === null ? [] : [...view.waiting, ...view.later];
}

function placeOf(view: View | null, item: number): Place {
  const has = (items: readonly Item[] = []) =>
    items.some(({ id }) => id === item);
  if (has(view?.waiting)) return "waiting";
  return has(view?.later) ? "later" : "closed";
}

/**
 * Drops an attempt that is over. One in flight stays until its response. One that seemed
 * to fail is over if the item is where it was to land after all. One that is recorded is
 * over at once, except that a closing one waits for the view without the item: closing
 * is final, so that view always comes. A move can be undone elsewhere before any view
 * shows it, and doing it twice is harmless.
 */
function settled(work: Work, place: Place): Work {
  const { attempt } = work;
  if (attempt === null || attempt.phase === "sending") return work;
  const { lands } = ACTS[attempt.act];
  const over = attempt.phase === "sent" ? lands !== "closed" : lands === place;
  return over ? { ...work, attempt: null } : work;
}

/** What was typed, but isn't known to be recorded, for items the new view closes. */
function closedBy(state: State, next: View): ClosedDraft[] {
  return openItems(state.view).flatMap((item) => {
    const { text, attempt } = workOn(state, item.id);
    // Only a reply records the text.
    const reply = attempt?.act === "reply" ? attempt.phase : null;
    const isOpen = placeOf(next, item.id) !== "closed";
    return isOpen || reply === "sent" || text.trim() === ""
      ? []
      : [{ item, text, phase: reply === "sending" ? "sending" : "unsent" }];
  });
}

/** Changes the work on an open item; a closed one has none to change. */
function withWork(state: State, item: number, change: Partial<Work>): State {
  const work = state.work[item];
  if (!work) return state;
  return {
    ...state,
    work: { ...state.work, [item]: { ...work, ...change } },
  };
}

function withResult(
  state: State,
  item: number,
  result: { phase: "sent" } | { phase: "failed"; error: string },
): State {
  const work = state.work[item];
  if (!work?.attempt) return state;
  const attempt: Attempt = { act: work.attempt.act, ...result };
  return withWork(
    state,
    item,
    settled({ ...work, attempt }, placeOf(state.view, item)),
  );
}

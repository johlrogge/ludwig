// The page's state: the daemon's latest view as it came, plus the page's own UI state.

import type {
  Item,
  LaterRequest,
  Managed,
  Message,
  MessageRequest,
  ReadRequest,
  ReplyRequest,
  Run,
  StartRequest,
  StopRequest,
  View,
} from "./api.js";
import type { Step } from "./app.js";

export interface State {
  /** Null until the first view arrives. */
  readonly view: View | null;
  /** Live only once a view has arrived on the current connection. */
  readonly connection: "connecting" | "live" | "lost";
  /** The page's side of each open item, by item id. */
  readonly work: Readonly<Record<number, Work>>;
  /** Text typed for items that closed before it was known to be recorded. */
  readonly closed: readonly ClosedDraft[];
  /** The message being written to a repo. */
  readonly outgoing: Outgoing;
  /** The page's side of each managed repo, by its name. */
  readonly runs: ReadonlyMap<string, RunWork>;
  /** Whether the sessions that aren't known to run are unfolded. */
  readonly unfolded: boolean;
}

/** What can be answered: an item for the operator, or a message between repos. */
export type Answerable = Item | Message;

export interface Work {
  /** What is typed in the item's box. */
  readonly text: string;
  /** The last thing done with the item, until it is over. */
  readonly attempt: Attempt | null;
}

/** How far a request has come. */
export type Progress =
  | { readonly phase: "sending" | "sent" }
  | { readonly phase: "failed"; readonly error: string };

export type Attempt = { readonly act: Act } & Progress;

export interface Outgoing {
  readonly to: string;
  readonly text: string;
  readonly attempt: Progress | null;
}

/** What can be done with a managed repo. */
export type RunAct = "start" | "continue" | "stop";

export interface RunWork {
  /** Whether the page asks if the run that is shown should be stopped. */
  readonly asking: boolean;
  /** The last thing done with the repo, until it is over. */
  readonly attempt: RunAttempt | null;
}

export type RunAttempt = {
  readonly act: RunAct;
  /** Whether a view has shown another run since it was sent. */
  readonly shown: boolean;
} & Progress;

export interface ClosedDraft {
  readonly item: Answerable;
  /** Where the item was while it was open. */
  readonly from: Place;
  readonly text: string;
  /** While "sending", the response can still say that the text was recorded. */
  readonly phase: "sending" | "unsent";
}

/** What can be done with an item. */
export type Act = "reply" | "read" | "putOff" | "takeBack";

export type Request =
  | { readonly path: "/replies"; readonly body: ReplyRequest }
  | { readonly path: "/read"; readonly body: ReadRequest }
  | { readonly path: "/later"; readonly body: LaterRequest }
  | { readonly path: "/messages"; readonly body: MessageRequest }
  | { readonly path: "/start"; readonly body: StartRequest }
  | { readonly path: "/stop"; readonly body: StopRequest };

/** What a request is about: an open item, the outgoing message, or a managed repo. */
export type Subject = number | "outgoing" | { readonly repo: string };

export type Action =
  | { readonly type: "view"; readonly view: View }
  | { readonly type: "disconnected"; readonly retrying: boolean }
  | { readonly type: "draft"; readonly item: number; readonly text: string }
  | { readonly type: "act"; readonly item: number; readonly act: Act }
  | {
    readonly type: "write";
    readonly change: Partial<Pick<Outgoing, "to" | "text">>;
  }
  | { readonly type: "sendOutgoing" }
  | {
    readonly type: "askStop";
    readonly repo: string;
    readonly asking: boolean;
  }
  | { readonly type: "run"; readonly repo: string; readonly act: RunAct }
  | {
    readonly type: "overdue";
    readonly repo: string;
    readonly attempt: RunAttempt;
  }
  | { readonly type: "sent"; readonly item: Subject }
  | { readonly type: "failed"; readonly item: Subject; readonly error: string }
  | { readonly type: "dismiss"; readonly item: number }
  | { readonly type: "unfolded"; readonly open: boolean };

export type Effect =
  | { readonly type: "connect"; readonly delayMs: number }
  | { readonly type: "send"; readonly request: Request }
  /** Gives "overdue" after the delay. */
  | {
    readonly type: "expect";
    readonly repo: string;
    readonly attempt: RunAttempt;
    readonly delayMs: number;
  };

const RECONNECT_MS = 3000;

/** How long an accepted start or stop may take to show. */
const SHOW_MS = 30_000;

export const init: Step<State, Effect> = {
  state: {
    view: null,
    connection: "connecting",
    work: {},
    closed: [],
    outgoing: { to: "", text: "", attempt: null },
    runs: new Map(),
    unfolded: false,
  },
  effects: [{ type: "connect", delayMs: 0 }],
};

type Place = "waiting" | "later" | "messages" | "closed";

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
export function isBusy(
  { attempt }: { readonly attempt: Progress | null },
): boolean {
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

/** The request for the outgoing message, or null when it can't be sent now. */
export function outgoingRequest(outgoing: Outgoing): Request | null {
  const to = outgoing.to.trim();
  const { text } = outgoing;
  return isBusy(outgoing) || to === "" || text.trim() === ""
    ? null
    : { path: "/messages", body: { to, text } };
}

interface RunRules {
  /** The repo's states that are its result. */
  readonly lands: readonly Run["state"][];
  /** Null when it can't be done with what runs now. */
  readonly request: (repo: Managed) => Request | null;
}

/** Only where it is known that nothing runs. */
export function canStart({ listed, run }: Managed): boolean {
  return listed && (run.state === "stopped" || run.state === "failed");
}

function startRequest(repo: Managed, resume: boolean): Request | null {
  return canStart(repo)
    ? { path: "/start", body: { repo: repo.name, resume } }
    : null;
}

const RUN_ACTS: Readonly<Record<RunAct, RunRules>> = {
  start: {
    lands: ["running"],
    request: (repo) => startRequest(repo, false),
  },
  continue: {
    lands: ["running"],
    request: (repo) => startRequest(repo, true),
  },
  stop: {
    lands: ["stopped", "failed"],
    request: ({ name, run }) =>
      run.state === "running"
        ? { path: "/stop", body: { repo: name, run: run.id } }
        : null,
  },
};

const IDLE: RunWork = { asking: false, attempt: null };

export function runWorkOn(state: State, repo: string): RunWork {
  return state.runs.get(repo) ?? IDLE;
}

/**
 * The request for an act on a managed repo, or null when it can't be done now. A stop
 * takes a question on screen, which goes when the run does: so the run it names is the
 * one that the question was about.
 */
export function runRequest(
  state: State,
  repo: string,
  act: RunAct,
): Request | null {
  const work = runWorkOn(state, repo);
  const managed = managedOf(state.view, repo);
  if (managed === null || isBusy(work)) return null;
  const confirmed = work.asking && state.connection === "live";
  return act === "stop" && !confirmed ? null : RUN_ACTS[act].request(managed);
}

export function subjectOf({ body }: Request): Subject {
  if ("item" in body) return body.item;
  return "repo" in body ? { repo: body.repo } : "outgoing";
}

export function update(state: State, action: Action): Step<State, Effect> {
  switch (action.type) {
    case "view":
      return still({
        ...state,
        view: action.view,
        connection: "live",
        work: Object.fromEntries(
          openItems(action.view).map(({ id }) => [
            id,
            settled(workOn(state, id), placeOf(action.view, id)),
          ]),
        ),
        closed: [...state.closed, ...closedBy(state, action.view)],
        runs: runsIn(state, action.view),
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
    case "write":
      return still(withOutgoing(state, action.change));
    case "sendOutgoing": {
      const request = outgoingRequest(state.outgoing);
      if (request === null) return still(state);
      return {
        state: withOutgoing(state, { attempt: { phase: "sending" } }),
        effects: [{ type: "send", request }],
      };
    }
    case "unfolded":
      return still({ ...state, unfolded: action.open });
    case "askStop": {
      const { repo, asking } = action;
      const canAsk = runOf(state.view, repo)?.state === "running" &&
        !isBusy(runWorkOn(state, repo));
      return still(withRun(state, repo, { asking: asking && canAsk }));
    }
    case "run": {
      const { repo, act } = action;
      const request = runRequest(state, repo, act);
      if (request === null) return still(state);
      return {
        state: withRun(state, repo, {
          asking: false,
          attempt: { act, shown: false, phase: "sending" },
        }),
        effects: [{ type: "send", request }],
      };
    }
    case "overdue": {
      const { repo, attempt } = action;
      // The same object, or it is about an attempt that is over.
      return runWorkOn(state, repo).attempt === attempt
        ? still(withRun(state, repo, {
          attempt: { ...attempt, phase: "failed", error: NOT_SHOWN },
        }))
        : still(state);
    }
    case "sent":
      if (typeof action.item === "object") {
        return accepted(state, action.item.repo);
      }
      if (action.item === "outgoing") {
        return still(withOutgoing(state, { text: "", attempt: null }));
      }
      return still({
        ...withResult(state, action.item, { phase: "sent" }),
        closed: state.closed.filter((c) =>
          c.item.id !== action.item || c.phase !== "sending"
        ),
      });
    case "failed":
      if (typeof action.item === "object") {
        return still(refused(state, action.item.repo, action.error));
      }
      if (action.item === "outgoing") {
        const { error } = action;
        return still(
          withOutgoing(state, { attempt: { phase: "failed", error } }),
        );
      }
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

function withOutgoing(state: State, change: Partial<Outgoing>): State {
  return { ...state, outgoing: { ...state.outgoing, ...change } };
}

const NOT_SHOWN =
  "The daemon accepted this, but it didn't show here in time. You can try again.";

function managedOf(view: View | null, repo: string): Managed | null {
  return view?.managed.find(({ name }) => name === repo) ?? null;
}

function runOf(view: View | null, repo: string): Run | null {
  return managedOf(view, repo)?.run ?? null;
}

function isSameRun(a: Run, b: Run): boolean {
  if (a.state === "running" && b.state === "running") {
    return a.id === b.id;
  }
  if (a.state === "failed" && b.state === "failed") {
    return a.at === b.at && a.why === b.why;
  }
  return a.state === b.state;
}

/** The work on the repos in the next view. */
function runsIn(state: State, next: View): State["runs"] {
  return new Map(next.managed.map(({ name, run }) => {
    const work = runWorkOn(state, name);
    const before = runOf(state.view, name);
    return [
      name,
      before === null || isSameRun(before, run) ? work : afterChange(work, run),
    ];
  }));
}

/**
 * Another run than before, whichever it is, takes back the question and ends an accepted
 * attempt. One in flight stays until its response, and a failure stays to explain itself
 * unless this is what the attempt was for.
 */
function afterChange({ attempt }: RunWork, run: Run): RunWork {
  const over = attempt === null || attempt.phase === "sent" ||
    (attempt.phase === "failed" && isResult(attempt.act, run));
  return { asking: false, attempt: over ? null : { ...attempt, shown: true } };
}

function isResult(act: RunAct, run: Run): boolean {
  return RUN_ACTS[act].lands.includes(run.state);
}

/** Accepted: over if the change has shown, else it waits for it, but not for good. */
function accepted(state: State, repo: string): Step<State, Effect> {
  const { attempt } = runWorkOn(state, repo);
  if (attempt === null) return still(state);
  if (attempt.shown) return still(withRun(state, repo, { attempt: null }));
  const waiting: RunAttempt = { ...attempt, phase: "sent" };
  return {
    state: withRun(state, repo, { attempt: waiting }),
    effects: [{ type: "expect", repo, attempt: waiting, delayMs: SHOW_MS }],
  };
}

/** Failed, unless the view shows that it was done after all. */
function refused(state: State, repo: string, error: string): State {
  const { attempt } = runWorkOn(state, repo);
  const run = runOf(state.view, repo);
  if (attempt === null || run === null) return state;
  return withRun(state, repo, {
    attempt: isResult(attempt.act, run)
      ? null
      : { ...attempt, phase: "failed", error },
  });
}

/** Changes the work on a managed repo; another one has none to change. */
function withRun(state: State, repo: string, change: Partial<RunWork>): State {
  const work = state.runs.get(repo);
  if (!work) return state;
  return {
    ...state,
    runs: new Map(state.runs).set(repo, { ...work, ...change }),
  };
}

function openItems(view: View | null): readonly Answerable[] {
  return view === null
    ? []
    : [...view.waiting, ...view.later, ...openMessages(view)];
}

function openMessages(view: View): readonly Message[] {
  return view.messages.filter(({ open }) => open);
}

function placeOf(view: View | null, item: number): Place {
  if (view === null) return "closed";
  const has = (items: readonly Answerable[]) =>
    items.some(({ id }) => id === item);
  if (has(view.waiting)) return "waiting";
  if (has(view.later)) return "later";
  return has(openMessages(view)) ? "messages" : "closed";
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
    return isOpen || reply === "sent" || text.trim() === "" ? [] : [{
      item,
      from: placeOf(state.view, item.id),
      text,
      phase: reply === "sending" ? "sending" : "unsent",
    }];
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
  result: Progress,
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

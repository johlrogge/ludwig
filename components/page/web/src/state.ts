// The page's state: the daemon's latest view as it came, plus the page's own UI state.

import type {
  AmendRequest,
  AnswersRequest,
  Door,
  DraftsRequest,
  Item,
  LaterRequest,
  Managed,
  Message,
  MessageRequest,
  PairingResponse,
  Part,
  ReadRequest,
  ReplyRequest,
  RevokeRequest,
  Run,
  RunAnswerRequest,
  Stage,
  StartRequest,
  StopRequest,
  View,
  WorkRequest,
} from "./api.js";
import type { Step } from "./app.js";
import type { Theme } from "./theme.js";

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
  /**
   * The repos whose issues that aren't being worked on are unfolded, by name; the page's
   * own, kept across views.
   */
  readonly issuesUnfolded: ReadonlySet<string>;
  /** The repos whose goals are unfolded, by name; the page's own, kept across views. */
  readonly goalsUnfolded: ReadonlySet<string>;
  /** The repos whose roadmaps are unfolded, by name; the same. */
  readonly roadmapUnfolded: ReadonlySet<string>;
  /** Issues being handed to their repo with "work on this", by `cardKey`. */
  readonly handing: ReadonlyMap<string, Handing>;
  /** The cards opened to show their text, by `cardKey`; the page's own, kept across views. */
  readonly opened: ReadonlySet<string>;
  /**
   * Text files that were opened to show them on the page, by their url. A file is as it
   * was when it was sent, so what was loaded stays.
   */
  readonly files: ReadonlyMap<string, ShownFile>;
  /**
   * The version of the page that runs, as the daemon that served it gave it. A daemon that
   * serves another one has views that this code may not be able to show.
   */
  readonly version: string;
  /** Whether the daemon serves another page, which is being loaded in place of this one. */
  readonly outdated: boolean;
  /** Which door the page came through, once the daemon has said. */
  readonly door: Door | null;
  /** Pairing a device, on this computer's page. */
  readonly pairing: Pairing;
  /**
   * Requests whose only result is how far they came, by the key of their subject, until
   * the view shows them done: revoking a device, answering a run.
   */
  readonly tracked: ReadonlyMap<string, Progress>;
  /** How this browser shows the page's colors; its own choice, never the daemon's. */
  readonly theme: Theme;
  /** The answers whose box to amend them is open, by `amendKey`. */
  readonly amending: ReadonlyMap<string, Amending>;
  /** The answers whose earlier texts are unfolded, by `amendKey`; the page's own. */
  readonly earlier: ReadonlySet<string>;
}

/** An answer of the operator's that he amends: a part of a question to him. */
export interface AnswerSubject {
  readonly item: number;
  readonly part: number;
}

/** The box to amend an answer, open. */
export interface Amending {
  readonly text: string;
  /** Until the amendment is recorded, or while its failure says why. */
  readonly attempt: Progress | null;
}

/** A pairing code, from asking for one until the operator closes it. */
export type Pairing =
  | { readonly state: "closed" | "asking" }
  | { readonly state: "shown"; readonly invite: PairingResponse }
  | { readonly state: "failed"; readonly error: string };

/** What was typed, kept across a reload. */
export interface Drafts {
  /** By item id. */
  readonly items: Readonly<Record<number, string>>;
  /**
   * Typed in the boxes of questions in several parts and not saved: by item id, then by
   * part.
   */
  readonly parts: Readonly<Record<number, PartTexts>>;
  readonly outgoing: Pick<Outgoing, "to" | "text">;
}

export interface ShownFile {
  readonly open: boolean;
  readonly content: FileContent;
}

/** A text file, as far as it is loaded. */
export type FileContent =
  | { readonly state: "loading" }
  | { readonly state: "loaded"; readonly text: string }
  | { readonly state: "failed"; readonly error: string };

/** What can be answered: an item for the operator, or a message between repos. */
export type Answerable = Item | Message;

/** What is in the boxes of a question in several parts, by part. */
export type PartTexts = Readonly<Record<number, string>>;

export interface Work {
  /** What is typed in the item's box. */
  readonly text: string;
  /**
   * Of a question in several parts, what was typed in this page in the box of a part not
   * answered yet, until the daemon keeps it as the part's draft. A box shows what was
   * typed, else the draft. Empty for anything else.
   */
  readonly parts: PartTexts;
  /** The drafts that the daemon keeps of the parts, as the view shows them. */
  readonly saved: PartTexts;
  /** The parts not answered yet, of a question in several parts. */
  readonly open: readonly number[];
  /** The last thing done with the item, until it is over. */
  readonly attempt: Attempt | null;
  /** What was typed before a chosen option took its place, while that is sent. */
  readonly typed: string | null;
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

/** A request whose result shows in a later view. */
export type Pending = {
  /** Whether a view has shown its result, or another change, since it was sent. */
  readonly shown: boolean;
} & Progress;

export type RunAttempt = { readonly act: RunAct } & Pending;

/** A card that is being handed to its repo. */
export interface Handing {
  readonly card: CardSubject;
  readonly attempt: Pending;
}

export interface ClosedDraft {
  readonly item: Answerable;
  /** Where the item was while it was open. */
  readonly from: Place;
  readonly text: string;
  /** While "sending", the response can still say that the text was recorded. */
  readonly phase: "sending" | "unsent";
}

/**
 * What can be done with an item. A question in several parts is answered by `submit`: the
 * parts whose boxes are filled; `save` keeps its boxes on the daemon, for later.
 */
export type Act = "reply" | "submit" | "save" | "read" | "putOff" | "takeBack";

export type Request =
  | { readonly path: "/replies"; readonly body: ReplyRequest }
  | { readonly path: "/answers"; readonly body: AnswersRequest }
  | { readonly path: "/amendments"; readonly body: AmendRequest }
  | { readonly path: "/drafts"; readonly body: DraftsRequest }
  | { readonly path: "/read"; readonly body: ReadRequest }
  | { readonly path: "/later"; readonly body: LaterRequest }
  | { readonly path: "/messages"; readonly body: MessageRequest }
  | { readonly path: "/start"; readonly body: StartRequest }
  | { readonly path: "/stop"; readonly body: StopRequest }
  | { readonly path: "/work"; readonly body: WorkRequest }
  | { readonly path: "/revoke"; readonly body: RevokeRequest }
  | { readonly path: "/runs"; readonly body: RunAnswerRequest };

/** A managed repo. */
export interface RepoSubject {
  readonly repo: string;
}

/** An issue of a repo, as its card shows it. */
export interface CardSubject {
  readonly repo: string;
  readonly issue: number;
}

/** What waits for a view to show its result. */
export type Expected = RepoSubject | CardSubject;

/** What a request is about whose only result is how far it came, by its key. */
export interface Tracked {
  readonly tracked: string;
}

/** An amendment of an answer, by `amendKey`. */
export interface Amendment {
  readonly amendment: string;
}

/**
 * What a request is about: an open item, the outgoing message, a repo, a card, what is
 * tracked, or an amendment.
 */
export type Subject = number | "outgoing" | Expected | Tracked | Amendment;

export type Action =
  | { readonly type: "view"; readonly view: View }
  | { readonly type: "disconnected"; readonly retrying: boolean }
  /** The version of the page that the daemon serves. */
  | { readonly type: "page"; readonly version: string }
  | { readonly type: "draft"; readonly item: number; readonly text: string }
  /** Types in the box of a part, or fills it with one of the answers the part offers. */
  | {
    readonly type: "draftPart";
    readonly item: number;
    readonly part: number;
    readonly text: string;
  }
  | { readonly type: "act"; readonly item: number; readonly act: Act }
  /** Answers with one of the answers the question offers, as if it were typed and sent. */
  | { readonly type: "choose"; readonly item: number; readonly text: string }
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
  | { readonly type: "work"; readonly card: CardSubject }
  | {
    readonly type: "overdue";
    readonly item: Expected;
    readonly attempt: Pending;
  }
  | { readonly type: "sent"; readonly item: Subject }
  | { readonly type: "failed"; readonly item: Subject; readonly error: string }
  | { readonly type: "dismiss"; readonly item: number }
  /** Takes away a card's failed attempt, once the operator has read it. */
  | { readonly type: "dismissHanding"; readonly card: CardSubject }
  | { readonly type: "unfolded"; readonly open: boolean }
  /** Unfolds a repo's issues that aren't being worked on, or folds them. */
  | {
    readonly type: "issuesUnfolded";
    readonly repo: string;
    readonly open: boolean;
  }
  /** Unfolds a repo's goals, or folds them. */
  | {
    readonly type: "goalsUnfolded";
    readonly repo: string;
    readonly open: boolean;
  }
  /** Unfolds a repo's roadmap, or folds it. */
  | {
    readonly type: "roadmapUnfolded";
    readonly repo: string;
    readonly open: boolean;
  }
  /** Opens a card to show its text, or closes it. */
  | {
    readonly type: "opened";
    readonly card: CardSubject;
    readonly open: boolean;
  }
  /** Opens a text file to show it on the page, or closes it. */
  | { readonly type: "showFile"; readonly url: string; readonly open: boolean }
  | {
    readonly type: "fileLoaded";
    readonly url: string;
    readonly content: Exclude<FileContent, { state: "loading" }>;
  }
  /** Which door the page came through. */
  | { readonly type: "door"; readonly door: Door }
  /** Asks for a code that pairs a device. */
  | { readonly type: "pairDevice" }
  | {
    readonly type: "pairing";
    readonly pairing: Extract<Pairing, { state: "shown" | "failed" }>;
  }
  | { readonly type: "closePairing" }
  | { readonly type: "revoke"; readonly device: number }
  /** The operator's yes or no to a run of a command with a secret. */
  | { readonly type: "answerRun"; readonly id: number; readonly run: boolean }
  | { readonly type: "theme"; readonly theme: Theme }
  /** Opens the box to amend an answer, with its text, or closes it. */
  | {
    readonly type: "amend";
    readonly answer: AnswerSubject;
    readonly open: boolean;
  }
  | {
    readonly type: "amendText";
    readonly answer: AnswerSubject;
    readonly text: string;
  }
  | { readonly type: "sendAmend"; readonly answer: AnswerSubject }
  /** Unfolds the earlier texts of an amended answer, or folds them. */
  | {
    readonly type: "earlier";
    readonly answer: AnswerSubject;
    readonly open: boolean;
  };

export type Effect =
  | { readonly type: "connect"; readonly delayMs: number }
  | { readonly type: "send"; readonly request: Request }
  /** Gives "overdue" after the delay. */
  | {
    readonly type: "expect";
    readonly item: Expected;
    readonly attempt: Pending;
    readonly delayMs: number;
  }
  /** Gives "fileLoaded". */
  | { readonly type: "load"; readonly url: string }
  /** Loads the page again, with what was typed. */
  | { readonly type: "reload"; readonly drafts: Drafts }
  /** Gives "pairing". */
  | { readonly type: "pair" }
  /** Shows the page in these colors, and keeps the choice in this browser. */
  | { readonly type: "theme"; readonly theme: Theme };

const UNTOUCHED: Work = {
  text: "",
  parts: {},
  saved: {},
  open: [],
  attempt: null,
  typed: null,
};

const RECONNECT_MS = 3000;

/** How long an accepted start, stop or work on an issue may take to show. */
const SHOW_MS = 30_000;

export const NO_DRAFTS: Drafts = {
  items: {},
  parts: {},
  outgoing: { to: "", text: "" },
};

/**
 * The start of the page of this version, with what was typed before a reload; it stays
 * for the items still open. The theme is the one this browser keeps, already shown.
 */
export function initWith(
  version: string,
  { items, parts, outgoing }: Drafts,
  theme: Theme,
): Step<State, Effect> {
  const ids = new Set([...Object.keys(items), ...Object.keys(parts)]);
  return {
    state: {
      view: null,
      connection: "connecting",
      work: Object.fromEntries(
        [...ids].map((id) => [id, {
          ...UNTOUCHED,
          text: items[Number(id)] ?? "",
          parts: parts[Number(id)] ?? {},
        }]),
      ),
      closed: [],
      outgoing: { ...outgoing, attempt: null },
      runs: new Map(),
      unfolded: false,
      issuesUnfolded: new Set(),
      goalsUnfolded: new Set(),
      roadmapUnfolded: new Set(),
      handing: new Map(),
      opened: new Set(),
      files: new Map(),
      version,
      outdated: false,
      door: null,
      pairing: { state: "closed" },
      tracked: new Map(),
      theme,
      amending: new Map(),
      earlier: new Set(),
    },
    effects: [{ type: "connect", delayMs: 0 }],
  };
}

/**
 * What was typed: for an item whose chosen option is being sent, what it took the place
 * of. Not an outgoing message that is being sent or was: it would be sent twice. An
 * item's reply is no such risk, since its draft goes when the item closes.
 */
export function draftsOf({ work, outgoing }: State): Drafts {
  return {
    items: Object.fromEntries(
      Object.entries(work).flatMap(([id, { text, typed }]) => {
        const draft = typed ?? text;
        return draft === "" ? [] : [[id, draft]];
      }),
    ),
    parts: Object.fromEntries(
      Object.entries(work).flatMap(([id, { parts }]) =>
        Object.keys(parts).length === 0 ? [] : [[id, parts]]
      ),
    ),
    outgoing: {
      to: outgoing.to,
      text: outgoing.attempt?.phase === "failed" || outgoing.attempt === null
        ? outgoing.text
        : "",
    },
  };
}

type Place = "waiting" | "later" | "messages" | "closed";

interface ActRules {
  /**
   * Where the item is once the view shows the result; null where no place shows it, as
   * for answers to some of the parts.
   */
  readonly lands: Place | null;
  /** Null when there is nothing to send. */
  readonly request: (item: number, work: Work) => Request | null;
}

const ACTS: Readonly<Record<Act, ActRules>> = {
  reply: {
    lands: "closed",
    request: (item, { text }) =>
      text.trim() === "" ? null : { path: "/replies", body: { item, text } },
  },
  submit: {
    lands: null,
    request: (item, work) => {
      const parts = filled(work);
      return parts.length === 0
        ? null
        : { path: "/answers", body: { item, parts } };
    },
  },
  save: {
    lands: null,
    request: (item, work) =>
      isSaved(work) ? null : {
        path: "/drafts",
        body: {
          item,
          parts: Object.entries(work.parts).map(([part, text]) => ({
            part: Number(part),
            text,
          })),
        },
      },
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
  return isBusy(work) ? null : ACTS[act].request(item, work);
}

/** What the box of a part shows: what was typed in it, else its draft. */
export function boxOf({ parts, saved }: Work, part: number): string {
  return parts[part] ?? saved[part] ?? "";
}

/** The parts whose boxes are filled, in order. */
function filled(work: Work): AnswersRequest["parts"] {
  return work.open
    .map((part) => ({ part, text: boxOf(work, part) }))
    .filter(({ text }) => text.trim() !== "");
}

/** The same text, as the daemon keeps it: a blank one is none. */
function kept(text: string | undefined | null): string {
  return text?.trim() ? text : "";
}

/** Whether the daemon keeps what was typed in each box. */
export function isSaved({ parts, saved }: Work): boolean {
  return Object.entries(parts).every(([part, text]) =>
    kept(text) === kept(saved[Number(part)])
  );
}

/** Whether the item is a question in several parts. */
export function inParts(item: Answerable): item is Item {
  return "inParts" in item && item.inParts;
}

/**
 * Of a question in several parts, the parts not answered yet, their drafts, and what was
 * typed in them that the daemon doesn't keep as their drafts: once it does, another
 * device's draft shows here too.
 */
function boxesOf(
  item: Answerable,
  { parts }: Work,
): Pick<Work, "parts" | "saved" | "open"> {
  if (!inParts(item)) return { parts: {}, saved: {}, open: [] };
  const open = item.parts.filter(({ answer }) => answer === null);
  return {
    parts: Object.fromEntries(
      open.flatMap(({ part, draft }) => {
        const typed = parts[part];
        return typed === undefined || kept(typed) === kept(draft)
          ? []
          : [[part, typed]];
      }),
    ),
    saved: Object.fromEntries(
      open.flatMap(({ part, draft }) => draft === null ? [] : [[part, draft]]),
    ),
    open: open.map(({ part }) => part),
  };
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
  if ("id" in body) return answering(body.id, body.run);
  if ("part" in body) return { amendment: amendKey(body) };
  if ("item" in body) return body.item;
  if ("device" in body) return revoking(body.device);
  if ("issue" in body) return { repo: body.repo, issue: body.issue };
  return "repo" in body ? { repo: body.repo } : "outgoing";
}

/** Tells cards apart; a repo's name may have spaces, a number has none. */
export function cardKey({ repo, issue }: CardSubject): string {
  return `${issue} ${repo}`;
}

/** Whether the card is open to show its text. */
export function isOpened(state: State, card: CardSubject): boolean {
  return state.opened.has(cardKey(card));
}

/** The attempt to hand this card to its repo, until it is over. */
export function handingOf(state: State, card: CardSubject): Pending | null {
  return state.handing.get(cardKey(card))?.attempt ?? null;
}

/** The request to work on an issue, or null unless it can be handed and isn't under way. */
export function workRequest(state: State, card: CardSubject): Request | null {
  const busy = isBusy({ attempt: handingOf(state, card) });
  return busy || !isHandable(state.view, card)
    ? null
    : { path: "/work", body: { repo: card.repo, issue: card.issue } };
}

/** Whether an issue at this stage can be handed to its repo: one that is next or waits. */
export function canHand(stage: Stage): boolean {
  return stage.state === "next" || stage.state === "waiting";
}

/** Only a card that is next or waits can be handed; any other stage is the result. */
function isHandable(view: View | null, { repo, issue }: CardSubject): boolean {
  const issues = view?.decks.find((deck) => deck.repo === repo)?.issues;
  return issues?.state === "read" &&
    issues.cards.some(({ number, stage }) =>
      number === issue && canHand(stage)
    );
}

export function update(state: State, action: Action): Step<State, Effect> {
  // A view from a daemon that serves another page may not be one that this code can show.
  if (state.outdated) return still(state);
  switch (action.type) {
    case "page":
      if (state.version === action.version) return still(state);
      return {
        state: { ...state, outdated: true },
        effects: [{ type: "reload", drafts: draftsOf(state) }],
      };
    case "view":
      return still({
        ...state,
        view: action.view,
        connection: "live",
        work: Object.fromEntries(
          openItems(action.view).map((item) => {
            const work = settled(
              workOn(state, item.id),
              placeOf(action.view, item.id),
            );
            return [item.id, { ...work, ...boxesOf(item, work) }];
          }),
        ),
        closed: [...state.closed, ...closedBy(state, action.view)],
        runs: runsIn(state, action.view),
        handing: handingIn(state, action.view),
        tracked: trackedIn(state, action.view),
        amending: amendingIn(state, action.view),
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
    case "draftPart": {
      const { item, part, text } = action;
      const work = state.work[item];
      if (!work || isBusy(work) || !work.open.includes(part)) {
        return still(state);
      }
      return still(
        withWork(state, item, { parts: { ...work.parts, [part]: text } }),
      );
    }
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
    case "choose": {
      const { item, text } = action;
      const work = state.work[item];
      if (!work || isBusy(work)) return still(state);
      const chosen = withWork(state, item, { text });
      const step = update(chosen, { type: "act", item, act: "reply" });
      return {
        ...step,
        state: withWork(step.state, item, { typed: work.text }),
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
    case "issuesUnfolded":
      return still({
        ...state,
        issuesUnfolded: toggled(state.issuesUnfolded, action.repo, action.open),
      });
    case "goalsUnfolded":
      return still({
        ...state,
        goalsUnfolded: toggled(state.goalsUnfolded, action.repo, action.open),
      });
    case "roadmapUnfolded":
      return still({
        ...state,
        roadmapUnfolded: toggled(
          state.roadmapUnfolded,
          action.repo,
          action.open,
        ),
      });
    case "opened":
      return still({
        ...state,
        opened: toggled(state.opened, cardKey(action.card), action.open),
      });
    case "showFile": {
      const { url, open } = action;
      const shown = state.files.get(url);
      const load = open &&
        (shown === undefined || shown.content.state === "failed");
      const content: FileContent = load || shown === undefined
        ? { state: "loading" }
        : shown.content;
      return {
        state: withFile(state, url, { open, content }),
        effects: load ? [{ type: "load", url }] : [],
      };
    }
    case "fileLoaded": {
      const shown = state.files.get(action.url);
      return still(
        shown === undefined
          ? state
          : withFile(state, action.url, { ...shown, content: action.content }),
      );
    }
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
    case "work": {
      const { card } = action;
      const request = workRequest(state, card);
      if (request === null) return still(state);
      return {
        state: withHanding(state, card, { shown: false, phase: "sending" }),
        effects: [{ type: "send", request }],
      };
    }
    case "overdue":
      return still(overdue(state, action.item, action.attempt));
    case "door":
      return still({ ...state, door: action.door });
    case "pairDevice":
      if (state.door !== "local" || state.pairing.state === "asking") {
        return still(state);
      }
      return {
        state: { ...state, pairing: { state: "asking" } },
        effects: [{ type: "pair" }],
      };
    case "pairing":
      // Closed while it was asked for: the code dies unseen in 5 minutes.
      if (state.pairing.state !== "asking") return still(state);
      return still({ ...state, pairing: action.pairing });
    case "closePairing":
      return still({ ...state, pairing: { state: "closed" } });
    case "revoke": {
      const { device } = action;
      const request = revokeRequest(state, device);
      if (request === null) return still(state);
      return {
        state: withTracked(state, revoking(device), { phase: "sending" }),
        effects: [{ type: "send", request }],
      };
    }
    case "answerRun": {
      const { id, run } = action;
      const request = answerRequest(state, id, run);
      if (request === null) return still(state);
      return {
        state: withTracked(state, answering(id, run), { phase: "sending" }),
        effects: [{ type: "send", request }],
      };
    }
    case "theme": {
      const { theme } = action;
      if (theme === state.theme) return still(state);
      return {
        state: { ...state, theme },
        effects: [{ type: "theme", theme }],
      };
    }
    case "amend": {
      const { answer, open } = action;
      const key = amendKey(answer);
      const shown = amendingOf(state, answer);
      if (shown !== null && isBusy(shown)) return still(state);
      const text = answerOf(state.view, answer);
      if (!open || text === null) return still(withAmending(state, key, null));
      if (shown !== null) return still(state);
      return still(withAmending(state, key, { text, attempt: null }));
    }
    case "amendText": {
      const { answer, text } = action;
      const shown = amendingOf(state, answer);
      if (shown === null || isBusy(shown)) return still(state);
      return still(
        withAmending(state, amendKey(answer), { text, attempt: null }),
      );
    }
    case "sendAmend": {
      const { answer } = action;
      const request = amendRequest(state, answer);
      const shown = amendingOf(state, answer);
      if (request === null || shown === null) return still(state);
      const attempt = { phase: "sending" } as const;
      return {
        state: withAmending(state, amendKey(answer), { ...shown, attempt }),
        effects: [{ type: "send", request }],
      };
    }
    case "earlier":
      return still({
        ...state,
        earlier: toggled(state.earlier, amendKey(action.answer), action.open),
      });
    case "sent":
    case "failed": {
      const { item } = action;
      if (isAmendment(item)) {
        return still(
          action.type === "sent"
            ? withAmending(state, item.amendment, null)
            : amendFailed(state, item.amendment, action.error),
        );
      }
      if (isTracked(item)) {
        const progress: Progress = action.type === "sent"
          ? { phase: "sent" }
          : { phase: "failed", error: action.error };
        return still(withTracked(state, item, progress));
      }
      return action.type === "sent"
        ? sent(state, item)
        : failed(state, item, action.error);
    }
    case "dismiss":
      return still({
        ...state,
        closed: state.closed.filter((c) => c.item.id !== action.item),
      });
    case "dismissHanding": {
      const failed = handingOf(state, action.card)?.phase === "failed";
      return still(failed ? withHanding(state, action.card, null) : state);
    }
  }
}

function still(state: State): Step<State, Effect> {
  return { state, effects: [] };
}

type Untracked = Exclude<Subject, Tracked | Amendment>;

function isTracked(item: Subject): item is Tracked {
  return typeof item === "object" && "tracked" in item;
}

function isAmendment(item: Subject): item is Amendment {
  return typeof item === "object" && "amendment" in item;
}

/** Tells answers apart. */
export function amendKey({ item, part }: AnswerSubject): string {
  return `${item}:${part}`;
}

/** The box to amend an answer, or null while it is closed. */
export function amendingOf(
  state: State,
  answer: AnswerSubject,
): Amending | null {
  return state.amending.get(amendKey(answer)) ?? null;
}

/** Every part of a question in the view, with the question's id. */
function partsIn(view: View | null): { item: number; part: Part }[] {
  if (view === null) return [];
  const entries = [...view.waiting, ...view.later, ...view.history];
  return entries.flatMap(({ id, parts }) =>
    parts.map((part) => ({ item: id, part }))
  );
}

/** The part as the view shows it, if it can be amended. */
function amendable(view: View | null, answer: AnswerSubject): Part | null {
  const found = partsIn(view).find(({ item, part }) =>
    item === answer.item && part.part === answer.part && part.amendable
  );
  return found?.part ?? null;
}

/** What the answer is now, if the view shows it and it can be amended. */
function answerOf(view: View | null, answer: AnswerSubject): string | null {
  return amendable(view, answer)?.answer ?? null;
}

/**
 * The request to amend an answer to what its box has, or null: while it is under way, or
 * when the box is blank or has the answer as it is.
 */
export function amendRequest(
  state: State,
  answer: AnswerSubject,
): Request | null {
  const shown = amendingOf(state, answer);
  const now = answerOf(state.view, answer);
  if (shown === null || now === null || isBusy(shown)) return null;
  const { text } = shown;
  return text.trim() === "" || text === now
    ? null
    : { path: "/amendments", body: { ...answer, text } };
}

/** Opens, changes or closes the box to amend an answer. */
function withAmending(
  state: State,
  key: string,
  amending: Amending | null,
): State {
  const next = new Map(state.amending);
  if (amending === null) next.delete(key);
  else next.set(key, amending);
  return { ...state, amending: next };
}

/** The box stays, with what was typed, and says why. */
function amendFailed(state: State, key: string, error: string): State {
  const shown = state.amending.get(key);
  if (shown === undefined) return state;
  return withAmending(state, key, {
    ...shown,
    attempt: { phase: "failed", error },
  });
}

/** The boxes to amend answers that the next view still lets him amend. */
function amendingIn(state: State, next: View): State["amending"] {
  return new Map(
    [...state.amending].filter(([key]) =>
      partsIn(next).some(({ item, part }) =>
        amendKey({ item, part: part.part }) === key && part.amendable
      )
    ),
  );
}

/** The response to a request about anything but what is tracked: it was recorded. */
function sent(state: State, item: Untracked): Step<State, Effect> {
  if (typeof item === "object") {
    return "issue" in item ? handed(state, item) : accepted(state, item.repo);
  }
  if (item === "outgoing") {
    return still(withOutgoing(state, { text: "", attempt: null }));
  }
  return still({
    ...withResult(state, item, { phase: "sent" }),
    closed: state.closed.filter((c) =>
      c.item.id !== item || c.phase !== "sending"
    ),
  });
}

/** The response to a request about anything but what is tracked: it wasn't recorded. */
function failed(
  state: State,
  item: Untracked,
  error: string,
): Step<State, Effect> {
  if (typeof item === "object") {
    return still(
      "issue" in item
        ? notHanded(state, item, error)
        : refused(state, item.repo, error),
    );
  }
  if (item === "outgoing") {
    return still(
      withOutgoing(state, { attempt: { phase: "failed", error } }),
    );
  }
  return still({
    ...withResult(state, item, {
      phase: "failed",
      error: error,
    }),
    closed: state.closed.map((c) =>
      c.item.id === item ? { ...c, phase: "unsent" } : c
    ),
  });
}

/** What revoking a device is about. */
export function revoking(device: number): Tracked {
  return { tracked: `revoke ${device}` };
}

/** How far the revoking of a device came, or null when it isn't under way. */
export function revokingOf(state: State, device: number): Progress | null {
  return state.tracked.get(revoking(device).tracked) ?? null;
}

/** The request to revoke a device that the view lists, or null if it is under way. */
export function revokeRequest(state: State, device: number): Request | null {
  const listed = state.view?.devices.some(({ id }) => id === device) ?? false;
  return !listed || isBusy({ attempt: revokingOf(state, device) })
    ? null
    : { path: "/revoke", body: { device } };
}

/** What answering a run is about: its yes and its no are told apart. */
export function answering(id: number, run: boolean): Tracked {
  return { tracked: `run ${id} ${run ? "run" : "refuse"}` };
}

/** How far the answer to a run came, or null when it isn't under way. */
export function answeringOf(
  state: State,
  id: number,
  run: boolean,
): Progress | null {
  return state.tracked.get(answering(id, run).tracked) ?? null;
}

/**
 * The request to answer a run that the view shows waiting, or null while either answer to
 * it is under way.
 */
export function answerRequest(
  state: State,
  id: number,
  run: boolean,
): Request | null {
  const waits = state.view?.runs.some((card) => card.id === id) ?? false;
  const busy = [true, false].some((either) =>
    isBusy({ attempt: answeringOf(state, id, either) })
  );
  return !waits || busy ? null : { path: "/runs", body: { id, run } };
}

/** Sets how far a tracked request came; a response for one that isn't kept changes nothing. */
function withTracked(
  state: State,
  { tracked }: Tracked,
  progress: Progress,
): State {
  const sending = progress.phase === "sending";
  if (!sending && !state.tracked.has(tracked)) return state;
  return { ...state, tracked: new Map(state.tracked).set(tracked, progress) };
}

/**
 * What the next view still shows to be done: a device it no longer lists is revoked, a
 * run it no longer shows waiting is answered.
 */
function trackedIn(state: State, next: View): State["tracked"] {
  const open = new Set([
    ...next.devices.map(({ id }) => revoking(id).tracked),
    ...next.runs.flatMap(({ id }) =>
      [true, false].map((run) => answering(id, run).tracked)
    ),
  ]);
  return new Map([...state.tracked].filter(([key]) => open.has(key)));
}

/** The set with the key in it if `open`, without it if not. */
function toggled(
  set: ReadonlySet<string>,
  key: string,
  open: boolean,
): ReadonlySet<string> {
  const next = new Set(set);
  if (open) next.add(key);
  else next.delete(key);
  return next;
}

/** How a text file is shown; closed and not loaded unless it was opened. */
export function shownFile(state: State, url: string): ShownFile {
  return state.files.get(url) ?? NOT_SHOWN_FILE;
}

const NOT_SHOWN_FILE: ShownFile = {
  open: false,
  content: { state: "loading" },
};

function withFile(state: State, url: string, shown: ShownFile): State {
  return { ...state, files: new Map(state.files).set(url, shown) };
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
function acceptedAs<A extends Pending>(attempt: A): A | null {
  return attempt.shown ? null : { ...attempt, phase: "sent" };
}

function expect(item: Expected, attempt: Pending | null): Effect[] {
  return attempt === null
    ? []
    : [{ type: "expect", item, attempt, delayMs: SHOW_MS }];
}

function accepted(state: State, repo: string): Step<State, Effect> {
  const { attempt } = runWorkOn(state, repo);
  if (attempt === null) return still(state);
  const waiting = acceptedAs(attempt);
  return {
    state: withRun(state, repo, { attempt: waiting }),
    effects: expect({ repo }, waiting),
  };
}

function handed(state: State, card: CardSubject): Step<State, Effect> {
  const attempt = handingOf(state, card);
  if (attempt === null) return still(state);
  const waiting = acceptedAs(attempt);
  return {
    state: withHanding(state, card, waiting),
    effects: expect(card, waiting),
  };
}

/**
 * Failed, whatever the card's stage: the issue may have been handed over and the start
 * failed after it, and that has to show.
 */
function notHanded(state: State, card: CardSubject, error: string): State {
  const attempt = handingOf(state, card);
  if (attempt === null) return state;
  return withHanding(state, card, { ...attempt, phase: "failed", error });
}

/** An accepted attempt that is still waiting for its result, which never came. */
function overdue(state: State, item: Expected, attempt: Pending): State {
  const failed = { phase: "failed", error: NOT_SHOWN } as const;
  if ("issue" in item) {
    // The same object, or it is about an attempt that is over.
    return handingOf(state, item) === attempt
      ? withHanding(state, item, { ...attempt, ...failed })
      : state;
  }
  const work = runWorkOn(state, item.repo);
  return work.attempt === attempt
    ? withRun(state, item.repo, { attempt: { ...work.attempt, ...failed } })
    : state;
}

/**
 * The cards being handed in the next view. Any stage but `next` or `waiting` is the result: one in
 * flight stays until its response, a failure stays until it is dismissed or a new attempt
 * replaces it, and an accepted one is over.
 */
function handingIn(state: State, next: View): State["handing"] {
  return new Map(
    [...state.handing].flatMap(([key, { card, attempt }]) => {
      if (isHandable(next, card) || attempt.phase === "failed") {
        return [[key, { card, attempt }]];
      }
      return attempt.phase === "sending"
        ? [[key, { card, attempt: { ...attempt, shown: true } }]]
        : [];
    }),
  );
}

/** Sets or ends the attempt to hand a card. */
function withHanding(
  state: State,
  card: CardSubject,
  attempt: Pending | null,
): State {
  const handing = new Map(state.handing);
  const key = cardKey(card);
  if (attempt === null) handing.delete(key);
  else handing.set(key, { card, attempt });
  return { ...state, handing };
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
  // A chosen option that wasn't sent gives the box back what was typed.
  const back = result.phase === "failed" && work.typed !== null
    ? { text: work.typed }
    : {};
  return withWork(
    state,
    item,
    settled(
      { ...work, ...back, attempt, typed: null },
      placeOf(state.view, item),
    ),
  );
}

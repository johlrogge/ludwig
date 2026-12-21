// The page as a view of its state. Everything from the daemon is shown as it came.

import type {
  FileLink,
  HistoryEntry,
  Item,
  Session,
  View as Data,
} from "./api.js";
import {
  type Act,
  type Action,
  type ClosedDraft,
  isBusy,
  requestFor,
  type State,
  type Work,
  workOn,
} from "./state.js";
import { type EventOn, type View, viewsOf } from "./view.js";

export interface Screen {
  readonly title: string;
  readonly body: readonly View<Action>[];
}

const h = viewsOf<Action>();

const CONNECTION = {
  connecting: "Connecting to the daemon…",
  live: "Live",
  lost: "Not connected to the daemon. What you see may be out of date. " +
    "Reconnecting…",
};

const NOTHING_WAITING = {
  connecting: "",
  live: "Nothing is waiting for you.",
  lost: "Nothing was waiting when the connection was lost.",
};

const PROGRESS = { sending: "Sending…", sent: "Sent" };

type LabelledAct = readonly [act: Act, label: string];

const PUT_OFF: LabelledAct = ["putOff", "Later"];

/** What a waiting item offers, by kind. */
const KINDS: Readonly<
  Record<Item["kind"], { box: string; acts: readonly LabelledAct[] }>
> = {
  question: {
    box: "Your answer",
    acts: [["reply", "Send answer"], PUT_OFF],
  },
  document: {
    box: "Your reply",
    acts: [["read", "Mark as read"], ["reply", "Send reply"], PUT_OFF],
  },
};

export function page(state: State): Screen {
  return {
    title: title(state),
    body: [
      h(
        "div",
        { class: "page", "data-connection": state.connection },
        h(
          "header",
          { class: "top" },
          h("h1", {}, "Ludwig"),
          h(
            "p",
            { class: "connection", role: "status" },
            CONNECTION[state.connection],
          ),
        ),
        state.view && [
          waiting(state, state.view),
          ...later(state, state.view),
          sessions(state.view),
          history(state.view),
        ],
      ),
    ],
  };
}

function title({ view, connection }: State): string {
  const count = view?.waiting.length ?? 0;
  const name = count > 0 ? `(${count}) Ludwig` : "Ludwig";
  return connection === "lost" ? `Not connected: ${name}` : name;
}

function waiting(state: State, { waiting }: Data): View<Action> {
  return h(
    "section",
    { class: "waiting", "aria-labelledby": "waiting" },
    h("h2", { id: "waiting" }, "Waiting for you"),
    waiting.length === 0
      ? h("p", { class: "empty" }, NOTHING_WAITING[state.connection])
      : waiting.map((item) => waitingItem(item, workOn(state, item.id))),
    state.closed.filter((c) => c.phase === "unsent").map(closedDraft),
  );
}

function waitingItem(item: Item, work: Work): View<Action> {
  const { id, session, at, kind } = item;
  const { box, acts } = KINDS[kind];
  return h(
    "article",
    { key: id, class: "item" },
    byline(session, at),
    h("div", { id: `item-${id}`, class: "content" }, content(item)),
    h("label", { for: `reply-${id}` }, box),
    h("textarea", {
      id: `reply-${id}`,
      name: String(id),
      "aria-describedby": `item-${id}`,
      rows: 2,
      value: work.text,
      readonly: isBusy(work),
      on: { input: draft, keydown: replyOnCtrlEnter },
    }),
    h(
      "div",
      { class: "acts" },
      acts.map((act) => actButton(id, act, work)),
      h("span", { class: "hint" }, "Ctrl+Enter sends"),
    ),
    failure(work),
  );
}

function later(state: State, { later }: Data): View<Action>[] {
  return later.length === 0 ? [] : [
    h(
      "section",
      { class: "later", "aria-labelledby": "later" },
      h("h2", { id: "later" }, "Later"),
      h("ul", {}, later.map((item) => laterItem(item, workOn(state, item.id)))),
    ),
  ];
}

function laterItem(item: Item, work: Work): View<Action> {
  return h(
    "li",
    { key: item.id },
    h(
      "div",
      { class: "put-off" },
      h("div", {}, byline(item.session, item.at), content(item)),
      actButton(item.id, ["takeBack", "Take back"], work),
    ),
    failure(work),
  );
}

function closedDraft({ item, text }: ClosedDraft): View<Action> {
  return h(
    "article",
    { key: `closed-${item.id}`, class: "closed" },
    h(
      "p",
      { class: "error", role: "alert" },
      "This has closed, and your text may not have been recorded. The history shows what was recorded.",
    ),
    content(item),
    h("p", { class: "text quote" }, text),
    h("button", {
      type: "button",
      on: { click: { type: "dismiss", item: item.id } },
    }, "Dismiss"),
  );
}

function actButton(
  item: number,
  [act, label]: LabelledAct,
  work: Work,
): View<Action> {
  const { attempt } = work;
  return h(
    "button",
    {
      key: act,
      class: act,
      type: "button",
      disabled: requestFor(item, act, work) === null,
      on: { click: { type: "act", item, act } },
    },
    attempt?.act === act && attempt.phase !== "failed"
      ? PROGRESS[attempt.phase]
      : label,
  );
}

function failure({ attempt }: Work): View<Action> | null {
  return attempt?.phase === "failed"
    ? h("p", { class: "error", role: "alert" }, attempt.error)
    : null;
}

function draft({ currentTarget }: EventOn<"textarea", "input">): Action {
  return {
    type: "draft",
    item: Number(currentTarget.name),
    text: currentTarget.value,
  };
}

function replyOnCtrlEnter(
  { key, ctrlKey, currentTarget }: EventOn<"textarea", "keydown">,
): Action | null {
  return ctrlKey && key === "Enter"
    ? { type: "act", item: Number(currentTarget.name), act: "reply" }
    : null;
}

/** What a session sent: its words, if any, and its files. */
function content(
  { text, files }: Pick<Item, "text" | "files">,
): View<Action>[] {
  return [
    ...(text === "" ? [] : [h("p", { class: "text" }, text)]),
    ...(files.length === 0
      ? []
      : [h("p", { class: "files" }, files.map(fileLink))]),
  ];
}

function fileLink({ name, url, kind }: FileLink): View<Action> {
  return h(
    "a",
    { href: url, target: "_blank" },
    kind === "picture"
      ? h("img", { loading: "lazy", src: url, alt: name })
      : null,
    name,
  );
}

function sessions({ sessions }: Data): View<Action> {
  return h(
    "section",
    { class: "sessions", "aria-labelledby": "sessions" },
    h("h2", { id: "sessions" }, "Sessions"),
    sessions.length === 0
      ? h("p", { class: "empty" }, "No sessions yet.")
      : h("ul", {}, sessions.map(session)),
  );
}

function session(
  { id, name, dir, lastSeen, status, waiting }: Session,
): View<Action> {
  return h(
    "li",
    { key: id },
    byline(name, lastSeen),
    status === null
      ? h("p", { class: "empty" }, "No status yet")
      : h("p", { class: "text" }, status),
    h("p", { class: "dir" }, dir),
    waiting === 0
      ? null
      : h("p", { class: "count" }, `Waiting for you: ${waiting}`),
  );
}

function history({ history }: Data): View<Action> {
  return h(
    "section",
    { class: "history", "aria-labelledby": "history" },
    h("h2", { id: "history" }, "History"),
    history.length === 0
      ? h("p", { class: "empty" }, "Nothing has happened yet.")
      : h("ul", {}, history.map(historyEntry)),
  );
}

function historyEntry(entry: HistoryEntry): View<Action> {
  return h(
    "li",
    { key: entry.id },
    byline(entry.session, entry.at),
    content(entry),
    outcome(entry),
  );
}

function outcome({ kind, reply }: HistoryEntry): View<Action> | null {
  if (reply !== null) {
    return h(
      "p",
      { class: "text quote" },
      h("span", { class: "reply-label" }, "You: "),
      reply,
    );
  }
  return kind === "document" ? h("p", { class: "quote" }, "Read") : null;
}

function byline(session: string, at: string): View<Action> {
  return h(
    "p",
    { class: "byline" },
    h("span", { class: "session" }, session),
    " ",
    h("span", { class: "at" }, at),
  );
}

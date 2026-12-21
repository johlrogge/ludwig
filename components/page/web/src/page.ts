// The page as a view of its state. Everything from the daemon is shown as it came.

import type { HistoryEntry, Question, Session, View as Data } from "./api.js";
import {
  type Action,
  type Answer,
  answerTo,
  canSend,
  type ClosedAnswer,
  type State,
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

const SEND_LABEL = {
  editing: "Send answer",
  sending: "Sending…",
  sent: "Sent",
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
          questions(state, state.view),
          sessions(state.view),
          history(state.view),
        ],
      ),
    ],
  };
}

function title({ view, connection }: State): string {
  const open = view?.questions.length ?? 0;
  const name = open > 0 ? `(${open}) Ludwig` : "Ludwig";
  return connection === "lost" ? `Not connected: ${name}` : name;
}

function questions(state: State, { questions }: Data): View<Action> {
  return h(
    "section",
    { class: "questions", "aria-labelledby": "questions" },
    h("h2", { id: "questions" }, "Open questions"),
    questions.length === 0
      ? h("p", { class: "empty" }, NOTHING_WAITING[state.connection])
      : questions.map((q) => question(q, answerTo(state, q.id))),
    state.closed.filter((c) => c.phase === "unsent").map(closedAnswer),
  );
}

function closedAnswer({ question, asked, text }: ClosedAnswer): View<Action> {
  return h(
    "article",
    { key: `closed-${question}`, class: "closed" },
    h(
      "p",
      { class: "error", role: "alert" },
      "This question has closed, and your text may not be the recorded answer. The history shows what was recorded.",
    ),
    h("p", { class: "text" }, asked),
    h("p", { class: "text answer" }, text),
    h("button", {
      type: "button",
      on: { click: { type: "dismiss", question } },
    }, "Dismiss"),
  );
}

function question(
  { id, session, at, text }: Question,
  answer: Answer,
): View<Action> {
  return h(
    "article",
    { key: id, class: "question" },
    byline(session, at),
    h("p", { id: `question-${id}`, class: "text" }, text),
    h("label", { for: `answer-${id}` }, "Your answer"),
    h("textarea", {
      id: `answer-${id}`,
      name: String(id),
      "aria-describedby": `question-${id}`,
      rows: 2,
      value: answer.text,
      readonly: answer.phase !== "editing",
      on: { input: draft, keydown: sendOnCtrlEnter },
    }),
    h(
      "div",
      { class: "send" },
      h("button", {
        type: "button",
        disabled: !canSend(answer),
        on: { click: { type: "send", question: id } },
      }, SEND_LABEL[answer.phase]),
      h("span", { class: "hint" }, "Ctrl+Enter sends"),
    ),
    answer.error === null
      ? null
      : h("p", { class: "error", role: "alert" }, answer.error),
  );
}

function draft({ currentTarget }: EventOn<"textarea", "input">): Action {
  return {
    type: "draft",
    question: Number(currentTarget.name),
    text: currentTarget.value,
  };
}

function sendOnCtrlEnter(
  { key, ctrlKey, currentTarget }: EventOn<"textarea", "keydown">,
): Action | null {
  return ctrlKey && key === "Enter"
    ? { type: "send", question: Number(currentTarget.name) }
    : null;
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
  { id, name, dir, lastSeen, status, openQuestions }: Session,
): View<Action> {
  return h(
    "li",
    { key: id },
    byline(name, lastSeen),
    status === null
      ? h("p", { class: "empty" }, "No status yet")
      : h("p", { class: "text" }, status),
    h("p", { class: "dir" }, dir),
    openQuestions === 0
      ? null
      : h("p", { class: "waiting" }, `Open questions: ${openQuestions}`),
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
    h("p", { class: "text" }, entry.text),
    entry.kind === "answered"
      ? h(
        "p",
        { class: "text answer" },
        h("span", { class: "answer-label" }, "Answer: "),
        entry.answer,
      )
      : null,
  );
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

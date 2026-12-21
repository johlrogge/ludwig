// The page's state: the daemon's latest view as it came, plus the page's own UI state.

import type { AnswerRequest, View } from "./api.js";
import type { Step } from "./app.js";

export interface State {
  /** Null until the first view arrives. */
  readonly view: View | null;
  /** Live only once a view has arrived on the current connection. */
  readonly connection: "connecting" | "live" | "lost";
  /** What is typed for each open question, by question id. */
  readonly answers: Readonly<Record<number, Answer>>;
  /** Text typed for questions that closed before it was known to be recorded. */
  readonly closed: readonly ClosedAnswer[];
}

export interface ClosedAnswer {
  readonly question: number;
  /** The question's text. */
  readonly asked: string;
  readonly text: string;
  /** While "sending", the reply can still say that it was recorded. */
  readonly phase: "sending" | "unsent";
}

export interface Answer {
  readonly text: string;
  /** A sent answer stays "sent" until a view without the question arrives. */
  readonly phase: "editing" | "sending" | "sent";
  readonly error: string | null;
}

export type Action =
  | { readonly type: "view"; readonly view: View }
  | { readonly type: "disconnected"; readonly retrying: boolean }
  | {
    readonly type: "draft";
    readonly question: number;
    readonly text: string;
  }
  | { readonly type: "send"; readonly question: number }
  | { readonly type: "sent"; readonly question: number }
  | {
    readonly type: "failed";
    readonly question: number;
    readonly error: string;
  }
  | { readonly type: "dismiss"; readonly question: number };

export type Effect =
  | { readonly type: "connect"; readonly delayMs: number }
  | { readonly type: "send"; readonly request: AnswerRequest };

const RECONNECT_MS = 3000;

export const init: Step<State, Effect> = {
  state: { view: null, connection: "connecting", answers: {}, closed: [] },
  effects: [{ type: "connect", delayMs: 0 }],
};

const UNTOUCHED: Answer = { text: "", phase: "editing", error: null };

export function answerTo(state: State, question: number): Answer {
  return state.answers[question] ?? UNTOUCHED;
}

export function canSend(answer: Answer): boolean {
  return answer.phase === "editing" && answer.text.trim() !== "";
}

export function update(state: State, action: Action): Step<State, Effect> {
  switch (action.type) {
    case "view":
      return still({
        view: action.view,
        connection: "live",
        answers: Object.fromEntries(
          action.view.questions.map(({ id }) => [id, answerTo(state, id)]),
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
      return still(withAnswer(state, action.question, { text: action.text }));
    case "send": {
      const { question } = action;
      const answer = answerTo(state, question);
      if (!canSend(answer)) return still(state);
      return {
        state: withAnswer(state, question, { phase: "sending", error: null }),
        effects: [{ type: "send", request: { question, text: answer.text } }],
      };
    }
    case "sent":
      return still(withoutClosed(
        withAnswer(state, action.question, { phase: "sent" }),
        action.question,
      ));
    case "failed":
      return still({
        ...withAnswer(state, action.question, {
          phase: "editing",
          error: action.error,
        }),
        closed: state.closed.map((c) =>
          c.question === action.question ? { ...c, phase: "unsent" } : c
        ),
      });
    case "dismiss":
      return still(withoutClosed(state, action.question));
  }
}

function still(state: State): Step<State, Effect> {
  return { state, effects: [] };
}

/** What was typed, but isn't known to be recorded, for questions the new view closes. */
function closedBy({ view, answers }: State, next: View): ClosedAnswer[] {
  const open = new Set(next.questions.map(({ id }) => id));
  return (view?.questions ?? []).flatMap(({ id, text: asked }) => {
    const { text, phase } = answers[id] ?? UNTOUCHED;
    return open.has(id) || phase === "sent" || text.trim() === "" ? [] : [{
      question: id,
      asked,
      text,
      phase: phase === "sending" ? "sending" : "unsent",
    }];
  });
}

function withoutClosed(state: State, question: number): State {
  return {
    ...state,
    closed: state.closed.filter((c) => c.question !== question),
  };
}

/** Changes the answer to an open question; a closed question has none to change. */
function withAnswer(
  state: State,
  question: number,
  change: Partial<Answer>,
): State {
  const answer = state.answers[question];
  if (!answer) return state;
  return {
    ...state,
    answers: { ...state.answers, [question]: { ...answer, ...change } },
  };
}

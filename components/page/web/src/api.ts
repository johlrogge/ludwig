// The contract with the daemon. The daemon derives every value, display strings
// included; the page renders them as they are.
//
// GET  /events   server-sent events: `event: view`, `data: <View as JSON>`.
//                One on connect, then one after every change.
// POST /answers  body: AnswerRequest as JSON. 204 when recorded; otherwise
//                400, 403, 404, 409 or 500 (the log could not be written) with
//                ErrorResponse as JSON.
//
// While the daemon shuts down, /events answers 503.
//
// tests/view.json is a sample View that both sides test against.

export interface View {
  /** Unanswered questions, oldest first. */
  readonly questions: readonly Question[];
  /** Most recently heard from first. */
  readonly sessions: readonly Session[];
  /** Statuses and answered questions, newest first. */
  readonly history: readonly HistoryEntry[];
}

export interface Question {
  readonly id: number;
  /** The asking session's name. */
  readonly session: string;
  /** When it was asked, ready to show. */
  readonly at: string;
  readonly text: string;
}

export interface Session {
  readonly id: string;
  /** The last part of its directory. */
  readonly name: string;
  readonly dir: string;
  /** When it was last heard from, ready to show. */
  readonly lastSeen: string;
  /** Its latest status text, or null before the first. */
  readonly status: string | null;
  readonly openQuestions: number;
}

export type HistoryEntry =
  | {
    readonly kind: "status";
    readonly id: number;
    readonly session: string;
    readonly at: string;
    readonly text: string;
  }
  | {
    readonly kind: "answered";
    readonly id: number;
    readonly session: string;
    /** When it was answered, ready to show. */
    readonly at: string;
    readonly text: string;
    readonly answer: string;
  };

export interface AnswerRequest {
  readonly question: number;
  readonly text: string;
}

export interface ErrorResponse {
  readonly error: string;
}

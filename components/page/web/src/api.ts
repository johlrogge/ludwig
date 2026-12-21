// The contract with the daemon. The daemon derives every value, display strings
// included; the page renders them as they are.
//
// GET  /events   server-sent events: `event: view`, `data: <View as JSON>`.
//                One on connect, then one after every change.
//                503 while the daemon shuts down.
// GET  /files/…  an attached file, at the `url` of its FileLink. Always text/plain or
//                a picture, never something the browser runs.
//
// The rest take JSON and answer 204 when recorded; otherwise 400, 403, 404, 409 (the
// item is already closed) or 500 (the log could not be written), with ErrorResponse
// as JSON.
//
// POST /replies  ReplyRequest: answers a question, or replies to a document. Closes it.
//                Also answers a question that one repo asked another.
// POST /read     ReadRequest: marks a document as read, without a reply. Closes it.
//                400 for a question.
// POST /later    LaterRequest: puts an open item off, or takes it back.
// POST /messages MessageRequest: a message from the operator to a repo. 400 for a blank
//                text or repo name.
//
// tests/view.json is a sample View that both sides test against.

export interface View {
  /** What waits for the operator, from all sessions, oldest first. */
  readonly waiting: readonly Item[];
  /** Open items that were put off, oldest first. */
  readonly later: readonly Item[];
  /** Most recently heard from first. */
  readonly sessions: readonly Session[];
  /** Statuses and closed items, newest first. */
  readonly history: readonly HistoryEntry[];
  /** Everything sent to a repo, by the operator or another repo, newest first. */
  readonly messages: readonly Message[];
  /** The names of the repos heard from, most recent first. */
  readonly repos: readonly string[];
}

/** A message to a repo. Who it is from is what the sender claims. */
export interface Message {
  readonly id: number;
  /** The sending repo's name, or null for the operator. */
  readonly from: string | null;
  /** The receiving repo's name. */
  readonly to: string;
  /** When it was sent, ready to show. */
  readonly at: string;
  readonly text: string;
  readonly files: readonly FileLink[];
  /** Whether a session of the receiving repo has taken it. */
  readonly taken: boolean;
  /** Whether it can be answered now: a repo's question without an answer. */
  readonly open: boolean;
  readonly reply: MessageReply | null;
}

export interface MessageReply {
  /** The answering repo's name, or null for the operator. */
  readonly from: string | null;
  readonly at: string;
  readonly text: string;
}

/** Something to answer (a question) or to look at (a document). */
export interface Item {
  readonly kind: "question" | "document";
  readonly id: number;
  /** The name of the session it comes from. */
  readonly session: string;
  /** When it was sent, ready to show. */
  readonly at: string;
  /** Never empty for a question; a document may come without a word. */
  readonly text: string;
  /** At least one for a document. */
  readonly files: readonly FileLink[];
}

/** A file as it was when it was sent. */
export interface FileLink {
  /** The path as the session gave it. */
  readonly name: string;
  readonly url: string;
  readonly kind: "text" | "picture";
}

export interface Session {
  readonly id: string;
  /** Its repo's name; the same for all the repo's worktrees. */
  readonly name: string;
  readonly dir: string;
  /** When it was last heard from, ready to show. */
  readonly lastSeen: string;
  /** Its latest status text, or null before the first. */
  readonly status: string | null;
  /** How many of its items are in `waiting`. */
  readonly waiting: number;
}

export interface HistoryEntry {
  readonly kind: "status" | "question" | "document";
  readonly id: number;
  readonly session: string;
  /** When a status was sent, or an item closed, ready to show. */
  readonly at: string;
  readonly text: string;
  readonly files: readonly FileLink[];
  /** Null for a status, and for a document that was only marked as read. */
  readonly reply: string | null;
}

export interface ReplyRequest {
  readonly item: number;
  readonly text: string;
}

export interface ReadRequest {
  readonly item: number;
}

export interface LaterRequest {
  readonly item: number;
  readonly later: boolean;
}

export interface MessageRequest {
  /** A repo's name. It need not have been heard from yet. */
  readonly to: string;
  readonly text: string;
}

export interface ErrorResponse {
  readonly error: string;
}

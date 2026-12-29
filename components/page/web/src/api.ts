// The contract with the daemon. The daemon derives every value, display strings
// included; the page renders them as they are.
//
// GET  /events   server-sent events. First `event: page`, `data: <version>`: the
//                version of the page this daemon serves, which a page of another
//                version (the `ludwig-version` meta of index.html) reloads for. Then `event: view`, `data: <View as JSON>`: one on
//                connect, then one after every change.
//                503 while the daemon shuts down.
//                Between the two, `event: door`, `data: local` or `data: lan`: which door
//                the page came through.
// GET  /files/…  an attached file, at the `url` of its FileLink. Always text/plain or
//                a picture, never something the browser runs.
// GET  /ca.crt   on this computer only: the certificate authority that a device installs
//                to trust the network door, as application/x-x509-ca-cert. 404 if the page
//                isn't on the network; 403 on the network door.
//
// Two doors serve the page. On this computer, http://127.0.0.1:<port>/, there is no login.
// On the network, https://<host>.local:<port>/, only when Ludwig's settings have a
// page.json, every request but those of the pairing page needs the cookie of a paired
// device, or gets 401; a browser that asks for a page there gets one that sends it to
// /pair. Writes there need the Origin https://<that host>.
// GET  /pair     the pairing page, pair.html, on the network door; it reads the code from
//                the URL's fragment, `#<code>`. It and the files it loads need no cookie.
// POST /pair     PairRequest, on the network door: 204 with the device's cookie, which every
//                later answer renews. 400 for a wrong code or a bad name, 410 when the code
//                has expired, was used, or was tried 5 times wrongly.
// POST /pairing  `{}`, on this computer only: a new code for one device, for 5 minutes, as
//                PairingResponse (200), with the QR code of its link; the code before it is
//                dead. Never in the view. 409 if the page isn't
//                on the network; 403 on the network door.
//
// The rest take JSON and answer 204 when recorded; otherwise 400, 403, 404, 409 (the
// item is already closed) or 500 (the log could not be written), with ErrorResponse
// as JSON.
//
// POST /replies  ReplyRequest: answers a question, or replies to a document. Closes it.
//                Also answers a question that one repo asked another.
// POST /answers  AnswersRequest: answers some parts of a question to the operator, each
//                once, at most 1000 characters each; it closes when every part is
//                answered. 400 for no part, a blank or too long answer, a part twice or a
//                part it doesn't have; 409 for a part that is answered already.
// POST /amendments AmendRequest: a new text for an answer that the operator gave to a part
//                of a question to him, at most 1000 characters; a question in one part
//                has only the part 1. The question keeps its place, and the repo that
//                asked gets a message from the operator that says what the answer was and
//                is now, which wants a reply. Only for a part whose `amendable` is true.
//                400 for a blank or too long text, the text it has already, a part the
//                question doesn't have, a document, or a question between repos; 404 for
//                an unknown item; 409 for a part without an answer, or a question whose
//                repo isn't known.
// POST /drafts   DraftsRequest: keeps each part's text as its draft in place of the one
//                kept, until the part is answered; a blank one is none. Other parts keep
//                theirs, so drafts from several devices meet part by part. 400 for a draft
//                longer than 1000 characters, 413 when all drafts together would take
//                more than 256 KiB.
//                Not a fact: it outlives a restart, but isn't in the log. 400 for a part
//                the question doesn't have, 409 for one that is answered already.
// POST /read     ReadRequest: marks a document as read, without a reply. Closes it.
//                400 for a question.
// POST /later    LaterRequest: puts an open item off, or takes it back.
// POST /messages MessageRequest: a message from the operator to a repo. 400 for a blank
//                text or repo name.
// POST /start    StartRequest: starts the session of a managed repo. 404 for a repo that
//                isn't listed, 409 if it runs already, something else runs in its
//                directory or processes were left behind, 500 if it could not be started
//                or that isn't known.
// POST /stop     StopRequest: ends everything in a run. 404 for a repo that isn't managed,
//                409 if that run doesn't run any more; another one is left alone. Answers
//                once the stop is under way; the view shows when it is done.
// POST /revoke   RevokeRequest: the device may no longer use the page; its open event
//                streams end. 404 for a device that isn't paired.
// POST /work     WorkRequest: hands an open issue to its repo: a message from the operator,
//                "work on #N (title)", and the repo's session is started unless one runs.
//                For a waiting issue the message goes on "; it waits for " and what isn't
//                done, each as "repo#N (state)", joined by ", ": no other repo's text.
//                404 for a repo or issue that isn't known; 409 if the issue isn't open, was
//                handed already and has no reply yet, or it can't be told whether a session
//                runs; 500 if it couldn't be recorded. If the message was recorded but the
//                start failed, the start's own status (409/500) comes back; the message waits
//                for the next session.
//
// tests/view.json is a sample View that both sides test against.

export interface View {
  /** What waits for the operator, from all sessions, oldest first. */
  readonly waiting: readonly Item[];
  /** Open items that were put off, oldest first. */
  readonly later: readonly Item[];
  /** Every session that runs or was heard from: running ones first, then most recent. */
  readonly sessions: readonly Session[];
  /** Statuses and closed items, newest first. */
  readonly history: readonly HistoryEntry[];
  /** Everything sent to a repo, by the operator or another repo, newest first. */
  readonly messages: readonly Message[];
  /** The names of the repos heard from, most recent first. */
  readonly repos: readonly string[];
  /**
   * The repos Ludwig starts sessions for, in the order the operator listed them, and then
   * others whose session still runs.
   */
  readonly managed: readonly Managed[];
  /** One for each listed repo, in the order the operator listed them, then others heard from. */
  readonly decks: readonly Deck[];
  /** What is wrong with that list or with reading what runs, one thing a line, or null. */
  readonly problem: string | null;
  /** The most memory all sessions may use together, ready to show. */
  readonly sharedLimit: string;
  /**
   * The disks with the listed repos, Ludwig's data and the Nix store, as last looked at. A
   * low one is in the problem too.
   */
  readonly disks: readonly Disk[];
  /** The devices that may use the page over the network, oldest first. */
  readonly devices: readonly Device[];
  /**
   * The runs that wait for the operator's yes or no, oldest first: questions from Ludwig,
   * for the repo whose session asked. Answered only from this page or a terminal, never
   * by a session.
   */
  readonly runs: readonly RunCard[];
  /**
   * The pushes that wait for the operator, in the order he listed the repos: of a repo
   * that has master, main, release or hotfix branches or tags that its remote doesn't. One
   * goes by itself once a look finds it pushed. Never stored.
   */
  readonly pushes: readonly Push[];
}

/**
 * What a repo has to push, beyond develop, and the command that pushes it: for the
 * operator to run himself. From what the repo's `.git` last heard of its remote; nothing
 * is fetched.
 */
export interface Push {
  readonly repo: string;
  /** Null for a repo that isn't on the operator's list. */
  readonly color: Color | null;
  /** "To push to origin: master +1, tag 0.69.1", ready to show. */
  readonly text: string;
  /** `git -C <path> push origin master 0.69.1`, to copy and run. */
  readonly command: string;
  /** Where the push goes: the remote's url, without a password. */
  readonly url: string;
  /**
   * What the repo's `.git` sets that the push obeys and a session can write, such as a
   * pre-push hook, ready to show; null if nothing.
   */
  readonly warning: string | null;
}

/**
 * A run of a command with a secret that waits for the operator: Run or Refuse. It can't
 * be answered after `until`.
 */
export interface RunCard {
  readonly id: number;
  /** The repo whose session asked for it. */
  readonly repo: string;
  /** The command's name on the operator's list. */
  readonly name: string;
  /** What runs, exactly, the program first, with the session's values in the slots. */
  readonly argv: readonly string[];
  /** When it was asked, ready to show. */
  readonly at: string;
  /** The last moment it can be answered, ready to show. */
  readonly until: string;
  /** Null for a repo that isn't on the operator's list. */
  readonly color: Color | null;
  /** What changed in the files that it runs on; null if it runs on none. */
  readonly diff: RunDiff | null;
}

/**
 * What changed in the files of a branch that a run works on, since the tree that the
 * operator last approved for its command: git's diff, cut in size by the server.
 */
export interface RunDiff {
  /** The tree that it runs on, shortened. */
  readonly tree: string;
  /** The tree that he last approved, shortened; null if he never did, and `text` is all. */
  readonly since: string | null;
  readonly text: string;
  /** Whether the diff was longer, and cut. */
  readonly truncated: boolean;
  /** What he should know beside the diff, if anything. */
  readonly note: string | null;
  /** Why he can't approve the tree, only refuse it: the diff can't be shown, or whole. */
  readonly blocked: string | null;
}

/** A run of a command with a secret, on its repo's deck. Never its output or secret. */
export interface RunLine {
  readonly id: number;
  readonly name: string;
  /** What runs, exactly, the program first. */
  readonly argv: readonly string[];
  /** When it was asked, ready to show. */
  readonly at: string;
  readonly stage: RunState;
}

export type RunState =
  | { readonly state: "waiting" }
  | { readonly state: "running" }
  /** It ran, and exited with this code. */
  | { readonly state: "exited"; readonly exit: number }
  /** It did not end within its time limit, and was stopped. */
  | { readonly state: "timedOut" }
  /** What it printed held its secret, so none of it was given. */
  | { readonly state: "withheld" }
  /** What it printed was cut, and too long a secret to check across the cut, so none of it was given. */
  | { readonly state: "unchecked" }
  /** It did not run, and why. */
  | { readonly state: "notRun"; readonly why: string }
  | { readonly state: "refused" }
  /** Not answered within 30 minutes. */
  | { readonly state: "expired" }
  /** Ludwig restarted before it ended. */
  | { readonly state: "unknown" }
  /** Ludwig restarted before it was answered, so it never ran. */
  | { readonly state: "unanswered" }
  /** It ended, but Ludwig could not record how. */
  | { readonly state: "lost"; readonly why: string };

/** A device that is paired. Never its key, nor a pairing code. */
export interface Device {
  readonly id: number;
  /** What the operator called it when pairing it. */
  readonly name: string;
  /** When it was paired, ready to show. */
  readonly pairedAt: string;
}

/** Which door the page came through: this computer's, or the network's. */
export type Door = "local" | "lan";

export interface PairingResponse {
  /** 8 characters, A–Z and 2–7, to type on the device. */
  readonly code: string;
  /** The pairing page with the code in it, to open on the device. */
  readonly url: string;
  /** The SHA-256 of the certificate authority, as the device shows it when installing. */
  readonly fingerprint: string;
  /**
   * The QR code of `url`: a row a string, all as long as there are rows, "1" for a dark
   * module and "0" for a light one. Drawn with a light margin of 4 modules around it.
   */
  readonly qr: readonly string[];
}

export interface PairRequest {
  /** As typed: case and spaces don't matter. */
  readonly code: string;
  /** One line of 1 to 60 characters. */
  readonly name: string;
}

export interface RevokeRequest {
  readonly device: number;
}

/**
 * A repo's color: a name of the palette, never CSS. Every repo on the operator's list has one
 * of its own while the palette lasts: the one `repos.json` gives it if no repo before it took
 * that (a refused wish is in `problem`), otherwise the one its name gives it if that is free,
 * otherwise the first free one. Past 10 listed repos colors repeat, but never for neighbours
 * on the list. Null where it stands for a repo that isn't listed, or for the operator: neutral.
 * The page shows each as a band beside what is the repo's and as the color of its name, in a
 * shade for each theme.
 */
export type Color =
  | "red"
  | "blue"
  | "green"
  | "orange"
  | "violet"
  | "teal"
  | "pink"
  | "olive"
  | "sky"
  | "amber";

/** A repo with what Ludwig runs for it. */
export interface Managed {
  readonly name: string;
  /** Where its session runs, or would. Empty if that isn't known. */
  readonly dir: string;
  /** The most memory its session may use, ready to show. Empty if that isn't known. */
  readonly limit: string;
  /**
   * False if the repo is not on the operator's list any more. Its session can be joined
   * and stopped, but not started.
   */
  readonly listed: boolean;
  /** Whether the run is the last one known, because the latest look at it failed. */
  readonly stale: boolean;
  readonly run: Run;
  /**
   * What it takes of the disks, as last measured, ready to show: "Takes 143 GB: checkout
   * 85 GB (builds 80 GB), 4 worktrees 58 GB, home 3 GB; measured 21 Dec 14:05". Null before
   * that, and when not listed.
   */
  readonly disk: string | null;
}

/** A disk, with amounts ready to show. */
export interface Disk {
  /** Where it is mounted, such as "/home". */
  readonly mount: string;
  /** What is on it, such as "ludwig, mdma, Ludwig's data, /nix". */
  readonly holds: string;
  readonly free: string;
  readonly size: string;
  /** Whether it has less free than the operator's threshold. */
  readonly low: boolean;
}

/** What Ludwig runs for a repo. Sessions the operator opened are not in it. */
export type Run =
  /** It was never read. Something may run, so it can't be started. */
  | { readonly state: "unknown" }
  | { readonly state: "stopped" }
  | {
    readonly state: "running";
    /** Tells this run from every other, also of the same repo. */
    readonly id: string;
    /** When it was started, ready to show. */
    readonly since: string;
    /** What it uses now, rounded and ready to show. */
    readonly memory: string;
    readonly processes: number;
    /** What to run in a terminal to join it. */
    readonly join: string;
    /** Whether it is in a sandbox: it reaches its own repo and nothing else of the operator's. */
    readonly isolated: boolean;
  }
  /** It was ended, but these are still there. It can't be started or stopped. */
  | { readonly state: "leftBehind"; readonly processes: number }
  | {
    readonly state: "failed";
    /** When it ended, ready to show, or null if nobody knows. */
    readonly at: string | null;
    readonly why: string;
    /** What its terminal showed last, line by line: text, never markdown. Empty if nothing was kept. */
    readonly last: readonly string[];
    /** It went on with the latest conversation and failed at once: a new one is offered first. */
    readonly continueFailed: boolean;
  };

/** A message to a repo. */
export interface Message {
  readonly id: number;
  /** The sending repo's name, or null for the operator and for Ludwig. */
  readonly from: string | null;
  /** Whether it is from Ludwig itself, never from the operator. */
  readonly ludwig: boolean;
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
  /**
   * Whether it is proven that `from` is right: it came through the socket that only that
   * repo's isolated session has. True for the operator. Otherwise it is what the sender
   * claims.
   */
  readonly proven: boolean;
  readonly reply: MessageReply | null;
  /** An issue of the sending repo; for the operator's message, of the receiving repo. */
  readonly issue: number | null;
  /** The sending repo's; null for the operator. */
  readonly color: Color | null;
}

export interface MessageReply {
  /** The answering repo's name, or null for the operator. */
  readonly from: string | null;
  readonly at: string;
  readonly text: string;
  /**
   * Whether it is proven that `from` is right: it came through the socket that only that
   * repo's isolated session has. True for the operator. Otherwise it is what the sender
   * claims.
   */
  readonly proven: boolean;
}

/** Something to answer (a question) or to look at (a document). */
export interface Item {
  readonly kind: "question" | "document";
  readonly id: number;
  /** The name of the session it comes from. */
  readonly session: string;
  /** Its repo's. */
  readonly color: Color | null;
  /**
   * Whether it is proven that `session` is right: it came through the socket that only that
   * repo's isolated session has. Otherwise it is what the sender claims.
   */
  readonly proven: boolean;
  /** When it was sent, ready to show. */
  readonly at: string;
  /** Never empty for a question; a document may come without a word. */
  readonly text: string;
  /** At least one for a document. */
  readonly files: readonly FileLink[];
  /** An issue of the repo it comes from, or null. */
  readonly issue: number | null;
  /** Whether it is a question in parts, answered in one form: each part in its box. */
  readonly inParts: boolean;
  /**
   * What a question asks, in order: one part, without a text of its own, or from 2 to 8,
   * each with its text. Empty for a document.
   */
  readonly parts: readonly Part[];
}

/** A part of a question; a question in one part is that part. */
export interface Part {
  /** Counted from 1. */
  readonly part: number;
  /** What it asks, at most 1000 characters; null for the question itself. */
  readonly text: string | null;
  /**
   * The answers it offers, in the order given: each one line of at most 80 characters, at
   * most 6, as the session wrote them; text, never markup. Each is a button whose answer
   * is exactly its text. Empty for most.
   */
  readonly options: readonly string[];
  /** The operator's answer, once it is given. */
  readonly answer: string | null;
  /** When it was given, ready to show. */
  readonly answeredAt: string | null;
  /** What the operator saved but didn't submit, for a part not answered yet. */
  readonly draft: string | null;
  /** If the operator amended his answer, which `answer` then has as it is now. */
  readonly amended: Amended | null;
  /**
   * Whether the operator can amend his answer: it has one, and the repo that asked is
   * known.
   */
  readonly amendable: boolean;
}

/** How an answer was amended. */
export interface Amended {
  /** When it was last amended, ready to show. */
  readonly at: string;
  /** The texts it had before, the latest first; at least one. */
  readonly was: readonly Earlier[];
  /** The operator's message to the repo that told it of the latest amendment. */
  readonly notice: number;
}

/** A text that an answer had before it was amended. */
export interface Earlier {
  readonly text: string;
  /** When it was given, or amended to it, ready to show. */
  readonly at: string;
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
  /** Its repo's. */
  readonly color: Color | null;
  readonly dir: string;
  /** When it was last heard from, ready to show, or null if it never was. */
  readonly lastSeen: string | null;
  /** Its latest status text, or null before the first. */
  readonly status: string | null;
  /** How many of its items are in `waiting`. */
  readonly waiting: number;
  readonly activity: Activity;
}

/** What a session does now, as Claude Code tells it. */
export type Activity =
  | { readonly state: "working" }
  /** It is stuck until the operator does something in its terminal. */
  | {
    readonly state: "waiting";
    /** What it waits for, or null if that isn't told. */
    readonly for: string | null;
  }
  | { readonly state: "idle" }
  | { readonly state: "ended" }
  /** Whether it runs, or what it does, can't be told now. */
  | {
    readonly state: "unknown";
    /** Whether it ran at the last look that succeeded. False if there was none. */
    readonly ran: boolean;
  };

/** A session that Ludwig started didn't take its check that it hears, within 10 minutes. */
export interface NotResponding {
  /** Since when, ready to show. */
  readonly since: string;
  /** Ludwig's message that it didn't take. */
  readonly ping: number;
  readonly restart: RestartShown;
}

/** What Ludwig did about it: it restarts a session at most once an hour. Times are ready to show. */
export type RestartShown =
  | { readonly state: "restarting" }
  | { readonly state: "restarted"; readonly at: string }
  | { readonly state: "failed"; readonly why: string }
  /** Not again: the last restart, at `last`, was less than an hour before. */
  | { readonly state: "notAgain"; readonly last: string }
  /** Not while you have it open in a terminal. */
  | { readonly state: "joined" }
  /** Not while it can't be told whether you have, and why. */
  | { readonly state: "cannotTell"; readonly why: string };

/** A repo and the issues that aren't done in it. */
export interface Deck {
  readonly repo: string;
  /** Null for a repo that isn't on the operator's list. */
  readonly color: Color | null;
  /**
   * "runs" if Ludwig's run of it runs or Claude Code lists a session of it; "unknown" if
   * neither can be told.
   */
  readonly session: "runs" | "none" | "unknown";
  /** What it does now, and since when. Never stored. */
  readonly now: Now;
  /** When a session of it was last heard from, ready to show, or null. */
  readonly lastSeen: string | null;
  /** Whether a session of it waits in `ludwig inbox` now. */
  readonly listening: boolean;
  /**
   * Its session didn't take Ludwig's check in time, and what Ludwig did about it; null if
   * not. Never stored.
   */
  readonly notResponding: NotResponding | null;
  /** The ids of its questions that a session of it waits for an answer to now. */
  readonly asking: readonly number[];
  /** Its questions and documents in `waiting`, and its push in `pushes`. */
  readonly forYou: number;
  /** Messages to it that no session has taken. */
  readonly untaken: number;
  /**
   * What a session of it said it can't go on with, until one says it goes on or says a
   * status, or the run that the session was of ends; null if none did.
   */
  readonly blocked: Blocked | null;
  /**
   * What a session of it said it does now, with `ludwig doing`; the latest if several did.
   * Until that session says a status, is blocked, or ends; null if none did. Never stored.
   */
  readonly doing: Doing | null;
  /**
   * The issues that its sessions and their subagents said they work on, with `ludwig doing
   * --issue`, the latest first; then those marked as doing that none names. At most a few.
   * Never stored.
   */
  readonly onIssues: readonly OnIssue[];
  /** How many more there are than those. */
  readonly moreOnIssues: number;
  /**
   * The hosts that its session may reach by SSH, as `user@name`, through an ssh agent
   * that has the key. Empty if none. Never the key or its id.
   */
  readonly ssh: readonly string[];
  /** Its newest runs of commands with a secret, newest first. */
  readonly runs: readonly RunLine[];
  /**
   * What it has that its remote doesn't, ready to show: "to push: develop +3, master +1,
   * tag 0.69.1", "never pushed to origin"; null if all is pushed, and before a look or
   * after one that failed. Never stored.
   */
  readonly toPush: string | null;
  readonly issues: Issues;
  readonly goals: Goals;
  readonly roadmap: Roadmap;
}

/**
 * What a repo does now, and how many of its questions wait for you, not those put off: a
 * question is no state, as the repo may work on while it waits for the answer.
 */
export type Now = RepoNow & { readonly questions: number };

/** What a repo does now, the most pressing first; times are ready to show. */
export type RepoNow =
  /** A session of it is stuck until you do something in its terminal. */
  | { readonly state: "waiting"; readonly for: string }
  /**
   * Its session's own turn, its subagents, or what it runs, such as a build; for this
   * many whole minutes.
   */
  | {
    readonly state: "working";
    readonly minutes: number;
    /** How many subagents of its sessions run. */
    readonly agents: number;
    /**
     * Only sessions that Ludwig neither started nor hears hooks from work, such as one
     * opened by hand.
     */
    readonly outside: boolean;
  }
  | { readonly state: "idle"; readonly since: string }
  | { readonly state: "notRunning" }
  /** Nothing has told what it does since Ludwig started. */
  | { readonly state: "unknown"; readonly since: string };

/** What a session does now. */
export interface Doing {
  /** As its session wrote it: one line of text, never markup. */
  readonly text: string;
  /** How many whole minutes ago it was said. */
  readonly minutes: number;
  /** Whether it is proven that a session of the repo said it, as for `Blocked`. */
  readonly proven: boolean;
}

/** An issue that is worked on, or marked so. */
export interface OnIssue {
  readonly number: number;
  /** From its card; null while the repo's issues can't be read. */
  readonly title: string | null;
  /**
   * Who works on it, when more than one session or subagent of the repo names an issue,
   * ready to show; empty otherwise.
   */
  readonly by: readonly string[];
  /** Marked as doing in the repo's issues, while no session or subagent names it. */
  readonly stale: boolean;
}

/** Why a repo can't go on. */
export interface Blocked {
  /** As its session wrote it: text, never markup. */
  readonly reason: string;
  /** When it was said, ready to show. */
  readonly at: string;
  /** An issue of the repo that it is about, or null. */
  readonly issue: number | null;
  /**
   * Whether it is proven that a session of the repo said it: it came through the socket that
   * only that repo's session has. Otherwise any session may have claimed the repo.
   */
  readonly proven: boolean;
  /** What it waits on, as the repo said with `ludwig blocked --on`. */
  readonly waits: Waits;
}

/** What a block waits on, and where that stands; the page only shows it. */
export type Waits =
  /** Neither the operator nor a repo. */
  | { readonly kind: "something" }
  /** The operator's answer to these, open and not put off, oldest first. */
  | { readonly kind: "held"; readonly awaited: readonly Awaited[] }
  /** The operator's answer, but he put off all that is open of the repo: these. */
  | { readonly kind: "putOff"; readonly awaited: readonly Awaited[] }
  /** The operator's answer, and he answered all; it hasn't gone on yet. */
  | { readonly kind: "answered" }
  /** The operator's answer, but the repo asked him nothing since. */
  | { readonly kind: "unasked" }
  /** Another repo. */
  | { readonly kind: "repo"; readonly repo: string };

/** A question or a document of a repo that is open for the operator. */
export interface Awaited {
  readonly id: number;
  readonly kind: "question" | "document";
}

/** What is known of a repo's issues. */
export type Issues =
  /** It has none to read; `why` says so: "not on the list", "no issues directory". */
  | { readonly state: "none"; readonly why: string }
  /** Before the first look. */
  | { readonly state: "unread" }
  /** A file can't be read, and no cards are shown; `problem` names the file. */
  | { readonly state: "bad"; readonly problem: string }
  /** Its open issues: doing, handed, next, then waiting; within a stage by number. */
  | { readonly state: "read"; readonly cards: readonly Card[] };

/**
 * What is known of a repo's goals, from the goals lines that mikado-test leaves in its
 * `tests/<target>.goals`; never stored.
 */
export type Goals =
  /** It has none to read; `why` says so: "not on the list", "no goals file". */
  | { readonly state: "none"; readonly why: string }
  /** Before the first look. */
  | { readonly state: "unread" }
  /** A file can't be read; `problem` names it. */
  | { readonly state: "bad"; readonly problem: string }
  | {
    readonly state: "read";
    readonly fresh: Freshness;
    /** How many of its goals are done, of `total`. */
    readonly done: number;
    readonly total: number;
    /** Its open goals that no open goal names, each with the open goals it names. */
    readonly open: readonly GoalNode[];
    /** Why the tree doesn't show every open goal, such as "more than 300 goals". */
    readonly cut: string | null;
    /** The goal of the issue that it is doing, if that names one. */
    readonly marked: Marked | null;
  };

/**
 * What is known of a repo's roadmap, from its `ROADMAP.md`, with its issues under its
 * sections; never stored. The texts are the repo's, never markup, and cut short.
 */
export type Roadmap =
  /** It has none to read; `why` says so: "not on the list", "no roadmap". */
  | { readonly state: "none"; readonly why: string }
  /** Before the first look. */
  | { readonly state: "unread" }
  /** The file can't be read; `problem` names it and the line. */
  | { readonly state: "bad"; readonly problem: string }
  /**
   * Its sections, in plan order, but nothing of its issues: they can't be read, so what is
   * tied to what can't be told. The deck names the problem with them.
   */
  | {
    readonly state: "issuesBad";
    readonly sections: readonly {
      readonly key: string;
      readonly title: string;
    }[];
  }
  | {
    readonly state: "read";
    /** In plan order. */
    readonly sections: readonly RoadmapSection[];
    /** Of the issues tied to its sections, those done, of all but the dropped ones. */
    readonly done: number;
    readonly total: number;
    /** How many open issues name no section, or one it doesn't have. */
    readonly notTied: number;
    /** The open issues that name a section it doesn't have, with the key they name. */
    readonly unknown: readonly (RoadmapIssue & { readonly section: string })[];
    /** The open issues that name no section. */
    readonly untied: readonly RoadmapIssue[];
    /** Why not every open issue is listed, such as "more than 200 issues". */
    readonly cut: string | null;
  };

export interface RoadmapSection {
  /** Its stable name, which issues give as `roadmap:`. */
  readonly key: string;
  readonly title: string;
  /** Of the issues tied to it, those done, of all but the dropped ones. */
  readonly done: number;
  readonly total: number;
  readonly dropped: number;
  /** Its open issues, by number. */
  readonly issues: readonly RoadmapIssue[];
}

/** An open issue, with the stage of its card. */
export interface RoadmapIssue {
  readonly number: number;
  readonly title: string;
  readonly stage: Stage;
}

/** Whether the goals come from the run that each target's findings record is of. */
export type Freshness =
  | { readonly state: "fresh" }
  /** `why` for each target that isn't, such as "no source (tests/spec.goals)". */
  | { readonly state: "notFresh"; readonly why: string };

/** An open goal in the tree; its texts are the repo's, never markup, and cut short. */
export type GoalNode =
  /** The first time it is shown. */
  | ({ readonly kind: "goal" } & ShownGoal)
  /** Shown with its subgoals earlier in the tree: several goals name it. */
  | { readonly kind: "again"; readonly name: string; readonly title: string };

export interface ShownGoal {
  readonly name: string;
  readonly title: string;
  readonly rank: number;
  /** How many nodes under it don't pass. */
  readonly open: number;
  /** The full names of the first few failing nodes behind it. */
  readonly failing: readonly string[];
  /** How many more fail behind it. */
  readonly failingMore: number;
  /** Its first few next nodes, hottest first. */
  readonly next: readonly NextNode[];
  /** Whether it is the marked goal. */
  readonly marked: boolean;
  /** The open goals it names, each once. */
  readonly subgoals: readonly GoalNode[];
}

/** A node that ran and didn't pass. */
export interface NextNode {
  readonly name: string;
  readonly title: string;
  /** "goal", "example", "claim", "case" or "foreign". */
  readonly kind: string;
  /** "failing" or "todo". */
  readonly state: string;
  readonly rank: number;
}

/** The goal that a repo's work is on. */
export type Marked =
  | { readonly state: "known"; readonly name: string; readonly title: string }
  /** No goal of the repo has the name. */
  | { readonly state: "unknown"; readonly name: string };

/** An issue that isn't done. */
export interface Card {
  readonly number: number;
  readonly title: string;
  /** The issue file's text after its title, trimmed: Markdown, shown as plain text. */
  readonly body: string;
  readonly stage: Stage;
  /** Open questions and documents that name it. */
  readonly forYou: number;
  /** Repos with an unanswered question from this repo that names it. */
  readonly waitsFor: readonly string[];
  /** The repo's block, as its deck shows it, if the block names this issue; otherwise null. */
  readonly blocked: Blocked | null;
  /** The issues it waits for, as its file's `needs:` lists them. */
  readonly needs: readonly Need[];
  /** The issues, not done, of the listed repos that wait for it: by repo, then number. */
  readonly holdsUp: readonly HeldUp[];
  /** Whether it waits for itself, through issues that aren't done. */
  readonly cycle: boolean;
}

/** An issue that a card waits for. */
export interface Need {
  /** As `needs:` names it, or the card's own repo. */
  readonly repo: string;
  readonly number: number;
  /** Null when it is unknown. */
  readonly title: string | null;
  /**
   * "dropped": closed without being done, so what needs it waits. "unknown": its repo isn't
   * listed or its issues can't be read, or it has no such issue.
   */
  readonly state: "open" | "doing" | "done" | "dropped" | "unknown";
}

/** An issue, not done, that waits for a card. */
export interface HeldUp {
  readonly repo: string;
  readonly number: number;
  readonly title: string;
}

/** Where an issue is. Only `next` and `waiting` can be handed to the repo, with "work on this". */
export type Stage =
  /**
   * Marked as being worked on; `session` tells whether a session of the repo runs, `stale`
   * that no session or subagent of it says it works on it.
   */
  | {
    readonly state: "doing";
    readonly session: "runs" | "none" | "unknown";
    readonly stale: boolean;
  }
  /** It was handed to the repo in this message, which has no reply yet. */
  | {
    readonly state: "handed";
    readonly message: number;
    readonly taken: boolean;
  }
  /** Open, and all it waits for is done. */
  | { readonly state: "next" }
  /** Open, and waits for an issue that isn't done or isn't known. */
  | { readonly state: "waiting" };

export interface HistoryEntry {
  readonly kind: "status" | "question" | "document";
  readonly id: number;
  readonly session: string;
  /** Its repo's. */
  readonly color: Color | null;
  /** When a status was sent, or an item closed, ready to show. */
  readonly at: string;
  readonly text: string;
  readonly files: readonly FileLink[];
  /**
   * A document's reply, or the answer to a question that isn't in parts; null for a
   * status, a question in parts, and a document that was only marked as read.
   */
  readonly reply: string | null;
  /** Whether it is a question in parts, whose answers are in `parts`. */
  readonly inParts: boolean;
  /** What a question asked, with every answer; empty for anything else. */
  readonly parts: readonly Part[];
}

export interface ReplyRequest {
  readonly item: number;
  readonly text: string;
}

export interface AnswersRequest {
  readonly item: number;
  readonly parts: readonly PartText[];
}

export interface AmendRequest {
  readonly item: number;
  readonly part: number;
  readonly text: string;
}

/** The boxes of a question that the operator keeps for later: those typed in. */
export interface DraftsRequest {
  readonly item: number;
  readonly parts: readonly PartText[];
}

export interface PartText {
  readonly part: number;
  readonly text: string;
}

/** The operator's answer to a run that waits for it: run it, or refuse it. */
export interface RunAnswerRequest {
  readonly id: number;
  readonly run: boolean;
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

export interface StartRequest {
  readonly repo: string;
  /** Whether to go on with the repo's latest conversation instead of a new one. */
  readonly resume: boolean;
}

export interface StopRequest {
  readonly repo: string;
  /** The id of the run to end. */
  readonly run: string;
}

export interface WorkRequest {
  readonly repo: string;
  /** The number of an open issue of the repo. */
  readonly issue: number;
}

export interface ErrorResponse {
  readonly error: string;
}

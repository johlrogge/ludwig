// The page as a view of its state. Everything from the daemon is shown as it came; what
// people write, as markdown that only ever makes text, never markup.

import type {
  Activity,
  Amended,
  Awaited,
  Blocked,
  Card,
  Color,
  Deck,
  Device,
  Disk,
  Doing,
  FileLink,
  GoalNode,
  HeldUp,
  HistoryEntry,
  Item,
  Managed,
  Message,
  MessageReply,
  Need,
  NotResponding,
  Now,
  OnIssue,
  Part,
  Push,
  RoadmapIssue,
  RoadmapSection,
  Run,
  RunCard,
  RunDiff,
  RunLine,
  RunState,
  Session,
  Stage,
  View as Data,
} from "./api.js";
import {
  type Act,
  type Action,
  amendingOf,
  amendKey,
  amendRequest,
  answeringOf,
  answerRequest,
  type AnswerSubject,
  boxOf,
  canHand,
  canStart,
  type CardSubject,
  type ClosedDraft,
  type FileContent,
  handingOf,
  inParts,
  isBusy,
  isOpened,
  isSaved,
  type Outgoing,
  outgoingRequest,
  type Pairing,
  type Progress,
  requestFor,
  revokeRequest,
  revokingOf,
  type RunAct,
  runRequest,
  type RunWork,
  runWorkOn,
  shownFile,
  type State,
  type Work,
  workOn,
  workRequest,
} from "./state.js";
import { onKey } from "./keys.js";
import { type Theme, THEMES } from "./theme.js";
import { markdown } from "./markdown.js";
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
const ANSWER: LabelledAct = ["reply", "Send answer"];

/** What a question in several parts offers, below its parts. */
const PARTS_ACTS: readonly LabelledAct[] = [
  ["submit", "Submit"],
  ["save", "Save"],
  PUT_OFF,
];

const SUBMIT_HINT =
  "Submit sends the parts you filled; the rest stay open. Ctrl+Enter submits.";

/** Whether what is in the boxes is kept, for later or another device. */
function savedNote(work: Work): string {
  if (!isSaved(work)) return " Not saved.";
  const kept = Object.values(work.saved).some((text) => text.trim() !== "");
  return kept ? " Saved." : "";
}

/** What a waiting item offers, by kind. */
const KINDS: Readonly<
  Record<Item["kind"], { box: string; acts: readonly LabelledAct[] }>
> = {
  question: {
    box: "Your answer",
    acts: [ANSWER, PUT_OFF],
  },
  document: {
    box: "Your reply",
    acts: [["read", "Mark as read"], ["reply", "Send reply"], PUT_OFF],
  },
};

/** What an act on a managed repo is called, before and while it is under way. */
const RUN_ACTS: Readonly<Record<RunAct, { label: string; busy: string }>> = {
  start: { label: "Start new conversation", busy: "Starting…" },
  continue: { label: "Continue the latest", busy: "Continuing…" },
  stop: { label: "Stop", busy: "Stopping…" },
};

const NOT_ISOLATED =
  "Not isolated: it can reach your files, your keys and this page. " +
  "To isolate it, stop it and start it again.";

const CONTINUE_FAILED = "Continuing the latest conversation failed at once.";

const STALE = "This is the last that was known: the latest look at it failed.";

const UNLISTED = "Not on the list of repos any more, so it can't be started.";

const SEND_HINT = h("span", { class: "hint" }, "Ctrl+Enter sends");

const AMEND_WARNING = "The session may already have acted on this answer. " +
  "Amending tells it and records the new text; it undoes nothing it did.";

const THEME_LABELS: Readonly<Record<Theme, string>> = {
  auto: "Auto",
  light: "Light",
  dark: "Dark",
};

/** The page's colors: the device's own choice, or always light, or always dark. */
function themeSwitch(chosen: Theme): View<Action> {
  return h(
    "div",
    { class: "theme", role: "group", "aria-label": "Colors" },
    THEMES.map((theme) =>
      h("button", {
        key: theme,
        type: "button",
        "aria-pressed": `${theme === chosen}`,
        on: { click: { type: "theme", theme } },
      }, THEME_LABELS[theme])
    ),
  );
}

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
          themeSwitch(state.theme),
        ),
        state.view && [
          ...overview(state, state.view),
          waiting(state, state.view),
          write(state.outgoing, state.view),
          ...repos(state, state.view),
          ...devices(state, state.view),
          ...later(state, state.view),
          sessions(state, state.view),
          messages(state, state.view),
          history(state, state.view),
        ],
      ),
    ],
  };
}

function title({ view, connection }: State): string {
  const count = (view?.waiting.length ?? 0) + (view?.runs.length ?? 0) +
    (view?.pushes.length ?? 0);
  const name = count > 0 ? `(${count}) Ludwig` : "Ludwig";
  return connection === "lost" ? `Not connected: ${name}` : name;
}

/** One deck per repo, all at once: what goes on, and what waits for whom. */
function overview(state: State, { decks }: Data): View<Action>[] {
  return decks.length === 0 ? [] : [
    h(
      "section",
      { key: "overview", class: "overview", "aria-labelledby": "overview" },
      h("h2", { id: "overview" }, "Overview"),
      h(
        "div",
        { class: "decks" },
        decks.map((deck, i) => deckOf(state, deck, i)),
      ),
    ),
  ];
}

/** Ids come from the position: a repo's name may have spaces, which split a reference. */
function deckOf(state: State, deck: Deck, position: number): View<Action> {
  const {
    repo,
    color,
    now,
    forYou,
    untaken,
    blocked,
    notResponding,
    doing,
    onIssues,
    moreOnIssues,
    ssh,
    runs,
    toPush,
  } = deck;
  const id = `deck-${position}`;
  return h(
    "section",
    { key: repo, class: `deck ${band(color)}`, "aria-labelledby": id },
    h(
      "div",
      { class: "headline" },
      ...(blocked === null ? [] : blockLines(
        `${
          blocked.issue === null ? "" : ` on #${blocked.issue}`
        } since ${blocked.at}`,
        blocked,
      )),
      notResponding === null ? null : notRespondingLine(notResponding),
      h("p", { id, class: "repo named" }, repo),
      stateLine(now, onIssuesOf(onIssues, moreOnIssues)),
      h("p", { class: "heard" }, headline(deck)),
      doing === null ? null : nowLine(doing),
      ssh.length === 0
        ? null
        : h("p", { class: "ssh" }, `Reaches by SSH: ${ssh.join(", ")}`),
      toPush === null ? null : h("p", { class: "to-push" }, toPush),
      forYou === 0
        ? null
        : h("p", { class: "count" }, `Waiting for you: ${forYou}`),
      untaken === 0
        ? null
        : h("p", { class: "untaken" }, `Messages not taken yet: ${untaken}`),
      runs.length === 0 ? null : h("div", { class: "ran" }, runs.map(ranLine)),
    ),
    ...roadmapOf(state, deck, id),
    ...goalsOf(state, deck),
    ...cardsOf(state, deck, id),
  );
}

/**
 * Above everything else on a deck or card; the reason is the repo's text, never markup. One
 * that only a session's own word says is of the repo is marked so.
 */
function blockedLine(
  about: string,
  reason: string,
  proven = true,
  flag = "BLOCKED",
): View<Action> {
  return h(
    "p",
    { class: "blocked" },
    h("span", { class: "flag" }, flag),
    proven ? null : h("span", { class: "claimed" }, " (not verified)"),
    `${about}: ${reason}`,
  );
}

/**
 * A block, on a deck or a card, and what it waits on below it, as the daemon says it
 * stands. One that waits for the operator's answer to open questions says so, and links
 * them.
 */
function blockLines(
  about: string,
  { reason, proven, waits }: Blocked,
): View<Action>[] {
  const blocked = blockedLine(about, reason, proven);
  const below = (...said: (string | View<Action>)[]) =>
    h("p", { class: "waits" }, ...said);
  switch (waits.kind) {
    case "something":
      return [blocked];
    case "repo":
      return [blocked, below(`Waits for ${waits.repo}`)];
    case "held":
      return [
        blockedLine(about, reason, proven, "WAITS FOR YOUR ANSWER"),
        below("To ", ...awaitedLinks(waits.awaited)),
      ];
    case "putOff":
      return [
        blocked,
        below("Waits on what you put off: ", ...awaitedLinks(waits.awaited)),
      ];
    case "answered":
      return [blocked, below("You answered; it hasn't gone on yet")];
    case "unasked":
      return [
        blocked,
        below("Says it waits for your answer, but asked nothing"),
      ];
  }
}

/** "question 3, document 5", each a link to its item. */
function awaitedLinks(awaited: readonly Awaited[]): (string | View<Action>)[] {
  return awaited.flatMap((one, i) => [i === 0 ? "" : ", ", awaitedLink(one)]);
}

function awaitedLink({ id, kind }: Awaited): View<Action> {
  return h("a", { href: `#item-${id}` }, `${kind} ${id}`);
}

/** Its session didn't take Ludwig's check in time; why a restart failed is text. */
function notRespondingLine(
  { since, ping, restart }: NotResponding,
): View<Action> {
  const done = (() => {
    switch (restart.state) {
      case "restarting":
        return "Ludwig restarts it with its conversation";
      case "restarted":
        return `Ludwig restarted it with its conversation at ${restart.at}`;
      case "failed":
        return `Ludwig couldn't restart it: ${restart.why}`;
      case "cannotTell":
        return `not restarted: Ludwig can't tell whether you have it open in a terminal (${restart.why})`;
      case "joined":
        return "not restarted while you have it open in a terminal";
      case "notAgain":
        return `not restarted again: Ludwig restarted it at ${restart.last}, less than an hour before`;
    }
  })();
  return h(
    "p",
    { class: "blocked not-responding" },
    h("span", { class: "flag" }, "NOT RESPONDING"),
    ` since ${since}: it didn't take Ludwig's message ${ping}; ${done}`,
  );
}

/**
 * What the repo does now, and since when, then its questions for you; what it waits for is
 * text, never markup.
 */
function stateLine(now: Now, on: View<Action>[]): View<Action> {
  const { questions } = now;
  const asked = questions === 0
    ? ""
    : ` · ${questions} ${questions === 1 ? "question" : "questions"} for you`;
  const line = (text: string) =>
    h("p", { class: `state now-${now.state}` }, text + asked, ...on);
  switch (now.state) {
    case "waiting":
      return line(`waiting for you: ${now.for}`);
    case "working": {
      const agents = now.agents === 1 ? "1 agent" : `${now.agents} agents`;
      const what = now.agents === 0
        ? "working"
        : `working: ${agents} in the background`;
      const outside = now.outside ? " · outside Ludwig" : "";
      return line(`${what} · ${now.minutes} min${outside}`);
    }
    case "idle":
      return line(`idle since ${now.since}`);
    case "notRunning":
      return line("not running");
    case "unknown":
      return line(`not known what it does, since ${now.since}`);
  }
}

/**
 * The issues being worked on, after what the repo does: "#N title", with who when several
 * work, marked stale when marked as doing while nobody says so; titles are text.
 */
function onIssuesOf(on: readonly OnIssue[], more: number): View<Action>[] {
  const one = ({ number, title, by, stale }: OnIssue): View<Action> =>
    h(
      "span",
      { class: "on-issue" },
      title === null ? `#${number}` : `#${number} ${title}`,
      by.length === 0 ? null : ` (${by.join(", ")})`,
      stale ? h("span", { class: "stale-issue" }, " (stale)") : null,
    );
  const shown = on.flatMap((issue) => [" · ", one(issue)]);
  return more === 0 ? shown : [...shown, ` · ${more} more`];
}

/** What a session does now; its text, never markup. */
function nowLine({ text, minutes, proven }: Doing): View<Action> {
  return h(
    "p",
    { class: "now" },
    `now: ${text} (${minutes}m ago)`,
    proven ? null : h("span", { class: "claimed" }, " (not verified)"),
  );
}

const SESSION: Readonly<Record<Deck["session"], string>> = {
  runs: "A session runs",
  none: "No session runs",
  unknown: "Not known whether a session runs",
};

/** Whether a session runs, listens or waits for an answer, and when it was last heard. */
function headline(
  { session, listening, asking, lastSeen }: Deck,
): View<Action>[] {
  const doing = asking.length > 0
    ? "Waits for an answer"
    : listening
    ? "Listens for messages"
    : SESSION[session];
  return [
    h("span", { class: asking.length > 0 ? "asking" : "doing" }, doing),
    ". ",
    h(
      "span",
      { class: "at" },
      lastSeen === null ? "Never heard from" : `Last heard from ${lastSeen}`,
    ),
  ];
}

function cardsOf(
  state: State,
  deck: Deck,
  deckId: string,
): (View<Action> | null)[] {
  const { issues, repo } = deck;
  switch (issues.state) {
    case "none":
      return [h("p", { class: "empty" }, `No issues: ${issues.why}`)];
    case "unread":
      return [h("p", { class: "empty" }, "Its issues aren't read yet.")];
    case "bad":
      return [
        h(
          "p",
          { class: "error" },
          `Its issues can't be read: ${issues.problem}`,
        ),
      ];
    case "read":
      return issues.cards.length === 0
        ? [h("p", { class: "empty" }, "No open issues.")]
        : cardLists(state, repo, issues.cards, deckId);
  }
}

/**
 * A repo's roadmap, folded behind "roadmap 2 sections · 3/5 done · 1 not tied"; unfolded,
 * its sections in plan order, each with its open issues linking to their cards, then the
 * open issues that name a section it doesn't have, then those that name none. A repo
 * without a roadmap shows nothing of it.
 */
function roadmapOf(
  state: State,
  { repo, roadmap }: Deck,
  deckId: string,
): (View<Action> | null)[] {
  switch (roadmap.state) {
    case "none":
    case "unread":
      return [];
    case "bad":
      return [
        h(
          "p",
          { class: "error" },
          `Its roadmap can't be read: ${roadmap.problem}`,
        ),
      ];
    case "issuesBad": {
      const { sections } = roadmap;
      const unfolded = state.roadmapUnfolded.has(repo);
      const summary = `${
        sectionsOf(sections.length)
      } · its issues can't be read`;
      return [
        roadmapFold(repo, unfolded, summary, () => [
          h(
            "ul",
            { class: "sections" },
            sections.map(({ key, title }) =>
              h(
                "li",
                { key: `section ${key}`, class: "section" },
                h("p", { class: "title" }, title),
              )
            ),
          ),
        ]),
      ];
    }
    case "read": {
      const { sections, done, total, notTied, unknown, untied, cut } = roadmap;
      const unfolded = state.roadmapUnfolded.has(repo);
      const summary = [
        sectionsOf(sections.length),
        `${done}/${total} done`,
        ...(notTied === 0 ? [] : [`${notTied} not tied`]),
      ].join(" · ");
      const issue = (
        { number, title, stage }: RoadmapIssue,
        note = "",
      ): View<Action> =>
        h(
          "li",
          { key: number },
          h(
            "p",
            { class: "issue" },
            h("a", { href: `#${deckId}-${number}` }, `#${number} ${title}`),
            ` · ${STAGES[stage.state]}${note}`,
          ),
        );
      const hints = (
        key: string,
        title: string,
        items: View<Action>[],
      ): View<Action> | null =>
        items.length === 0 ? null : h(
          "li",
          { key, class: "hint" },
          h("p", { class: "title" }, title),
          h("ul", {}, items),
        );
      return [
        roadmapFold(
          repo,
          unfolded,
          summary,
          () => [
            h(
              "ul",
              { class: "sections" },
              ...sections.map(sectionOf(issue)),
              hints(
                "unknown",
                "Unknown section",
                unknown.map((item) => issue(item, ` · \`${item.section}\``)),
              ),
              hints(
                "untied",
                "Not on the roadmap",
                untied.map((item) => issue(item)),
              ),
            ),
            cut === null ? null : h(
              "p",
              { class: "cut" },
              `Not every open issue is listed: ${cut}`,
            ),
          ],
        ),
      ];
    }
  }
}

/** "roadmap 2 sections", plural or not. */
function sectionsOf(count: number): string {
  return `roadmap ${count} ${count === 1 ? "section" : "sections"}`;
}

/** A repo's roadmap behind its one line; what `shown` gives only while unfolded. */
function roadmapFold(
  repo: string,
  unfolded: boolean,
  summary: string,
  shown: () => (View<Action> | null)[],
): View<Action> {
  return h(
    "details",
    {
      key: "roadmap",
      class: "roadmap",
      open: unfolded,
      on: {
        toggle: ({ currentTarget }) => ({
          type: "roadmapUnfolded",
          repo,
          open: currentTarget.open,
        }),
      },
    },
    h("summary", {}, summary),
    ...(unfolded ? shown() : []),
  );
}

/** "Decks show work · 3/5 done · 1 dropped", then its open issues. */
function sectionOf(
  issue: (item: RoadmapIssue) => View<Action>,
): (section: RoadmapSection) => View<Action> {
  return ({ key, title, done, total, dropped, issues }) =>
    h(
      "li",
      { key: `section ${key}`, class: "section" },
      h(
        "p",
        { class: "title" },
        [
          title,
          `${done}/${total} done`,
          ...(dropped === 0 ? [] : [`${dropped} dropped`]),
        ].join(" · "),
      ),
      issues.length === 0 ? null : h("ul", {}, issues.map((i) => issue(i))),
    );
}

/**
 * A repo's goals, folded behind "goals 5/9 done · on: Decks show work", and whether they
 * are fresh; unfolded, the open ones as a tree, the marked one highlighted. A repo without
 * goals to read shows nothing of them.
 */
function goalsOf(
  state: State,
  { repo, goals }: Deck,
): (View<Action> | null)[] {
  switch (goals.state) {
    case "none":
    case "unread":
      return [];
    case "bad":
      return [
        h("p", { class: "error" }, `Its goals can't be read: ${goals.problem}`),
      ];
    case "read": {
      const { fresh, done, total, open, cut, marked } = goals;
      const unfolded = state.goalsUnfolded.has(repo);
      const on = marked === null
        ? ""
        : marked.state === "known"
        ? ` · on: ${marked.title}`
        : ` · on: unknown goal ${marked.name}`;
      return [
        h(
          "details",
          {
            key: "goals",
            class: "goals",
            open: unfolded,
            on: {
              toggle: ({ currentTarget }) => ({
                type: "goalsUnfolded",
                repo,
                open: currentTarget.open,
              }),
            },
          },
          h("summary", {}, `goals ${done}/${total} done${on}`),
          unfolded ? goalList(open) : null,
          unfolded && cut !== null
            ? h("p", { class: "cut" }, `Not every open goal is shown: ${cut}`)
            : null,
          unfolded ? h("p", { class: "done" }, `${done} done`) : null,
        ),
        fresh.state === "fresh"
          ? null
          : h("p", { class: "stale" }, `not fresh: ${fresh.why}`),
      ];
    }
  }
}

function goalList(goals: readonly GoalNode[]): View<Action> {
  return h("ul", { class: "tree" }, goals.map(goalOf));
}

/** "Decks show work · 2 open", what fails behind it and what is next; then its subgoals. */
function goalOf(goal: GoalNode, position: number): View<Action> {
  const key = `${position} ${goal.name}`;
  if (goal.kind === "again") {
    return h(
      "li",
      { key, class: "goal" },
      h(
        "p",
        { class: "title" },
        goal.title,
        h("span", { class: "again" }, " (shown above)"),
      ),
    );
  }
  const { title, open, failing, failingMore, next, marked, subgoals } = goal;
  const more = failingMore === 0 ? "" : ` and ${failingMore} more`;
  return h(
    "li",
    { key, class: marked ? "goal marked" : "goal" },
    h(
      "p",
      { class: "title" },
      marked ? h("span", { class: "flag" }, "ON ") : null,
      `${title} · ${open} open`,
    ),
    failing.length === 0
      ? null
      : h("p", { class: "failing" }, `failing: ${failing.join(", ")}${more}`),
    next.length === 0 ? null : h(
      "p",
      { class: "next" },
      `next: ${
        next.map(({ title, kind, state }) => `${title} (${kind}, ${state})`)
          .join(", ")
      }`,
    ),
    subgoals.length === 0 ? null : goalList(subgoals),
  );
}

/** Whether a card at this stage is being worked on. */
const WORKED_ON: Readonly<Record<Stage["state"], boolean>> = {
  doing: true,
  handed: true,
  next: false,
  waiting: false,
};

/** Listed, not folded: it is being worked on, waits for the operator, or is blocked. */
function isListed({ stage, forYou, blocked }: Card): boolean {
  return WORKED_ON[stage.state] || forYou > 0 || blocked !== null;
}

/**
 * The cards that are listed, then the rest folded behind a line that counts them by
 * stage, "3 next · 1 blocked by needs"; each list in the order the cards came.
 */
function cardLists(
  state: State,
  repo: string,
  cards: readonly Card[],
  deckId: string,
): (View<Action> | null)[] {
  const list = (key: string, shown: readonly Card[]) =>
    h(
      "ul",
      { key },
      shown.map((card) =>
        cardOf(state, { repo, issue: card.number }, card, deckId)
      ),
    );
  const listed = cards.filter(isListed);
  const rest = cards.filter((card) => !isListed(card));
  const open = state.issuesUnfolded.has(repo);
  return [
    listed.length === 0 ? null : list("listed", listed),
    rest.length === 0 ? null : h(
      "details",
      {
        key: "rest",
        class: "rest",
        open,
        on: {
          toggle: ({ currentTarget }) => ({
            type: "issuesUnfolded",
            repo,
            open: currentTarget.open,
          }),
        },
      },
      h("summary", {}, countsOf(rest)),
      open ? list("rest", rest) : null,
    ),
  ];
}

/** "3 next · 1 blocked by needs": the stages that have cards, in the order of `STAGES`. */
function countsOf(cards: readonly Card[]): string {
  return Object.entries(STAGES)
    .map(([stage, name]) => ({
      name,
      count: cards.filter((card) => card.stage.state === stage).length,
    }))
    .filter(({ count }) => count > 0)
    .map(({ name, count }) => `${count} ${name.toLowerCase()}`)
    .join(" · ");
}

const STAGES: Readonly<Record<Stage["state"], string>> = {
  doing: "Doing",
  handed: "Handed",
  next: "Next",
  waiting: "Blocked by needs",
};

function cardOf(
  state: State,
  subject: CardSubject,
  {
    number,
    title,
    body,
    stage,
    forYou,
    waitsFor,
    blocked,
    needs,
    holdsUp,
    cycle,
  }: Card,
  deckId: string,
): View<Action> {
  const id = `${deckId}-${number}`;
  const attempt = handingOf(state, subject);
  const opened = isOpened(state, subject);
  return h(
    "li",
    { key: number, class: "card", "data-stage": stage.state },
    ...(blocked === null ? [] : blockLines("", blocked)),
    h("span", { class: "stage" }, STAGES[stage.state]),
    h(
      "div",
      { class: "about" },
      h(
        "details",
        {
          open: opened,
          on: {
            toggle: ({ currentTarget }) => ({
              type: "opened",
              card: subject,
              open: currentTarget.open,
            }),
          },
        },
        h("summary", { id, class: "title" }, `#${number} ${title}`),
        opened ? bodyOf(body) : null,
      ),
      stageNote(stage),
      cycle
        ? h("p", { class: "cycle" }, "In a cycle: it waits for itself")
        : null,
      needs.length === 0 ? null : h(
        "p",
        { class: "needs" },
        `Needs ${needs.map(needOf).join(", ")}`,
      ),
      holdsUp.length === 0 ? null : h(
        "p",
        { class: "needs" },
        `Holds up ${holdsUp.map(heldOf).join(", ")}`,
      ),
      forYou === 0
        ? null
        : h("p", { class: "count" }, `Waiting for you: ${forYou}`),
      waitsFor.length === 0 ? null : h(
        "p",
        { class: "count" },
        `Asked ${waitsFor.join(", ")}, no answer yet`,
      ),
    ),
    failure({ attempt }),
    attempt?.phase === "failed"
      ? h("button", {
        type: "button",
        "aria-describedby": id,
        on: { click: { type: "dismissHanding", card: subject } },
      }, "Dismiss")
      : null,
    canHand(stage)
      ? h("button", {
        type: "button",
        "aria-describedby": id,
        disabled: workRequest(state, subject) === null,
        on: { click: { type: "work", card: subject } },
      }, isBusy({ attempt }) ? "Handing it over…" : "Work on this")
      : null,
  );
}

/** "ludwig #30 Secrets (open)"; an unknown one has no title. The one place that says it. */
function needOf({ repo, number, title, state }: Need): string {
  return `${repo} #${number}${title === null ? "" : ` ${title}`} (${state})`;
}

/** "ludwig #29 Secrets: loose ends". */
function heldOf({ repo, number, title }: HeldUp): string {
  return `${repo} #${number} ${title}`;
}

function bodyOf(body: string): View<Action> {
  return body === ""
    ? h("p", { class: "empty" }, "No text below the title.")
    : h("div", { class: "body markdown" }, markdown(body));
}

/** What someone wrote, rendered as markdown. */
function written(text: string): View<Action> {
  return h("div", { class: "text markdown" }, markdown(text));
}

function stageNote(stage: Stage): View<Action> | null {
  switch (stage.state) {
    case "doing":
      return stage.session === "runs" && !stage.stale ? null : h(
        "p",
        { class: "doubt" },
        stage.session === "none"
          ? "Marked as being worked on, but no session runs"
          : stage.session === "unknown" && !stage.stale
          ? "Marked as being worked on; not known whether a session runs"
          : stage.session === "unknown"
          ? "Stale: marked as being worked on, but no session says it works on it; not known whether a session runs"
          : "Stale: marked as being worked on, but no session says it works on it",
      );
    case "handed":
      return h(
        "p",
        { class: stage.taken ? "taken" : "untaken" },
        stage.taken ? "Taken, no reply yet" : "Not taken yet",
      );
    case "next":
    case "waiting":
      return null;
  }
}

function waiting(state: State, { waiting, runs, pushes }: Data): View<Action> {
  return h(
    "section",
    { key: "waiting", class: "waiting", "aria-labelledby": "waiting" },
    h("h2", { id: "waiting" }, "Waiting for you"),
    waiting.length + runs.length + pushes.length === 0
      ? h("p", { class: "empty" }, NOTHING_WAITING[state.connection])
      : [
        ...runs.map((run) => runCard(state, run)),
        ...pushes.map(pushCard),
        ...waiting.map((item) => waitingItem(state, item)),
      ],
    unsent(state, ["waiting", "later"], "history"),
  );
}

/**
 * A run of a command with a secret that waits for the operator: a question from Ludwig
 * itself, for the repo, in a frame of its own that no session's question has, with each
 * argument that runs in a box of its own. Nothing in it is a session's markdown, and it is
 * no article, as every question of a session's is.
 */
function runCard(state: State, run: RunCard): View<Action> {
  const { id, repo, name, argv, at, until, color, diff } = run;
  const about = `run-${id}`;
  const answer = (yes: boolean, label: string) => {
    const attempt = answeringOf(state, id, yes);
    return h("button", {
      key: label,
      class: yes ? "run-it" : "refuse",
      type: "button",
      "aria-describedby": about,
      // He approves only a tree whose change he could read whole; he can always refuse.
      disabled: answerRequest(state, id, yes) === null ||
        (yes && diff !== null && diff.blocked !== null),
      on: { click: { type: "answerRun", id, run: yes } },
    }, progressOr(label, attempt));
  };
  const failed = [true, false].flatMap((yes) =>
    failure({ attempt: answeringOf(state, id, yes) })
  );
  return h(
    "div",
    {
      key: about,
      class: `item run ${band(color)}`,
      role: "group",
      "aria-label": `Ludwig asks, for ${repo}: run ${name}?`,
    },
    h(
      "p",
      { class: "byline" },
      h("span", { class: "ludwig" }, "Ludwig"),
      " for ",
      named(repo),
      " ",
      h("span", { class: "at" }, at),
    ),
    h(
      "div",
      { id: about, class: "content" },
      h(
        "p",
        { class: "text" },
        "Run ",
        h("code", { class: "command" }, name),
        ` with ${repo}'s secret? Exactly this runs, each argument in a box:`,
      ),
      h(
        "div",
        { class: "argv", "aria-label": "What runs, one argument a box" },
        argv.map((arg, n) => h("code", { key: n, class: "arg" }, arg)),
      ),
      diff === null ? null : changed(diff),
      h(
        "p",
        { class: "until" },
        `Answer by ${until}; after that it can't run.`,
      ),
    ),
    h("div", { class: "acts" }, answer(true, "Run"), answer(false, "Refuse")),
    ...failed,
  );
}

/**
 * What a repo has to push beyond develop, from Ludwig itself, with the command that pushes
 * it as code to select and copy: the operator runs it himself, and nothing here does. It
 * goes by itself once a look finds it pushed.
 */
function pushCard(
  { repo, color, text, command, url, warning }: Push,
): View<Action> {
  return h(
    "div",
    {
      key: `push-${repo}`,
      class: `item push ${band(color)}`,
      role: "group",
      "aria-label": `Ludwig, for ${repo}: something to push`,
    },
    h(
      "p",
      { class: "byline" },
      h("span", { class: "ludwig" }, "Ludwig"),
      " for ",
      named(repo),
    ),
    h(
      "div",
      { class: "content" },
      h("p", { class: "text" }, text),
      h("p", { class: "to" }, `It goes to ${url}`),
      h("pre", { class: "command" }, h("code", {}, command)),
      warning === null ? null : h("p", { class: "warning" }, warning),
    ),
  );
}

/**
 * The files of a branch that a run works on: what changed since the tree that the
 * operator last approved for its command, each line as git wrote it, colored by whether
 * it was taken out or put in.
 */
function changed(
  { tree, since, text, truncated, note, blocked }: RunDiff,
): View<Action> {
  const about = since === null
    ? `It runs on tree ${tree} of the repo's files, which you never approved for it. All of it:`
    : `It runs on tree ${tree} of the repo's files. What changed since ${since}, the last you approved for it:`;
  const shown = text !== ""
    ? h(
      "pre",
      { class: "diff" },
      text.split("\n").slice(0, text.endsWith("\n") ? -1 : undefined).map((
        line,
        n,
      ) => h("span", { key: n, class: diffLine(line) }, `${line}\n`)),
    )
    : blocked === null
    ? h("p", { class: "unchanged" }, "Nothing changed.")
    : null;
  return h(
    "div",
    { class: "files" },
    h("p", { class: "tree" }, about),
    note === null ? null : h("p", { class: "note" }, `${note}.`),
    shown,
    truncated
      ? h("p", { class: "cut" }, "The diff is longer; it is cut here.")
      : null,
    blocked === null
      ? null
      : h("p", { class: "blocked" }, `${blocked}. You can only refuse it.`),
  );
}

/** What a line of git's diff is. */
function diffLine(line: string): string {
  if (/^(diff |index |--- |\+\+\+ |new file|deleted file|Binary )/.test(line)) {
    return "meta";
  }
  if (line.startsWith("@@")) return "hunk";
  if (line.startsWith("+")) return "added";
  if (line.startsWith("-")) return "removed";
  return "same";
}

/** What a run on a deck came to. */
function ranLine({ id, name, at, stage }: RunLine): View<Action> {
  return h(
    "p",
    { key: id, class: "ran-line" },
    "Command ",
    h("code", { class: "command" }, name),
    `, ${at}: ${outcomeOf(stage)}`,
  );
}

function outcomeOf(stage: RunState): string {
  switch (stage.state) {
    case "waiting":
      return "waits for you";
    case "running":
      return "running";
    case "exited":
      return `ran, exit ${stage.exit}`;
    case "timedOut":
      return "timed out";
    case "withheld":
      return "ran, output withheld: it held the secret";
    case "unchecked":
      return "ran, output withheld: it was cut, and the secret is too long to check across the cut";
    case "notRun":
      return `not run: ${stage.why}`;
    case "refused":
      return "refused";
    case "expired":
      return "expired unanswered";
    case "unknown":
      return "unknown: Ludwig restarted";
    case "unanswered":
      return "not run: Ludwig restarted before it was answered";
    case "lost":
      return `ended, but not recorded: ${stage.why}`;
  }
}

function waitingItem(state: State, item: Item): View<Action> {
  const { id, session, color, proven, at, kind, parts } = item;
  const { box, acts } = KINDS[kind];
  const work = workOn(state, id);
  return h(
    "article",
    { key: id, class: `item ${band(color)}` },
    byline(sender(named(session), proven), at),
    h("div", { id: `item-${id}`, class: "content" }, content(state, item)),
    inParts(item)
      ? partsForm(state, id, parts, work)
      : answerBox(id, box, acts, work, parts[0]?.options),
  );
}

/**
 * A question in several parts: each part with its answer, or with a box and a button for
 * each answer it offers, which fills the box. One submit sends the filled boxes.
 */
function partsForm(
  state: State,
  id: number,
  parts: readonly Part[],
  work: Work,
): View<Action>[] {
  return [
    h(
      "ol",
      { class: "parts" },
      parts.map((part) => partOf(state, id, part, work)),
    ),
    h(
      "div",
      { class: "acts" },
      PARTS_ACTS.map((act) => actButton(id, act, work)),
      h("span", { class: "hint" }, SUBMIT_HINT + savedNote(work)),
    ),
    ...failure(work),
  ];
}

function partOf(
  state: State,
  item: number,
  part: Part,
  work: Work,
): View<Action> {
  const { part: n, text, options, answer, answeredAt } = part;
  const asks = `part-${item}-${n}`;
  const box = `answer-${item}-${n}`;
  return h(
    "li",
    { key: n, class: answer === null ? "part" : "part answered" },
    h("div", { id: asks, class: "asks" }, written(text ?? "")),
    answer === null
      ? [
        h("label", { for: box }, `Your answer to part ${n}`),
        h("textarea", {
          id: box,
          name: `${item}:${n}`,
          "aria-describedby": asks,
          rows: 2,
          value: boxOf(work, n),
          readonly: isBusy(work),
          on: { input: draftPart, keydown: submitOnModEnter },
        }),
        ...(options.length === 0
          ? []
          : [optionButtons(item, options, work, asks, (text) => ({
            type: "draftPart",
            item,
            part: n,
            text,
          }))]),
      ]
      : yourAnswer(state, item, part, `You, ${answeredAt}:`),
  );
}

/**
 * The operator's answer to a part, as it is now, and how it was amended; with a button
 * that opens a box to amend it, if it can be.
 */
function yourAnswer(
  state: State,
  item: number,
  part: Part,
  label: string,
): View<Action> {
  const { part: n, answer, amended, amendable } = part;
  const answering = { item, part: n };
  const amending = amendingOf(state, answering);
  return h(
    "div",
    { class: "quote" },
    h("p", { class: "reply-label" }, label),
    written(answer ?? ""),
    amended && amendedOf(state, answering, amended),
    !amendable ? null : amending === null
      ? h("button", {
        key: "amend",
        class: "amend",
        type: "button",
        on: { click: { type: "amend", answer: answering, open: true } },
      }, "Amend")
      : amendBox(state, answering),
  );
}

/** When the answer was amended, the message that told its repo, and what it was. */
function amendedOf(
  state: State,
  answer: AnswerSubject,
  { at, was, notice }: Amended,
): View<Action>[] {
  const open = state.earlier.has(amendKey(answer));
  return [
    h(
      "p",
      { class: "amended" },
      `amended ${at} · `,
      h("a", { href: `#item-${notice}` }, `told in message ${notice}`),
    ),
    h(
      "details",
      {
        class: "earlier",
        open,
        on: {
          toggle: ({ currentTarget }) => ({
            type: "earlier",
            answer,
            open: currentTarget.open,
          }),
        },
      },
      h("summary", {}, "earlier"),
      was.map(({ text, at }, n) =>
        h(
          "div",
          { key: n, class: "was" },
          h("p", { class: "at" }, at),
          written(text),
        )
      ),
    ),
  ];
}

/** The box to amend an answer, below what amending does and doesn't do. */
function amendBox(state: State, answer: AnswerSubject): View<Action>[] {
  const amending = amendingOf(state, answer);
  const attempt = amending?.attempt ?? null;
  const busy = isBusy({ attempt });
  const box = `amend-${answer.item}-${answer.part}`;
  const warning = `${box}-warning`;
  return [
    h("p", { id: warning, class: "warning" }, AMEND_WARNING),
    h("label", { for: box }, "Your amended answer"),
    h("textarea", {
      id: box,
      name: amendKey(answer),
      "aria-describedby": warning,
      rows: 2,
      value: amending?.text ?? "",
      readonly: busy,
      on: { input: amendTyped, keydown: amendOnModEnter },
    }),
    h(
      "div",
      { class: "acts" },
      h("button", {
        key: "send",
        class: "amend",
        type: "button",
        disabled: amendRequest(state, answer) === null,
        on: { click: { type: "sendAmend", answer } },
      }, progressOr("Send amendment", attempt)),
      h("button", {
        key: "cancel",
        type: "button",
        disabled: busy,
        on: { click: { type: "amend", answer, open: false } },
      }, "Cancel"),
      SEND_HINT,
    ),
    ...failure({ attempt }),
  ];
}

/**
 * The box and buttons for the item whose content has the id `item-<id>`, with a button
 * for each answer it offers.
 */
function answerBox(
  id: number,
  label: string,
  acts: readonly LabelledAct[],
  work: Work,
  options: readonly string[] = [],
): View<Action>[] {
  return [
    h("label", { for: `reply-${id}` }, label),
    h("textarea", {
      id: `reply-${id}`,
      name: String(id),
      "aria-describedby": `item-${id}`,
      rows: 2,
      value: work.text,
      readonly: isBusy(work),
      on: { input: draft, keydown: replyOnModEnter },
    }),
    ...(options.length === 0 ? [] : [optionButtons(id, options, work)]),
    h(
      "div",
      { class: "acts" },
      acts.map((act) => actButton(id, act, work)),
      SEND_HINT,
    ),
    ...failure(work),
  ];
}

/**
 * One button for each answer a question offers, described by its question; a click answers
 * with its text, unless `chosen` makes another action of it.
 */
function optionButtons(
  item: number,
  options: readonly string[],
  work: Work,
  describedBy = `item-${item}`,
  chosen = (text: string): Action => ({ type: "choose", item, text }),
): View<Action> {
  return h(
    "div",
    { class: "options" },
    options.map((text, n) =>
      h(
        "button",
        {
          key: `option-${n}`,
          class: "option",
          type: "button",
          "aria-describedby": describedBy,
          disabled: isBusy(work),
          on: { click: chosen(text) },
        },
        text,
      )
    ),
  );
}

function write(outgoing: Outgoing, { repos }: Data): View<Action> {
  const readonly = isBusy(outgoing);
  return h(
    "section",
    { key: "write", class: "write", "aria-labelledby": "write" },
    h("h2", { id: "write" }, "Write to a repo"),
    h(
      "div",
      { class: "fields" },
      h(
        "div",
        { class: "to" },
        h("label", { for: "write-to" }, "Repo"),
        h("input", {
          id: "write-to",
          name: "to",
          list: "repos",
          autocomplete: "off",
          value: outgoing.to,
          readonly,
          on: {
            input: ({ currentTarget }) => typed({ to: currentTarget.value }),
            keydown: sendOnModEnter,
          },
        }),
        h(
          "datalist",
          { id: "repos" },
          repos.map((name) => h("option", { key: name, value: name })),
        ),
      ),
      h(
        "div",
        { class: "message" },
        h("label", { for: "write-text" }, "Message"),
        h("textarea", {
          id: "write-text",
          name: "text",
          rows: 2,
          value: outgoing.text,
          readonly,
          on: {
            input: ({ currentTarget }) => typed({ text: currentTarget.value }),
            keydown: sendOnModEnter,
          },
        }),
      ),
    ),
    h(
      "div",
      { class: "acts" },
      h("button", {
        type: "button",
        disabled: outgoingRequest(outgoing) === null,
        on: { click: { type: "sendOutgoing" } },
      }, progressOr("Send message", outgoing.attempt)),
      SEND_HINT,
    ),
    failure(outgoing),
  );
}

function repos(
  state: State,
  { managed, problem, sharedLimit, disks }: Data,
): View<Action>[] {
  return managed.length === 0 && problem === null ? [] : [
    h(
      "section",
      { key: "repos", class: "repos", "aria-labelledby": "managed" },
      h("h2", { id: "managed" }, "Repos"),
      h(
        "p",
        { class: "note" },
        `Together the sessions may use ${sharedLimit} of memory.`,
      ),
      ...disks.map(diskLine),
      problem === null
        ? null
        : h("p", { class: "error", role: "alert" }, problem),
      h("ul", {}, managed.map((repo, i) => managedRepo(state, repo, i))),
    ),
  ];
}

/** Ids come from the position: a repo's name may have spaces, which split a reference. */
function managedRepo(
  state: State,
  repo: Managed,
  position: number,
): View<Action> {
  const { name, dir, limit, listed, stale, run } = repo;
  const work = runWorkOn(state, name);
  const nameId = `managed-${position}`;
  const questionId = `${nameId}-stop`;
  const { asking } = work;
  return h(
    "li",
    { key: name },
    h(
      "div",
      { class: "about" },
      h(
        "p",
        { class: "byline" },
        h("span", { id: nameId, class: "session" }, name),
        " ",
        h("span", { class: "dir" }, dir),
      ),
      ...runState(run, limit),
      repo.disk === null ? null : h("p", { class: "note" }, repo.disk),
      stale ? h("p", { class: "doubt" }, STALE) : null,
      listed ? null : h("p", { class: "note" }, UNLISTED),
    ),
    asking && run.state === "running"
      ? h("p", { id: questionId, class: "question" }, stopQuestion(name, run))
      : null,
    h(
      "div",
      { class: "acts" },
      run.state === "running"
        ? stopButtons(state, name, asking ? questionId : nameId)
        : canStart(repo)
        ? startButtons(state, name, nameId)
        : null,
    ),
    failure(work),
  );
}

function startButtons(
  state: State,
  repo: string,
  describedBy: string,
): View<Action>[] {
  const work = runWorkOn(state, repo);
  return (["start", "continue"] as const).map((act) =>
    h("button", {
      key: act,
      type: "button",
      "aria-describedby": describedBy,
      disabled: runRequest(state, repo, act) === null,
      on: { click: { type: "run", repo, act } },
    }, runLabel(act, work))
  );
}

type Running = Extract<Run, { state: "running" }>;

function runState(run: Run, limit: string): (View<Action> | null)[] {
  switch (run.state) {
    case "unknown":
      return [h("p", { class: "doubt" }, "Not known: this wasn't read yet.")];
    case "stopped":
      return [h("p", {}, "Stopped")];
    case "running":
      return [
        h(
          "p",
          {},
          `Running since ${run.since}, using ${run.memory} of ${limit}, ${
            processes(run.processes)
          }`,
        ),
        h(
          "p",
          { class: "join" },
          "Join it in any terminal: ",
          h("span", { class: "command" }, run.join),
        ),
        run.isolated ? null : h("p", { class: "doubt" }, NOT_ISOLATED),
      ];
    case "leftBehind":
      return [
        h(
          "p",
          { class: "failed" },
          `Ended, but ${processes(run.processes)} of it ${
            run.processes === 1 ? "is" : "are"
          } still there`,
        ),
      ];
    case "failed":
      return [
        h(
          "p",
          { class: "failed" },
          `Failed${run.at === null ? "" : ` ${run.at}`}: ${run.why}`,
        ),
        // What the session showed, as text: it is the session's, never markup.
        run.last.length === 0 ? null : h(
          "pre",
          { class: "last", "aria-label": "Its last lines" },
          run.last.join("\n"),
        ),
        run.continueFailed ? h("p", { class: "doubt" }, CONTINUE_FAILED) : null,
      ];
  }
}

function stopQuestion(name: string, run: Running): string {
  return `Stop ${name}? It ends ${
    processes(run.processes)
  } using ${run.memory}, and any work in progress.`;
}

/** A low disk is in the problem too, which says by how much. */
function diskLine({ mount, holds, free, size, low }: Disk): View<Action> {
  return h(
    "p",
    { key: `disk ${mount}`, class: low ? "failed" : "note" },
    `The disk ${mount} has ${free} free of ${size}; it holds ${holds}.`,
  );
}

function processes(count: number): string {
  return count === 1 ? "1 process" : `${count} processes`;
}

/**
 * The button that asks stays, with its focus, as the one that says no. So a second click
 * by mistake stops nothing.
 */
function stopButtons(
  state: State,
  repo: string,
  describedBy: string,
): View<Action>[] {
  const work = runWorkOn(state, repo);
  const { asking } = work;
  return [
    h("button", {
      key: "ask",
      type: "button",
      "aria-describedby": describedBy,
      disabled: isBusy(work),
      on: { click: { type: "askStop", repo, asking: !asking } },
    }, asking ? "Keep it running" : runLabel("stop", work)),
    ...(asking
      ? [h("button", {
        key: "stop",
        class: "stop",
        type: "button",
        "aria-describedby": describedBy,
        disabled: runRequest(state, repo, "stop") === null,
        on: { click: { type: "run", repo, act: "stop" } },
      }, `Stop ${repo}`)]
      : []),
  ];
}

/** An accepted act stays under way until the view shows it. */
function runLabel(act: RunAct, work: RunWork): string {
  const { label, busy } = RUN_ACTS[act];
  return isBusy(work) && work.attempt?.act === act ? busy : label;
}

const INSTALL = [
  "On an iPhone: send it the file, by AirDrop or mail, and open it; install it under " +
  "Settings, General, VPN & Device Management, then turn it on under Settings, General, " +
  "About, Certificate Trust Settings.",
  "On Android: Settings, Security, Encryption & credentials, Install a certificate, " +
  "CA certificate, and pick the file.",
];

/** Devices that may use the page over the network; they are paired from this computer. */
function devices(state: State, { devices }: Data): View<Action>[] {
  const here = state.door === "local";
  return !here && devices.length === 0 ? [] : [
    h(
      "section",
      { key: "devices", class: "devices", "aria-labelledby": "devices" },
      h("h2", { id: "devices" }, "Devices"),
      here ? pairing(state.pairing) : null,
      state.door === "lan"
        ? h(
          "p",
          { class: "note" },
          "Pair another device on the page on Ludwig's own computer.",
        )
        : null,
      devices.length === 0
        ? h("p", { class: "note" }, "No device is paired.")
        : h("ul", {}, devices.map((device) => deviceOf(state, device))),
    ),
  ];
}

function pairing(pairing: Pairing): View<Action>[] {
  const ask = (label: string) =>
    h("button", {
      key: "pair",
      type: "button",
      disabled: pairing.state === "asking",
      on: { click: { type: "pairDevice" } },
    }, pairing.state === "asking" ? "Asking…" : label);
  switch (pairing.state) {
    case "closed":
    case "asking":
      return [h("div", { class: "acts" }, ask("Pair a device"))];
    case "failed":
      return [
        h("p", { class: "error", role: "alert" }, pairing.error),
        h("div", { class: "acts" }, ask("Pair a device")),
      ];
    case "shown": {
      const { code, url, fingerprint, qr } = pairing.invite;
      return [
        h(
          "div",
          { class: "pairing", role: "group", "aria-label": "Pair a device" },
          qrOf(qr),
          h(
            "p",
            {},
            "On the device, scan this or open ",
            h("span", { class: "command" }, url),
          ),
          h(
            "p",
            {},
            "or open its pairing page and type ",
            h("code", { class: "code" }, code),
            ". The code works once, for 5 minutes.",
          ),
          h(
            "p",
            {},
            "First, once for each device, install ",
            h("a", { href: "/ca.crt" }, "Ludwig's certificate authority"),
            ". Check that the device shows this SHA-256 fingerprint: ",
            h("span", { class: "fingerprint" }, fingerprint),
          ),
          INSTALL.map((line) => h("p", { class: "note" }, line)),
        ),
        h(
          "div",
          { class: "acts" },
          ask("New code"),
          h("button", {
            key: "done",
            type: "button",
            on: { click: { type: "closePairing" } },
          }, "Done"),
        ),
      ];
    }
  }
}

/** The light margin around a QR code, in modules, that a reader needs. */
const QUIET = 4;

/** A QR code, one unit to a module: dark on light whatever the theme. */
function qrOf(rows: readonly string[]): View<Action> {
  const size = `${rows.length + 2 * QUIET}`;
  const dark = rows.flatMap((row, y) =>
    [...row].flatMap((module, x) =>
      module === "1"
        ? [h("rect", {
          x: `${x + QUIET}`,
          y: `${y + QUIET}`,
          width: "1",
          height: "1",
          fill: "#000",
        })]
        : []
    )
  );
  return h(
    "svg",
    {
      key: "qr",
      class: "qr",
      viewBox: `0 0 ${size} ${size}`,
      "aria-label": "QR code of the link below",
    },
    h("rect", { x: "0", y: "0", width: size, height: size, fill: "#fff" }),
    dark,
  );
}

function deviceOf(state: State, { id, name, pairedAt }: Device): View<Action> {
  const attempt = revokingOf(state, id);
  const nameId = `device-${id}`;
  return h(
    "li",
    { key: id },
    h(
      "p",
      { class: "byline" },
      h("span", { id: nameId, class: "session" }, name),
      " ",
      h("span", { class: "at" }, `paired ${pairedAt}`),
    ),
    h(
      "div",
      { class: "acts" },
      h("button", {
        type: "button",
        "aria-describedby": nameId,
        disabled: revokeRequest(state, id) === null,
        on: { click: { type: "revoke", device: id } },
      }, progressOr("Revoke", attempt)),
    ),
    failure({ attempt }),
  );
}

function later(state: State, { later }: Data): View<Action>[] {
  return later.length === 0 ? [] : [
    h(
      "section",
      { key: "later", class: "later", "aria-labelledby": "later" },
      h("h2", { id: "later" }, "Later"),
      h("ul", {}, later.map((item) => laterItem(state, item))),
    ),
  ];
}

function laterItem(state: State, item: Item): View<Action> {
  const work = workOn(state, item.id);
  return h(
    "li",
    { key: item.id, class: band(item.color) },
    h(
      "div",
      { class: "put-off" },
      h(
        "div",
        {},
        byline(sender(named(item.session), item.proven), item.at),
        content(state, item),
      ),
      actButton(item.id, ["takeBack", "Take back"], work),
    ),
    failure(work),
  );
}

/** What was typed for items that closed in these places. `shownIn` has their outcome. */
function unsent(
  state: State,
  places: readonly ClosedDraft["from"][],
  shownIn: string,
): View<Action>[] {
  return state.closed
    .filter(({ phase, from }) => phase === "unsent" && places.includes(from))
    .map((draft) => closedDraft(state, draft, shownIn));
}

/** What the operator typed stays as typed: it is shown so that it can be copied. */
function closedDraft(
  state: State,
  { item, text }: ClosedDraft,
  shownIn: string,
): View<Action> {
  return h(
    "article",
    { key: `closed-${item.id}`, class: "closed" },
    h(
      "p",
      { class: "error", role: "alert" },
      `This has closed, and your text may not have been recorded. The ${shownIn} shows what was recorded.`,
    ),
    content(state, item),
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
    progressOr(label, attempt?.act === act ? attempt : null),
  );
}

/** What a button says: how far its request is, or its label when there is none. */
function progressOr(label: string, attempt: Progress | null): string {
  return attempt === null || attempt.phase === "failed"
    ? label
    : PROGRESS[attempt.phase];
}

function failure(
  { attempt }: { readonly attempt: Progress | null },
): View<Action>[] {
  return attempt?.phase === "failed"
    ? [h("p", { class: "error", role: "alert" }, attempt.error)]
    : [];
}

function typed(change: Partial<Pick<Outgoing, "to" | "text">>): Action {
  return { type: "write", change };
}

const sendOnModEnter = onKey<Action>({ "Mod+Enter": { type: "sendOutgoing" } });

function draft({ currentTarget }: EventOn<"textarea", "input">): Action {
  return {
    type: "draft",
    item: Number(currentTarget.name),
    text: currentTarget.value,
  };
}

/** The box of a part is named `<item>:<part>`. */
function draftPart({ currentTarget }: EventOn<"textarea", "input">): Action {
  const [item, part] = currentTarget.name.split(":").map(Number);
  return {
    type: "draftPart",
    item: item ?? 0,
    part: part ?? 0,
    text: currentTarget.value,
  };
}

function submitOnModEnter(
  event: EventOn<"textarea", "keydown">,
): Action | null {
  const [item] = event.currentTarget.name.split(":").map(Number);
  return onKey<Action>({
    "Mod+Enter": { type: "act", item: item ?? 0, act: "submit" },
  })(event);
}

/** The box to amend an answer is named `<item>:<part>`. */
function answerIn(name: string): AnswerSubject {
  const [item, part] = name.split(":").map(Number);
  return { item: item ?? 0, part: part ?? 0 };
}

function amendTyped({ currentTarget }: EventOn<"textarea", "input">): Action {
  return {
    type: "amendText",
    answer: answerIn(currentTarget.name),
    text: currentTarget.value,
  };
}

function amendOnModEnter(
  event: EventOn<"textarea", "keydown">,
): Action | null {
  const answer = answerIn(event.currentTarget.name);
  return onKey<Action>({ "Mod+Enter": { type: "sendAmend", answer } })(event);
}

function replyOnModEnter(
  event: EventOn<"textarea", "keydown">,
): Action | null {
  const item = Number(event.currentTarget.name);
  return onKey<Action>({ "Mod+Enter": { type: "act", item, act: "reply" } })(
    event,
  );
}

/** What a session sent: its words, if any, and its files. */
function content(
  state: State,
  { text, files }: Pick<Item, "text" | "files">,
): View<Action>[] {
  return [
    ...(text === "" ? [] : [written(text)]),
    ...(files.length === 0 ? [] : [
      h(
        "div",
        { class: "files" },
        files.map((file) => fileOf(state, file)),
      ),
    ]),
  ];
}

/** A picture in a link to it; a text file opens to show it here. */
function fileOf(state: State, file: FileLink): View<Action> {
  const { name, url, kind } = file;
  if (kind === "picture") {
    return h(
      "p",
      { key: url },
      h(
        "a",
        { href: url, target: "_blank" },
        h("img", { loading: "lazy", src: url, alt: name }),
        name,
      ),
    );
  }
  const { open, content } = shownFile(state, url);
  return h(
    "details",
    {
      key: url,
      class: "file",
      open,
      on: {
        toggle: ({ currentTarget }) => ({
          type: "showFile",
          url,
          open: currentTarget.open,
        }),
      },
    },
    h("summary", {}, name),
    open ? [...fileContent(name, content), fileLink(url)] : null,
  );
}

function fileContent(name: string, content: FileContent): View<Action>[] {
  switch (content.state) {
    case "loading":
      return [h("p", { class: "empty" }, "Loading…")];
    case "failed":
      return [h("p", { class: "error" }, content.error)];
    case "loaded":
      return loadedFile(name, content);
  }
}

/** How much of a file shows here: more would stall the page. */
export const SHOWN_BYTES = 256 * 1024;

/**
 * Made once for each file that arrived, which stays as it is in the state: a file is up
 * to 8 MiB, and the page is drawn on every key typed.
 */
const loadedFiles = new WeakMap<LoadedFile, View<Action>[]>();

type LoadedFile = Extract<FileContent, { state: "loaded" }>;

function loadedFile(name: string, content: LoadedFile): View<Action>[] {
  const made = loadedFiles.get(content);
  if (made !== undefined) return made;
  const views = fileText(name, content.text);
  loadedFiles.set(content, views);
  return views;
}

/** Markdown rendered, other text as it is; past `SHOWN_BYTES`, its start as text. */
function fileText(name: string, text: string): View<Action>[] {
  const start = startOf(text, SHOWN_BYTES);
  if (start !== null) {
    return [
      h("pre", { class: "file-text" }, start),
      h(
        "p",
        { class: "empty" },
        "The file goes on: only its first 256 KiB show here, as plain text.",
      ),
    ];
  }
  return [
    isMarkdown(name)
      ? h("div", { class: "text markdown" }, markdown(text))
      : h("pre", { class: "file-text" }, text),
  ];
}

/** The text in the first `bytes` of its UTF-8, whole characters; null if it all fits. */
export function startOf(text: string, bytes: number): string | null {
  // A UTF-16 unit is at most three bytes of UTF-8.
  if (text.length <= bytes / 3) return null;
  const utf8 = new TextEncoder().encode(text);
  if (utf8.length <= bytes) return null;
  let cut = bytes;
  // Not inside a character: a continuation byte is 10xxxxxx.
  while (cut > 0 && (utf8[cut]! & 0xc0) === 0x80) cut--;
  return new TextDecoder().decode(utf8.subarray(0, cut));
}

function isMarkdown(name: string): boolean {
  return /\.(md|markdown)$/i.test(name);
}

function fileLink(url: string): View<Action> {
  return h(
    "p",
    {},
    h("a", { href: url, target: "_blank" }, "Open it in a new tab"),
  );
}

function sessions({ unfolded }: State, { sessions }: Data): View<Action> {
  const listed = sessions.filter(mayRun);
  const folded = sessions.filter((session) => !mayRun(session));
  const allEnded = folded.every(({ activity }) => activity.state === "ended");
  return h(
    "section",
    { key: "sessions", class: "sessions", "aria-labelledby": "sessions" },
    h("h2", { id: "sessions" }, "Sessions"),
    listed.length === 0
      ? h(
        "p",
        { class: "empty" },
        allEnded ? "No session runs." : "Not known which sessions run.",
      )
      : h("ul", {}, listed.map(session)),
    folded.length === 0 ? null : h(
      "details",
      {
        open: unfolded,
        on: {
          toggle: ({ currentTarget }) => ({
            type: "unfolded",
            open: currentTarget.open,
          }),
        },
      },
      h(
        "summary",
        {},
        `${allEnded ? "Ended" : "Not known to run"}: ${folded.length}`,
      ),
      h("ul", {}, folded.map(session)),
    ),
  );
}

/** It runs, or did when that was last known. */
function mayRun({ activity }: Session): boolean {
  return activity.state === "unknown"
    ? activity.ran
    : activity.state !== "ended";
}

function session(
  { id, name, color, dir, lastSeen, status, waiting, activity }: Session,
): View<Action> {
  return h(
    "li",
    { key: id, class: band(color) },
    byline(named(name), lastSeen ?? "Never wrote to Ludwig"),
    doing(activity),
    status === null
      ? h("p", { class: "empty" }, "No status yet")
      : h("p", { class: "text" }, status),
    h("p", { class: "dir" }, dir),
    waiting === 0
      ? null
      : h("p", { class: "count" }, `Waiting for you: ${waiting}`),
  );
}

function doing(activity: Activity): View<Action> {
  switch (activity.state) {
    case "working":
      return h("p", {}, "Working");
    case "waiting":
      return h(
        "p",
        { class: "stuck" },
        "Stuck until you go to its terminal",
        activity.for === null ? null : `: ${activity.for}`,
      );
    case "idle":
      return h("p", {}, "Idle");
    case "ended":
      return h("p", {}, "Ended");
    case "unknown":
      return h(
        "p",
        { class: "doubt" },
        activity.ran
          ? "It ran at the last look. Not known what it does now"
          : "Not known whether it runs",
      );
  }
}

function messages(state: State, { messages }: Data): View<Action> {
  return h(
    "section",
    { key: "messages", class: "messages", "aria-labelledby": "messages" },
    h("h2", { id: "messages" }, "Messages"),
    unsent(state, ["messages"], "message"),
    messages.length === 0
      ? h("p", { class: "empty" }, "No messages yet.")
      : h("ul", {}, messages.map((m) => message(state, m))),
  );
}

function message(state: State, message: Message): View<Action> {
  const { id, from, ludwig, color, proven, to, at, taken, open, reply } =
    message;
  const work = workOn(state, id);
  const by = ludwig ? "Ludwig" : party(from);
  return h(
    "li",
    { key: id, class: band(color) },
    h(
      "div",
      { class: "sent" },
      byline([...sender(named(by), proven), ` to ${party(to)}`], at),
      taken
        ? h("p", { class: "taken" }, `Taken by ${party(to)}`)
        : h("p", { class: "untaken" }, "Not taken yet"),
    ),
    h("div", { id: `item-${id}`, class: "content" }, content(state, message)),
    reply && messageReply(reply),
    open
      ? answerBox(id, "Answer it yourself (optional)", [ANSWER], work)
      : null,
  );
}

function messageReply(
  { from, proven, at, text }: MessageReply,
): View<Action> {
  return h(
    "div",
    { class: "quote" },
    byline(sender(party(from), proven), at),
    written(text),
  );
}

/** Null is the operator. "repo" tells a repo that is called "You" apart. */
function party(name: string | null): string {
  return name === null ? "You" : `repo ${name}`;
}

function history(state: State, { history }: Data): View<Action> {
  return h(
    "section",
    { key: "history", class: "history", "aria-labelledby": "history" },
    h("h2", { id: "history" }, "History"),
    history.length === 0
      ? h("p", { class: "empty" }, "Nothing has happened yet.")
      : h("ul", {}, history.map((entry) => historyEntry(state, entry))),
  );
}

function historyEntry(state: State, entry: HistoryEntry): View<Action> {
  return h(
    "li",
    { key: entry.id, class: band(entry.color) },
    byline(named(entry.session), entry.at),
    content(state, entry),
    outcome(state, entry),
  );
}

/** What the operator answered, by part; a document's reply, or that it was read. */
function outcome(
  state: State,
  { id, kind, reply, inParts, parts }: HistoryEntry,
): View<Action> | null {
  if (inParts) {
    return h(
      "ol",
      { class: "parts" },
      parts.map((part) =>
        h(
          "li",
          { key: part.part, class: "part answered" },
          h("div", { class: "asks" }, written(part.text ?? "")),
          yourAnswer(state, id, part, "You:"),
        )
      ),
    );
  }
  const [one] = parts;
  if (one !== undefined && one.answer !== null) {
    return yourAnswer(state, id, one, "You:");
  }
  if (reply !== null) {
    return h(
      "div",
      { class: "quote" },
      h("p", { class: "reply-label" }, "You:"),
      written(reply),
    );
  }
  return kind === "document" ? h("p", { class: "quote" }, "Read") : null;
}

/**
 * A band in the repo's color beside what is the repo's, as a class: the palette's shades are
 * the style sheet's, for each theme. Without a color, a neutral one.
 */
function band(color: Color | null): string {
  return `band color-${color ?? "none"}`;
}

/** A repo's name, in the color of the band it is in. */
function named(name: string): View<Action> {
  return h("span", { class: "named" }, name);
}

/** Who something is from, and whether that is only what they say themselves. */
function sender(name: View<Action>, proven: boolean): View<Action>[] {
  return [
    name,
    ...(proven ? [] : [h("span", { class: "claimed" }, " (not verified)")]),
  ];
}

function byline(
  who: View<Action> | readonly View<Action>[],
  at: string,
): View<Action> {
  return h(
    "p",
    { class: "byline" },
    h("span", { class: "session" }, who),
    " ",
    h("span", { class: "at" }, at),
  );
}

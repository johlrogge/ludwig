import assert from "node:assert/strict";
import type {
  Activity,
  Deck,
  GoalNode,
  RepoNow,
  RestartShown,
  RunLine,
  Waits,
} from "../src/api.ts";
import { start } from "../src/app.ts";
import { page, SHOWN_BYTES, startOf } from "../src/page.ts";
import type { View } from "../src/view.ts";
import { renderer } from "../src/reconcile.ts";
import { type Action, type Effect, update } from "../src/state.ts";
import { FakeDocument, FakeElement } from "./dom.ts";
import {
  after,
  init,
  onePart,
  part,
  question,
  running,
  sample,
  withDeck,
  withItems,
  withRuns,
  withStage,
} from "./sample.ts";

/** The whole page in memory; every action is drawn at once. */
function open(...actions: Action[]) {
  const doc = new FakeDocument();
  const root = doc.createElement("main");
  const effects: Effect[] = [];
  const shown = { title: "" };
  const dispatch = start({ init, update, view: page }, {
    mount: (dispatch) => {
      const render = renderer<Action>(root, doc, dispatch);
      return ({ title, body }) => {
        shown.title = title;
        render(body);
      };
    },
    run: (effect) => effects.push(effect),
    schedule: (draw) => draw(),
  });
  actions.forEach(dispatch);
  return { doc, root, effects, shown, dispatch };
}

const arrived = (view = sample): Action => ({ type: "view", view });
/** Unfolds the issues of these repos that aren't being worked on. */
const unfold = (...repos: string[]): Action[] =>
  repos.map((repo) => ({ type: "issuesUnfolded", repo, open: true }));
/** The sample's repos with issues, all unfolded. */
const UNFOLDED = unfold("ludwig", "utsikt", "beacon");
const showVision: Action = { type: "showFile", url: "/files/3/0", open: true };

/** What an open file shows, from the views of the page, as they are. */
function fileViewsIn(views: readonly View<Action>[]): View<Action>[] {
  return views.flatMap((view) => {
    if (typeof view === "string") return [];
    if (view.tag === "details" && view.attrs.class === "file") {
      return view.children.filter((child) =>
        typeof child !== "string" && child.tag !== "summary"
      ).slice(0, 1);
    }
    return fileViewsIn(view.children);
  });
}
const texts = (nodes: FakeElement[]) => nodes.map((node) => node.text);

/** The paragraphs and the headlines that open cards, in document order. */
const linesIn = (node: FakeElement): FakeElement[] =>
  node.children.flatMap((child) =>
    child instanceof FakeElement
      ? [
        ...(["p", "summary"].includes(child.tag) ? [child] : []),
        ...linesIn(child),
      ]
      : []
  );

const button = (node: FakeElement, label: string) => {
  const found = node.all("button").find(({ text }) => text === label);
  assert.ok(found, `no button "${label}" in: ${node.text}`);
  return found;
};
const runButton = (card: FakeElement) =>
  card.all("button").find((b) => b.text === "Run")!;
const refuseButton = (card: FakeElement) =>
  card.all("button").find((b) => b.text === "Refuse")!;
const isDisabled = (node: FakeElement) =>
  node.getAttribute("disabled") !== null;

Deno.test("the sample view is shown in full, what waits first", () => {
  const { root, shown } = open(arrived());
  assert.equal(shown.title, "(5) Ludwig");
  assert.deepEqual(texts(root.all("h2")), [
    "Overview",
    "Waiting for you",
    "Write to a repo",
    "Repos",
    "Devices",
    "Later",
    "Sessions",
    "Messages",
    "History",
  ]);
  assert.deepEqual(root.all("article").map((item) => texts(linesIn(item))), [
    ["ludwig 21 Dec 12:03", "Is this the right vision?", "VISION.md"],
    ["ludwig 21 Dec 12:05", "shots/dark.png"],
    [
      "ludwig 21 Dec 12:09",
      "Vision questions",
      "Who is it for?",
      "You, 21 Dec 12:10:",
      "Joakim, on his phone too",
      "Which port?",
    ],
  ]);
  const cards = section(root, "overview").all("li");
  const outside = root.all("li").filter((li) => !cards.includes(li));
  assert.deepEqual(outside.map((li) => texts(linesIn(li))), [
    ["Who is it for?", "You, 21 Dec 12:10:", "Joakim, on his phone too"],
    ["Which port?"],
    [
      "ludwig /projects/ludwig",
      "Running since 21 Dec 12:01, using 1.2 GB of 8 GB, 14 processes",
      "Join it in any terminal: ludwig join ludwig",
      "Takes 62 GB: checkout 4 GB (builds 2 GB), 3 worktrees 58 GB, home 0 MB; measured 21 Dec 12:03",
    ],
    [
      "utsikt /projects/utsikt",
      "Stopped",
      "Takes 0 MB: checkout 0 MB, home 0 MB; measured 21 Dec 12:03",
      "This is the last that was known: the latest look at it failed.",
    ],
    [
      "mdma /projects/mdma",
      "Failed 21 Dec 12:10: it used more memory than its limit",
      "Takes at least 88 GB: checkout 85 GB (builds 80 GB), home 3 GB; measured 21 Dec 12:03",
    ],
    [
      "beacon /projects/beacon",
      "Not known: this wasn't read yet.",
      "Takes 0 MB: checkout 0 MB, home 0 MB; measured 21 Dec 12:03",
    ],
    [
      "kiosk /projects/kiosk",
      "Ended, but 2 processes of it are still there",
      "Takes 0 MB: checkout 0 MB, home 0 MB; measured 21 Dec 12:03",
    ],
    [
      "old /projects/old",
      "Running since 21 Dec 12:01, using 320 MB of 4 GB, 5 processes",
      "Join it in any terminal: ludwig join old",
      "Not isolated: it can reach your files, your keys and this page. To isolate it, stop it and start it again.",
      "Not on the list of repos any more, so it can't be started.",
    ],
    ["Phone paired 21 Dec 12:12"],
    ["mdma (not verified) 21 Dec 12:04", "Which port?"],
    [
      "ludwig 21 Dec 12:12",
      "Working",
      "Building the page",
      "/home/nannette/projects/ludwig",
      "Waiting for you: 3",
    ],
    [
      "mdma 21 Dec 12:09",
      "Stuck until you go to its terminal: permission prompt",
      "No status yet",
      "/home/nannette/projects/mdma",
    ],
    [
      "kiosk Never wrote to Ludwig",
      "It ran at the last look. Not known what it does now",
      "No status yet",
      "/projects/kiosk",
    ],
    [
      "utsikt Never wrote to Ludwig",
      "Idle",
      "No status yet",
      "/projects/utsikt",
    ],
    ["ludwig 21 Dec 12:00", "Ended", "No status yet", "/projects/ludwig"],
    [
      "You to repo ludwig 21 Dec 12:12",
      "Not taken yet",
      'Amended answer to 12 part 1 ("Before the release"):',
      "0.3.0",
      "It was:",
      "0.2.0",
      "If you acted on the earlier answer, say in your reply what you did about it.",
    ],
    [
      "You to repo beacon 21 Dec 12:12",
      "Not taken yet",
      "work on #2 (Read the sensors)",
    ],
    [
      "You to repo utsikt 21 Dec 12:10",
      "Not taken yet",
      "Start with the README",
    ],
    [
      "repo mdma (not verified) to repo ludwig 21 Dec 12:09",
      "Taken by repo ludwig",
      "Which version runs?",
      "repo ludwig 21 Dec 12:11",
      "0.1.0",
    ],
    [
      "repo ludwig to repo mdma 21 Dec 12:08",
      "Taken by repo mdma",
      "Can you use this view?",
      "view.ts",
    ],
    [
      "ludwig 21 Dec 12:12",
      "Before the release",
      "Which version?",
      "You:",
      "0.3.0",
      "amended 21 Dec 12:12 · told in message 13",
      "earlier",
      "21 Dec 12:12",
      "0.2.0",
      "Notes?",
      "You:",
      "None",
    ],
    [
      "Which version?",
      "You:",
      "0.3.0",
      "amended 21 Dec 12:12 · told in message 13",
      "earlier",
      "21 Dec 12:12",
      "0.2.0",
    ],
    ["Notes?", "You:", "None"],
    ["mdma 21 Dec 12:07", "The release notes", "NOTES.md", "Read"],
    ["ludwig 21 Dec 12:06", "Merge the page branch?", "You:", "Yes"],
    ["ludwig 21 Dec 12:02", "Building the page"],
  ]);
});

Deno.test("a question can be answered, a document read or replied to", () => {
  const { root } = open(arrived());
  assert.deepEqual(
    root.all("article").map((item) => texts(item.all("button"))),
    [
      ["Yes", "Not yet", "Send answer", "Later"],
      ["Mark as read", "Send reply", "Later"],
      ["Amend", "5839", "8080", "Submit", "Save", "Later"],
    ],
  );
});

Deno.test("an answer the question offers is a button that answers with its text", () => {
  const options = ["<b>No</b>", "Yes, but\tlater"];
  const { root, effects, dispatch } = open(
    arrived(
      withItems([{ ...question(3), parts: [onePart(options)] }, question(4)]),
    ),
  );
  const [offering, plain] = root.all("article");
  assert.deepEqual(texts(offering!.all("button")).slice(0, 2), options);
  assert.deepEqual(root.all("b"), []);
  assert.deepEqual(texts(plain!.all("button")), ["Send answer", "Later"]);

  const [box] = root.all("textarea");
  box!.type("half an ans");
  button(offering!, "<b>No</b>").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/replies", body: { item: 3, text: "<b>No</b>" } },
  });
  assert.equal(button(offering!, "Sending…").getAttribute("class"), "reply");
  assert.ok(offering!.all("button").every(isDisabled));
  const sends = effects.length;
  button(offering!, "Yes, but\tlater").fire("click");
  assert.equal(effects.length, sends, "one answer at a time");

  dispatch({ type: "failed", item: 3, error: "Disk full" });
  assert.equal(box!.value, "half an ans", "what he had typed is back");
  assert.ok(!isDisabled(button(offering!, "Yes, but\tlater")));
});

/** A question in three parts, of which the second is answered and the third offers two. */
const inThree = {
  ...question(3),
  inParts: true,
  parts: [
    part(1),
    part(2, { answer: "**Me**", answeredAt: "21 Dec 12:05" }),
    part(3, { options: ["Yes", "No"], draft: "Maybe" }),
  ],
};

Deno.test("a question in parts has a box for each open part and one submit", () => {
  const { root, effects, dispatch } = open(arrived(withItems([inThree])));
  const [article] = root.all("article");
  assert.deepEqual(texts(article!.all("label")), [
    "Your answer to part 1",
    "Your answer to part 3",
  ]);
  assert.deepEqual(texts(article!.all("strong")), ["Me"]);
  const [first, third] = article!.all("textarea");
  assert.equal(third!.value, "Maybe", "the saved draft is in its box");
  assert.deepEqual(texts(article!.all("button")), [
    "Yes",
    "No",
    "Submit",
    "Save",
    "Later",
  ]);

  button(article!, "No").fire("click");
  assert.equal(third!.value, "No", "an option fills its part's box");
  assert.equal(effects.length, 1, "and sends nothing");
  first!.type("  ");
  button(article!, "Submit").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: {
      path: "/answers",
      body: { item: 3, parts: [{ part: 3, text: "No" }] },
    },
  });
  assert.ok(article!.all("button").every(isDisabled));
  dispatch({ type: "failed", item: 3, error: "Disk full" });
  assert.ok(article!.text.includes("Disk full"));
  assert.equal(third!.value, "No");

  third!.type("");
  first!.type("Joakim");
  button(article!, "Submit").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: {
      path: "/answers",
      body: { item: 3, parts: [{ part: 1, text: "Joakim" }] },
    },
  });
  dispatch({ type: "sent", item: 3 });
  const [one, two, three] = inThree.parts;
  const firstAnswered = { ...one!, answer: "Joakim", answeredAt: "12:06" };
  dispatch(
    arrived(withItems([{ ...inThree, parts: [firstAnswered, two!, three!] }])),
  );
  const after = root.all("article")[0]!;
  assert.deepEqual(texts(after.all("label")), ["Your answer to part 3"]);
  assert.equal(
    after.all("textarea")[0]!.value,
    "",
    "what was typed stays, even where the draft was taken out",
  );
});

Deno.test("save keeps every box of a question in parts on the daemon", () => {
  const { root, effects, dispatch } = open(arrived(withItems([inThree])));
  const article = root.all("article")[0]!;
  assert.ok(isDisabled(button(article, "Save")), "the draft is kept already");
  assert.ok(article.text.includes("Saved."));
  const [first] = article.all("textarea");
  first!.type("Joakim");
  assert.ok(article.text.includes("Not saved."));
  button(article, "Save").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: {
      path: "/drafts",
      body: {
        item: 3,
        parts: [{ part: 1, text: "Joakim" }],
      },
    },
  });
  dispatch({ type: "sent", item: 3 });
  const [one, two, three] = inThree.parts;
  const kept = { ...one!, draft: "Joakim" };
  dispatch(arrived(withItems([{ ...inThree, parts: [kept, two!, three!] }])));
  assert.ok(isDisabled(button(article, "Save")));
  assert.ok(article.text.includes("Saved."));

  first!.type("");
  button(article, "Save").fire("click");
  dispatch({ type: "failed", item: 3, error: "cannot keep the drafts" });
  assert.ok(article.text.includes("cannot keep the drafts"));
  assert.ok(article.text.includes("Not saved."));
  assert.ok(!isDisabled(button(article, "Save")), "it can be tried again");
});

Deno.test("a picture is shown in its link, which opens in a new tab", () => {
  const { root } = open(arrived());
  assert.deepEqual(
    root.all("a").map((a) => [
      a.text,
      a.getAttribute("href"),
      a.getAttribute("target"),
      a.all("img").map((img) => [
        img.getAttribute("src"),
        img.getAttribute("alt"),
      ]),
    ]),
    [
      ["question 3", "#item-3", null, []],
      ["document 5", "#item-5", null, []],
      ["question 11", "#item-11", null, []],
      ["question 3", "#item-3", null, []],
      ["document 5", "#item-5", null, []],
      ["question 11", "#item-11", null, []],
      ["shots/dark.png", "/files/5/0", "_blank", [
        ["/files/5/0", "shots/dark.png"],
      ]],
      ["told in message 13", "#item-13", null, []],
    ],
  );
});

Deno.test("a text file opens to show it, markdown rendered, loaded once", () => {
  const { root, effects, dispatch } = open(arrived());
  const item = () => root.all("article")[0]!;
  const fold = () => item().all("details")[0]!;
  assert.deepEqual(texts(item().all("summary")), ["VISION.md"]);
  assert.equal(item().all("a").length, 0);

  fold().fire("toggle", { currentTarget: { open: true } });
  assert.deepEqual(effects.slice(-1), [{ type: "load", url: "/files/3/0" }]);
  assert.match(fold().text, /Loading…/);
  dispatch({
    type: "fileLoaded",
    url: "/files/3/0",
    content: {
      state: "loaded",
      text: "# Vision\n\n<script>x</script>\n\n*yes*",
    },
  });
  assert.deepEqual(texts(fold().all("h3")), ["Vision"]);
  assert.deepEqual(texts(fold().all("em")), ["yes"]);
  assert.deepEqual(fold().all("script"), []);
  const [link] = fold().all("a");
  assert.deepEqual(
    [link!.text, link!.getAttribute("href"), link!.getAttribute("target")],
    ["Open it in a new tab", "/files/3/0", "_blank"],
  );

  // Closed and opened again, and across views, it isn't loaded again.
  const count = effects.length;
  fold().fire("toggle", { currentTarget: { open: false } });
  assert.equal(fold().all("h3").length, 0);
  fold().fire("toggle", { currentTarget: { open: true } });
  dispatch(arrived());
  assert.deepEqual(texts(fold().all("h3")), ["Vision"]);
  assert.equal(effects.length, count);
});

Deno.test("an opened file is rendered once, not on every key typed", () => {
  const states = [arrived(), showVision, {
    type: "fileLoaded",
    url: "/files/3/0",
    content: { state: "loaded", text: "# Vision\n\n*yes*" },
  }, { type: "draft", item: 3, text: "typing" }] satisfies Action[];
  const state = states.reduce((s, a) => update(s, a).state, init.state);
  const before = fileViewsIn(page(state).body);
  const typed = update(state, { type: "draft", item: 3, text: "typing on" });
  const after = fileViewsIn(page(typed.state).body);
  assert.equal(before.length, 1);
  assert.equal(after[0], before[0]);
});

Deno.test("a file past 256 KiB shows its start as plain text, cut, with a note", () => {
  const { root, dispatch } = open(arrived(), showVision);
  const fold = () => root.all("article")[0]!.all("details")[0]!;
  // Three bytes each in UTF-8, so the cut falls inside one and backs off to its start.
  const text = "# Heading\n" + "€".repeat(SHOWN_BYTES / 3 + 10);
  dispatch({
    type: "fileLoaded",
    url: "/files/3/0",
    content: { state: "loaded", text },
  });
  assert.deepEqual(fold().all("h3"), []);
  const [pre] = fold().all("pre");
  const shown = new TextEncoder().encode(pre!.text).length;
  assert.ok(text.startsWith(pre!.text));
  assert.ok(shown <= SHOWN_BYTES && shown > SHOWN_BYTES - 3, `${shown}`);
  assert.match(fold().text, /only its first 256 KiB show here/);
  assert.deepEqual(texts(fold().all("a")), ["Open it in a new tab"]);
});

Deno.test("a file of exactly 256 KiB shows whole", () => {
  assert.equal(startOf("a".repeat(SHOWN_BYTES), SHOWN_BYTES), null);
  assert.equal(
    startOf("a".repeat(SHOWN_BYTES + 1), SHOWN_BYTES)?.length,
    SHOWN_BYTES,
  );
});

Deno.test("a text file that isn't markdown is shown as it is", () => {
  const { root, dispatch } = open(arrived());
  const fold = section(root, "messages").all("details")[0]!;
  assert.equal(fold.all("summary")[0]!.text, "view.ts");
  fold.fire("toggle", { currentTarget: { open: true } });
  const text = "# not a heading\n<b>x</b>";
  dispatch({
    type: "fileLoaded",
    url: "/files/7/0",
    content: { state: "loaded", text },
  });
  assert.deepEqual(texts(fold.all("pre")), [text]);
  assert.deepEqual([fold.all("h3"), fold.all("b")], [[], []]);
});

Deno.test("a file that can't be loaded says why, and is tried again when opened", () => {
  const { root, effects, dispatch } = open(arrived());
  const fold = () => root.all("article")[0]!.all("details")[0]!;
  fold().fire("toggle", { currentTarget: { open: true } });
  dispatch({
    type: "fileLoaded",
    url: "/files/3/0",
    content: { state: "failed", error: "The file can't be shown: gone" },
  });
  assert.match(fold().text, /The file can't be shown: gone/);
  fold().fire("toggle", { currentTarget: { open: false } });
  fold().fire("toggle", { currentTarget: { open: true } });
  assert.deepEqual(effects.slice(-2), [
    { type: "load", url: "/files/3/0" },
    { type: "load", url: "/files/3/0" },
  ]);
  assert.match(fold().text, /Loading…/);
});

Deno.test("the boxes are labelled", () => {
  const { root } = open(arrived());
  const labels = root.all("label");
  assert.deepEqual(texts(labels), [
    "Your answer",
    "Your reply",
    "Your answer to part 2",
    "Repo",
    "Message",
    "Answer it yourself (optional)",
  ]);
  const boxes = [...root.all("input"), ...root.all("textarea")];
  assert.deepEqual(
    labels.map((label) => label.getAttribute("for")).sort(),
    boxes.map((box) => box.getAttribute("id")).sort(),
  );
});

Deno.test("without items the page says that nothing is waiting", () => {
  const { root, shown } = open(arrived(withItems([])));
  assert.equal(shown.title, "Ludwig");
  assert.match(root.text, /Nothing is waiting for you/);
});

Deno.test("a lost connection shows, and nothing claims to be current", () => {
  const { root, shown, dispatch } = open(
    arrived(withItems([])),
    { type: "disconnected", retrying: true },
  );
  assert.equal(shown.title, "Not connected: Ludwig");
  assert.match(root.text, /Not connected to the daemon/);
  assert.doesNotMatch(root.text, /Nothing is waiting/);
  dispatch(arrived());
  assert.equal(shown.title, "(5) Ludwig");
  assert.doesNotMatch(root.text, /Not connected/);
});

Deno.test("a repo called You doesn't look like the operator", () => {
  const bylines = (party: string | null) => {
    const reply = { from: party, at: "12:01", text: "Yes", proven: true };
    const sent = sample.messages.slice(1, 2).map((message) => ({
      ...message,
      from: party,
      at: "12:00",
      reply,
    }));
    const { root } = open(
      arrived({ ...withItems([]), sessions: [], messages: sent }),
    );
    const shown = texts(root.all("p"));
    return shown.filter((text) => /12:0[01]$/.test(text));
  };
  assert.deepEqual(bylines(null), ["You to repo beacon 12:00", "You 12:01"]);
  assert.deepEqual(bylines("You"), [
    "repo You to repo beacon 12:00",
    "repo You 12:01",
  ]);
});

Deno.test("who it is from is marked where nothing proves it, and only there", () => {
  const marks = (proven: boolean) => {
    const item = (id: number) => ({ ...question(id), proven });
    const [message] = sample.messages.filter(({ reply }) => reply);
    assert.ok(message?.reply);
    const reply = { ...message.reply, proven };
    const { root } = open(arrived({
      ...withItems([item(1)], [item(2)]),
      messages: [{ ...message, proven, reply }],
    }));
    return root.text.split("(not verified)").length - 1;
  };
  assert.equal(marks(true), 0);
  assert.equal(marks(false), 4);
});

Deno.test("each entry has a band in its repo's color, and its name too, by class only", () => {
  const { root } = open(arrived(sample));
  const classes = (node: FakeElement) =>
    (node.getAttribute("class") ?? "").split(" ");
  const every = (node: FakeElement): FakeElement[] => [
    node,
    ...node.children.flatMap((c) => c instanceof FakeElement ? every(c) : []),
  ];
  /** Each banded entry of a section, as its color and the names in it. */
  const entries = (section: string) => {
    const found = every(root).find((n) => classes(n).includes(section));
    assert.ok(found, section);
    return every(found).filter((n) => classes(n).includes("band")).map((n) => [
      classes(n).find((c) => c.startsWith("color-")),
      every(n).filter((m) => classes(m).includes("named")).map((m) => m.text),
    ]);
  };
  const color = (c: string | null) => `color-${c ?? "none"}`;

  assert.deepEqual(
    entries("decks"),
    sample.decks.map(({ repo, color: c }) => [color(c), [repo]]),
  );
  assert.deepEqual(entries("waiting"), [
    ...sample.runs.map(({ repo, color: c }) => [color(c), [repo]]),
    ...sample.pushes.map(({ repo, color: c }) => [color(c), [repo]]),
    ...sample.waiting.map(({ session, color: c }) => [color(c), [session]]),
  ]);
  assert.deepEqual(
    entries("later"),
    sample.later.map(({ session, color: c }) => [color(c), [session]]),
  );
  assert.deepEqual(
    entries("history"),
    sample.history.map(({ session, color: c }) => [color(c), [session]]),
  );
  const runs = sample.sessions.filter(({ activity }) =>
    activity.state === "unknown" ? activity.ran : activity.state !== "ended"
  );
  const folded = sample.sessions.filter((s) => !runs.includes(s));
  assert.deepEqual(
    entries("sessions"),
    [...runs, ...folded].map(({ name, color: c }) => [color(c), [name]]),
  );
  assert.deepEqual(
    entries("messages"),
    sample.messages.map(({ from, color: c }) => [
      color(c),
      [from === null ? "You" : `repo ${from}`],
    ]),
  );
  assert.ok(sample.messages.some(({ color }) => color === null));
  assert.ok(every(root).length > 100);
  const styled = every(root).filter((n) => n.getAttribute("style") !== null);
  assert.deepEqual(styled, [], "no CSS comes with the view");
});

Deno.test("a repo off the list, or the operator, has the neutral band", () => {
  const { root } = open(arrived({
    ...withItems([{ ...question(1), color: null }]),
    decks: [{ ...sample.decks[0]!, color: null }],
  }));
  for (const tag of ["article", "section"]) {
    const node = root.all(tag).find((n) =>
      (n.getAttribute("class") ?? "").includes("band")
    );
    assert.ok(node, tag);
    assert.ok(
      node.getAttribute("class")!.split(" ").includes("color-none"),
      tag,
    );
  }
});

/** The sample with sessions that do this, called "0", "1" and so on. */
const doing = (...activities: Activity[]): Action =>
  arrived({
    ...sample,
    sessions: activities.map((activity, i) => ({
      ...sample.sessions[0]!,
      id: String(i),
      activity,
    })),
  });

const ENDED: Activity = { state: "ended" };
const RAN: Activity = { state: "unknown", ran: true };
const NOT_SEEN: Activity = { state: "unknown", ran: false };
const STUCK: Activity = { state: "waiting", for: null };

Deno.test("what isn't told of a session isn't made up", () => {
  const { root } = open(doing(STUCK, RAN));
  assert.deepEqual(
    root.all("section").find((s) => s.getAttribute("class") === "sessions")!
      .all("li").map((li) => li.all("p")[1]!.text),
    [
      "Stuck until you go to its terminal",
      "It ran at the last look. Not known what it does now",
    ],
  );
  assert.deepEqual(section(root, "sessions").all("details"), []);
});

Deno.test("a session that is stuck doesn't count as an item in the title", () => {
  const { shown } = open(doing(STUCK, STUCK, STUCK));
  assert.equal(shown.title, "(5) Ludwig");
});

Deno.test("ended sessions are folded away until the user opens them", () => {
  const { doc, root, dispatch } = open(doing(ENDED));
  assert.match(root.text, /No session runs\./);
  const [fold] = section(root, "sessions").all("details");
  assert.equal(fold!.getAttribute("open"), null);
  const summary = fold!.all("summary")[0]!;
  assert.equal(summary.text, "Ended: 1");

  // What the browser does when the user opens it.
  fold!.setAttribute("open", "");
  fold!.fire("toggle", { currentTarget: { open: true } });
  doc.activeElement = summary;
  dispatch(doing({ state: "working" }, ENDED, ENDED));
  assert.equal(summary.text, "Ended: 2");
  assert.equal(section(root, "sessions").all("details")[0], fold);
  assert.equal(fold!.getAttribute("open"), "");
  assert.equal(doc.activeElement, summary);
  assert.equal(fold!.all("li").length, 2);

  // A look that failed, and the next one that didn't.
  dispatch(doing(RAN, NOT_SEEN, NOT_SEEN));
  assert.equal(summary.text, "Not known to run: 2");
  assert.equal(section(root, "sessions").all("details")[0], fold);
  assert.equal(fold!.getAttribute("open"), "");
  assert.equal(doc.activeElement, summary);
  dispatch(doing({ state: "working" }, ENDED, ENDED));
  assert.equal(summary.text, "Ended: 2");
  assert.equal(doc.activeElement, summary);

  // It stays open even if there was nothing to fold for a while.
  dispatch(doing({ state: "working" }));
  assert.deepEqual(section(root, "sessions").all("details"), []);
  dispatch(doing(ENDED));
  const [again] = section(root, "sessions").all("details");
  assert.equal(again!.getAttribute("open"), "");
  again!.fire("toggle", { currentTarget: { open: false } });
  assert.equal(again!.getAttribute("open"), null);
});

Deno.test("nothing says that no session runs when that isn't known", () => {
  const { root, dispatch } = open(doing(NOT_SEEN, ENDED));
  assert.match(root.text, /Not known which sessions run\./);
  assert.match(root.text, /Not known to run: 2/);
  assert.match(root.text, /Not known whether it runs/);
  dispatch(doing(ENDED, ENDED));
  assert.match(root.text, /No session runs\./);
});

Deno.test("text from sessions stays text", () => {
  const text = "<b>bold</b>\nsecond line";
  const { root } = open(arrived(withItems([{ ...question(3), text }])));
  assert.equal(root.all("article")[0]!.all("p")[1]!.text, text);
  assert.deepEqual(root.all("b"), []);
});

Deno.test("questions, messages and answers render their markdown", () => {
  const text = "**Merge** it?\n\n- `a`\n- [b](javascript:alert(1))";
  const markup = (node: FakeElement) =>
    ["strong", "code", "li", "a"].map((tag) => texts(node.all(tag)));
  const { root } = open(
    arrived({
      ...sample,
      waiting: [{ ...question(3), text }],
      messages: sample.messages.map((m) =>
        m.reply === null ? m : { ...m, text, reply: { ...m.reply, text } }
      ),
      history: sample.history.map((entry) =>
        entry.reply === null ? entry : {
          ...entry,
          text,
          reply: text,
          parts: entry.parts.map((part) => ({ ...part, answer: text })),
        }
      ),
    }),
  );
  const rendered = [["Merge"], ["a"], ["a", "b"], []];
  assert.deepEqual(markup(root.all("article")[0]!), rendered);
  const [asked] = section(root, "messages").all("li").filter((li) =>
    li.all("strong").length > 0
  );
  assert.deepEqual(markup(asked!), rendered.map((tags) => [...tags, ...tags]));
  const [answered] = section(root, "history").all("li").filter((li) =>
    li.all("strong").length > 0
  );
  assert.deepEqual(
    markup(answered!),
    rendered.map((tags) => [...tags, ...tags]),
  );
});

Deno.test("typing survives questions that come and go", () => {
  const { doc, root, dispatch } = open(
    arrived(withItems([question(3), question(4), question(5)])),
  );
  const box = root.all("textarea")[1]!;
  box.type("half an ans");
  dispatch(arrived(withItems([question(4), question(6)])));
  dispatch(arrived(withItems([question(7), question(6), question(4)])));
  assert.equal(root.all("textarea")[2], box);
  assert.equal(doc.activeElement, box);
  assert.equal(box.value, "half an ans");
  assert.equal(box.valueWrites, 0);
});

Deno.test("the button sends, and is disabled when there is nothing to send", () => {
  const { root, effects, dispatch } = open(arrived());
  const [box] = root.all("textarea");
  const send = button(root, "Send answer");
  assert.ok(isDisabled(send));
  box!.type(" ");
  assert.ok(isDisabled(send));
  box!.type("yes");
  assert.ok(!isDisabled(send));
  send.fire("click");
  assert.equal(send.text, "Sending…");
  assert.ok(root.all("article")[0]!.all("button").every(isDisabled));
  assert.equal(box!.getAttribute("readonly"), "");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/replies", body: { item: 3, text: "yes" } },
  });

  dispatch({ type: "failed", item: 3, error: "Disk full" });
  assert.ok(!isDisabled(send));
  assert.equal(box!.value, "yes");
  assert.equal(root.all("article")[0]!.all("p").at(-1)!.text, "Disk full");
});

Deno.test("an item is put off and taken back with its draft", () => {
  const { root, shown, effects, dispatch } = open(
    arrived(withItems([question(3)])),
  );
  root.all("textarea")[0]!.type("half an ans");
  button(root, "Later").fire("click");
  dispatch({ type: "sent", item: 3 });
  dispatch(arrived(withItems([], [question(3)])));
  assert.equal(shown.title, "Ludwig");
  assert.equal(root.all("article").length, 0);

  button(root, "Take back").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/later", body: { item: 3, later: false } },
  });
  dispatch({ type: "failed", item: 3, error: "Disk full" });
  assert.equal(root.all("li")[0]!.all("p").at(-1)!.text, "Disk full");
  button(root, "Take back").fire("click");
  dispatch({ type: "sent", item: 3 });
  dispatch(arrived(withItems([question(3)])));
  assert.equal(root.all("textarea")[0]!.value, "half an ans");
  assert.ok(!isDisabled(button(root, "Send answer")));
});

/** A keydown of Enter with the modifiers given held, and no others. */
const enter = (
  held: Partial<
    Record<"ctrlKey" | "metaKey" | "altKey" | "shiftKey", boolean>
  > = {},
) => ({
  key: "Enter",
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  ...held,
});

Deno.test("Ctrl+Enter or Cmd+Enter sends, Enter alone doesn't", () => {
  for (const mod of [{ ctrlKey: true }, { metaKey: true }]) {
    const { root, effects } = open(arrived());
    const [box] = root.all("textarea");
    const sends = () => effects.filter(({ type }) => type === "send").length;
    box!.type("yes");
    box!.fire("keydown", enter());
    box!.fire("keydown", enter({ ...mod, shiftKey: true }));
    assert.equal(sends(), 0);
    box!.fire("keydown", enter(mod));
    assert.equal(sends(), 1);
    assert.deepEqual(effects.at(-1), {
      type: "send",
      request: { path: "/replies", body: { item: 3, text: "yes" } },
    });
  }
});

Deno.test("answering by keyboard leaves the focus in the next question's box", () => {
  const { doc, root, dispatch } = open(
    arrived(withItems([question(3), question(4)])),
  );
  const [first, second] = root.all("textarea");
  first!.type("yes");
  first!.fire("keydown", enter({ ctrlKey: true }));
  dispatch({ type: "sent", item: 3 });
  dispatch(arrived(withItems([question(4)])));
  assert.deepEqual(root.all("textarea").slice(0, 1), [second]);
  assert.equal(doc.activeElement, second);
});

Deno.test("text for an item that closed elsewhere is shown until dismissed", () => {
  const { root, dispatch } = open(arrived());
  root.all("textarea")[0]!.type("half an ans");
  dispatch({ type: "view", view: withItems([]) });
  const lines = texts(linesIn(root.all("article")[0]!));
  assert.deepEqual(lines.slice(1), [
    "Is this the right vision?",
    "VISION.md",
    "half an ans",
  ]);
  button(root, "Dismiss").fire("click");
  assert.equal(root.all("article").length, 0);
});

const boxNamed = (root: FakeElement, name: string) =>
  [...root.all("input"), ...root.all("textarea")]
    .find((box) => box.name === name)!;
const section = (root: FakeElement, name: string) =>
  root.all("section").find((s) => s.getAttribute("class") === name)!;

Deno.test("the repos are suggested in the order they came", () => {
  const { root, dispatch } = open(arrived());
  const suggested = () => root.all("option").map((option) => option.value);
  assert.equal(
    boxNamed(root, "to").getAttribute("list"),
    root.all("datalist")[0]!.getAttribute("id"),
  );
  assert.deepEqual(suggested(), ["ludwig", "mdma"]);
  dispatch(arrived({ ...sample, repos: ["utsikt", "mdma", "ludwig"] }));
  assert.deepEqual(suggested(), ["utsikt", "mdma", "ludwig"]);
});

Deno.test("a message is written to any repo and sent with the button", () => {
  const { root, effects, dispatch } = open(arrived());
  const to = boxNamed(root, "to");
  const text = boxNamed(root, "text");
  const send = button(root, "Send message");
  text.type("Hello");
  assert.ok(isDisabled(send));
  to.type("a-new-repo");
  assert.ok(!isDisabled(send));
  send.fire("click");
  assert.equal(send.text, "Sending…");
  assert.ok(isDisabled(send));
  assert.equal(text.getAttribute("readonly"), "");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/messages", body: { to: "a-new-repo", text: "Hello" } },
  });

  dispatch({ type: "failed", item: "outgoing", error: "Disk full" });
  assert.equal(section(root, "write").all("p").at(-1)!.text, "Disk full");
  assert.equal(text.value, "Hello");
  button(root, "Send message").fire("click");
  dispatch({ type: "sent", item: "outgoing" });
  assert.equal(to.value, "a-new-repo");
  assert.equal(text.value, "");
  assert.equal(section(root, "write").all("p").length, 0);
});

Deno.test("Ctrl+Enter or Cmd+Enter sends a message from both of its fields", () => {
  for (const mod of [{ ctrlKey: true }, { metaKey: true }]) {
    for (const name of ["to", "text"]) {
      const { root, effects } = open(arrived());
      boxNamed(root, "to").type("mdma");
      boxNamed(root, "text").type("Hello");
      const sends = () => effects.filter(({ type }) => type === "send").length;
      boxNamed(root, name).fire("keydown", enter());
      boxNamed(root, name).fire("keydown", enter({ ...mod, altKey: true }));
      assert.equal(sends(), 0);
      boxNamed(root, name).fire("keydown", enter(mod));
      assert.equal(sends(), 1);
    }
  }
});

Deno.test("typing to or about a repo survives sections and messages that come and go", () => {
  const [newest, ...rest] = sample.messages;
  for (const name of ["to", "text", "7"]) {
    const { doc, root, dispatch } = open(arrived({ ...sample, later: [] }));
    const box = boxNamed(root, name);
    box.type("half a mess");
    const { valueWrites } = box;
    dispatch(arrived());
    dispatch(arrived({
      ...sample,
      waiting: [],
      messages: [{ ...newest!, id: 20 }, ...rest.toReversed()],
      repos: ["mdma", "utsikt"],
    }));
    dispatch(arrived({ ...sample, later: [] }));
    assert.equal(boxNamed(root, name), box);
    assert.equal(doc.activeElement, box);
    assert.equal(box.value, "half a mess");
    assert.equal(box.valueWrites, valueWrites);
  }
});

Deno.test("only an open message can be answered, and it doesn't wait for the operator", () => {
  const { root, shown, effects } = open(
    arrived({ ...sample, waiting: [], runs: [], pushes: [] }),
  );
  assert.equal(shown.title, "Ludwig");
  assert.match(root.text, /Nothing is waiting for you/);
  const list = section(root, "messages");
  assert.deepEqual(list.all("textarea").map((box) => box.name), ["7"]);
  boxNamed(root, "7").type("Yes");
  button(list, "Send answer").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/replies", body: { item: 7, text: "Yes" } },
  });
});

Deno.test("text for a message answered elsewhere is shown with the messages", () => {
  const { root, dispatch } = open(arrived(withItems([])), arrived());
  boxNamed(root, "7").type("half an ans");
  dispatch(arrived(withItems([])));
  assert.equal(section(root, "waiting").all("article").length, 0);
  const [closed] = section(root, "messages").all("article");
  assert.deepEqual(texts(linesIn(closed!)).slice(1), [
    "Can you use this view?",
    "view.ts",
    "half an ans",
  ]);
  button(root, "Dismiss").fire("click");
  assert.equal(root.all("article").length, 0);
});

Deno.test("without managed repos or a problem there is no section for them", () => {
  const { root, dispatch } = open(
    arrived({ ...sample, managed: [], problem: null }),
  );
  assert.equal(section(root, "repos"), undefined);
  dispatch(arrived({ ...sample, managed: [], problem: "Line 3 is no repo" }));
  assert.match(section(root, "repos").text, /Line 3 is no repo/);
});

Deno.test("a problem is shown with the repos, and so is the shared limit", () => {
  const { root } = open(arrived({ ...sample, problem: "Line 3 is no repo" }));
  const repos = section(root, "repos");
  assert.match(repos.text, /Together the sessions may use 20 GB of memory/);
  const alerts = repos.all("p").filter((p) =>
    p.getAttribute("role") === "alert"
  );
  assert.deepEqual(texts(alerts), ["Line 3 is no repo"]);
  assert.equal(repos.all("li").length, sample.managed.length);
});

Deno.test("the disks are shown with the repos, and so is what each repo takes", () => {
  const [ludwig, utsikt, mdma] = sample.managed;
  const oneTree =
    "Takes 62 GB: checkout 4 GB, 1 worktree 58 GB, home 0 MB; measured 21 Dec 12:03";
  const { root, dispatch } = open(arrived(sample));
  const repos = section(root, "repos");
  const notes = texts(repos.all("p")).filter((text) =>
    text.startsWith("The disk")
  );
  assert.deepEqual(notes, [
    "The disk /home has 51 GB free of 324 GB; it holds ludwig, utsikt, mdma, beacon, kiosk, Ludwig's data.",
    "The disk / has 36 GB free of 118 GB; it holds /nix.",
  ]);
  const taking = (root: typeof repos) =>
    texts(root.all("p")).filter((text) => text.startsWith("Takes"));
  assert.deepEqual(taking(repos).slice(0, 3), [
    "Takes 62 GB: checkout 4 GB (builds 2 GB), 3 worktrees 58 GB, home 0 MB; measured 21 Dec 12:03",
    "Takes 0 MB: checkout 0 MB, home 0 MB; measured 21 Dec 12:03",
    "Takes at least 88 GB: checkout 85 GB (builds 80 GB), home 3 GB; measured 21 Dec 12:03",
  ]);
  const low = { ...sample.disks[1]!, low: true };
  dispatch(arrived({
    ...sample,
    disks: [sample.disks[0]!, low],
    managed: [{ ...ludwig!, disk: oneTree }, { ...utsikt!, disk: null }, mdma!],
  }));
  const changed = section(root, "repos");
  const failed = changed.all("p").filter((p) =>
    p.getAttribute("class") === "failed" && p.text.startsWith("The disk")
  );
  assert.deepEqual(texts(failed), [
    "The disk / has 36 GB free of 118 GB; it holds /nix.",
  ]);
  assert.deepEqual(taking(changed).slice(0, 2), [
    "Takes 62 GB: checkout 4 GB, 1 worktree 58 GB, home 0 MB; measured 21 Dec 12:03",
    "Takes at least 88 GB: checkout 85 GB (builds 80 GB), home 3 GB; measured 21 Dec 12:03",
  ]);
});

Deno.test("only a session that is not isolated says so", () => {
  const isolated = running("12:00");
  const { root, dispatch } = open(arrived(withRuns({ utsikt: isolated })));
  assert.doesNotMatch(section(root, "repos").text, /[Ii]solated/);
  dispatch(
    arrived(withRuns({ utsikt: { ...isolated, isolated: false } })),
  );
  assert.match(section(root, "repos").text, /Not isolated: .* start it again/);
});

Deno.test("the buttons follow the state, and each refers to its repo's name", () => {
  const { root } = open(arrived());
  const repos = section(root, "repos");
  const named = (id: string | null) =>
    repos.all("span").find((span) => span.getAttribute("id") === id)?.text;
  assert.deepEqual(
    repos.all("button").map((b) => [
      named(b.getAttribute("aria-describedby")),
      b.text,
    ]),
    [
      ["ludwig", "Stop"],
      ["utsikt", "Start new conversation"],
      ["utsikt", "Continue the latest"],
      ["mdma", "Start new conversation"],
      ["mdma", "Continue the latest"],
      ["old", "Stop"],
    ],
  );
});

Deno.test("a failure whose time nobody knows is shown without one", () => {
  const run = {
    state: "failed",
    at: null,
    why: "it broke",
    last: [],
    continueFailed: false,
  } as const;
  const { root } = open(arrived(withRuns({ utsikt: run })));
  assert.match(section(root, "repos").text, /Failed: it broke/);
});

Deno.test("a failed run's last lines are shown as text, never as markup", () => {
  const { root } = open(arrived());
  const repos = section(root, "repos");
  const [last, ...more] = repos.all("pre");
  assert.ok(last !== undefined && more.length === 0, "only mdma kept lines");
  assert.equal(
    last.text,
    "Compiling mdma v0.1.0\n<script>alert(1)</script> [x](y) **b**\nKilled",
  );
  assert.equal(last.getAttribute("class"), "last");
  for (const tag of ["script", "a", "strong", "code"]) {
    assert.equal(last.all(tag).length, 0, tag);
  }
  assert.doesNotMatch(repos.text, /failed at once/);
});

Deno.test("a resume that failed at once says so, under its last lines", () => {
  const run = {
    state: "failed",
    at: "12:00",
    why: "it ended with exit code 1",
    last: ["No conversation found to continue"],
    continueFailed: true,
  } as const;
  const notes = (view: ReturnType<typeof withRuns>) => {
    const repos = section(open(arrived(view)).root, "repos");
    const paragraphs = repos.all("p").filter((p) =>
      p.getAttribute("class") === "doubt"
    );
    return { repos, notes: texts(paragraphs) };
  };
  const failed = notes(withRuns({ utsikt: run }));
  assert.deepEqual(failed.notes, [
    "Continuing the latest conversation failed at once.",
  ]);
  assert.deepEqual(texts(failed.repos.all("pre")), [
    "No conversation found to continue",
  ]);
  // "Start new conversation" comes before "Continue the latest" for every repo that can
  // start, so it is first here too without anything of its own.
  assert.deepEqual(texts(failed.repos.all("button")), [
    "Start new conversation",
    "Continue the latest",
  ]);
  const quiet = notes(
    withRuns({ utsikt: { ...run, last: [], continueFailed: false } }),
  );
  assert.deepEqual(quiet.notes, []);
  assert.equal(quiet.repos.all("pre").length, 0, "nothing kept, nothing shown");
});

Deno.test("a start is under way until the view shows it", () => {
  const { root, effects, dispatch } = open(
    arrived(withRuns({ utsikt: { state: "stopped" } })),
  );
  const repos = section(root, "repos");
  const labels = () => texts(repos.all("button"));
  button(repos, "Continue the latest").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/start", body: { repo: "utsikt", resume: true } },
  });
  const underWay = ["Start new conversation", "Continuing…"];
  assert.deepEqual(labels(), underWay);
  dispatch({ type: "sent", item: { repo: "utsikt" } });
  assert.deepEqual(labels(), underWay);
  assert.ok(repos.all("button").every(isDisabled));
  dispatch(arrived(withRuns({ utsikt: running("12:00") })));
  assert.deepEqual(labels(), ["Stop"]);
  assert.ok(!isDisabled(button(repos, "Stop")));
});

Deno.test("a stop asks first, with what it ends, and the focus stays on the safe answer", () => {
  const { doc, root, effects, dispatch } = open(
    arrived(withRuns({ utsikt: running("12:00") })),
  );
  const repos = section(root, "repos");
  const sends = () => effects.filter(({ type }) => type === "send").length;
  const stop = button(repos, "Stop");
  doc.activeElement = stop;
  stop.fire("click");
  assert.equal(sends(), 0);
  assert.equal(stop.text, "Keep it running");
  dispatch(arrived(withRuns({ utsikt: running("12:00", "3.4 GB") })));
  const question = repos.all("p")
    .find((p) => p.getAttribute("class") === "question")!;
  assert.equal(
    question.text,
    "Stop utsikt? It ends 14 processes using 3.4 GB, and any work in progress.",
  );
  const confirm = button(repos, "Stop utsikt");
  assert.equal(
    confirm.getAttribute("aria-describedby"),
    question.getAttribute("id"),
  );
  assert.equal(doc.activeElement, stop);

  // A second click takes the question back.
  stop.fire("click");
  assert.deepEqual(texts(repos.all("button")), ["Stop"]);
  stop.fire("click");
  button(repos, "Stop utsikt").fire("click");
  assert.equal(sends(), 1);
  assert.deepEqual(texts(repos.all("button")), ["Stopping…"]);
  dispatch({
    type: "failed",
    item: { repo: "utsikt" },
    error: "systemd is gone",
  });
  assert.equal(repos.all("p").at(-1)!.text, "systemd is gone");
  assert.ok(!isDisabled(button(repos, "Stop")));
});

Deno.test("the question goes when another run replaces the one it names", () => {
  const { root, dispatch } = open(
    arrived(withRuns({ utsikt: running("12:00") })),
  );
  const repos = section(root, "repos");
  button(repos, "Stop").fire("click");
  dispatch(arrived(withRuns({ utsikt: running("12:09") })));
  assert.deepEqual(texts(repos.all("button")), ["Stop"]);
  assert.doesNotMatch(repos.text, /Stop utsikt/);
});

Deno.test("a single process is not called processes", () => {
  const run = { ...running("12:00"), processes: 1 };
  const { root } = open(arrived(withRuns({ utsikt: run })));
  assert.match(section(root, "repos").text, /1 process(?!es)/);
});

Deno.test("focus on a repo's button survives repos and memory that change", () => {
  const { doc, root, dispatch } = open(arrived());
  const [stop] = section(root, "repos").all("button");
  doc.activeElement = stop!;
  const [ludwig, ...rest] = sample.managed;
  const moved = { ...ludwig!, run: running("21 Dec 12:01", "5 GB") };
  dispatch(arrived({ ...sample, problem: "x", managed: [...rest, moved] }));
  dispatch(arrived({ ...sample, waiting: [], later: [] }));
  assert.equal(doc.activeElement, stop);
  assert.equal(section(root, "repos").all("button")[0], stop);
});

const decks = (root: FakeElement) =>
  section(root, "overview").all("section").map((deck) => ({
    lines: texts(linesIn(deck)),
    buttons: texts(deck.all("button")),
  }));

Deno.test("the decks come first and show what goes on, and what waits for whom", () => {
  const { root } = open(arrived(), ...UNFOLDED);
  assert.equal(root.all("section")[0], section(root, "overview"));
  assert.deepEqual(decks(root), [
    {
      lines: [
        "WAITS FOR YOUR ANSWER on #13 since 21 Dec 12:11: The sandbox has no network, so the probe can't run",
        "To question 3, document 5, question 11",
        "ludwig",
        "working · 0 min · 2 questions for you · #13 Overview of decks and cards",
        "Waits for an answer. Last heard from 21 Dec 12:12",
        "now: Writing the probe (0m ago)",
        "Waiting for you: 3",
        "Messages not taken yet: 1",
        "Command ci, 21 Dec 12:12: waits for you",
        "Command status, 21 Dec 12:12: ran, exit 0",
        "roadmap 2 sections · 1/2 done · 1 not tied",
        "goals 1/3 done · on: Decks show work",
        "not fresh: no source (tests/spec.goals)",
        "WAITS FOR YOUR ANSWER: The sandbox has no network, so the probe can't run",
        "To question 3, document 5, question 11",
        "#13 Overview of decks and cards",
        "Waiting for you: 1",
        "Asked mdma, no answer yet",
        "1 next",
        "#20 Measure sessions opened by hand",
        "Needs ludwig #1 Kick bike bus (done)",
      ],
      buttons: ["Work on this"],
    },
    {
      lines: [
        "utsikt",
        "idle since 12:03",
        "Listens for messages. Never heard from",
        "Messages not taken yet: 1",
        "1 next",
        "#8 Typed events",
        "Holds up beacon #3 Show the battery",
      ],
      buttons: ["Work on this"],
    },
    {
      lines: [
        "mdma",
        "waiting for you: permission prompt",
        "A session runs. Last heard from 21 Dec 12:09",
        "Reaches by SSH: admin@mdma-stage2.local",
        "to push: develop +3, master +1, tag 0.69.1",
        "Waiting for you: 1",
        "No issues: no issues directory",
      ],
      buttons: [],
    },
    {
      lines: [
        "beacon",
        "not running · #1 Measure the memory (stale)",
        "No session runs. Never heard from",
        "never pushed to origin",
        "Messages not taken yet: 1",
        "goals 0/1 done · on: unknown goal spec::Gone",
        "#1 Measure the memory",
        "Marked as being worked on, but no session runs",
        "#2 Read the sensors",
        "Not taken yet",
        "Holds up beacon #3 Show the battery",
        "1 blocked by needs",
        "#3 Show the battery",
        "Needs beacon #2 Read the sensors (open), utsikt #8 Typed events (open), mdma #4 (unknown)",
      ],
      buttons: ["Work on this"],
    },
    {
      lines: [
        "kiosk",
        "not known what it does, since 12:03",
        "Not known whether a session runs. Never heard from",
        "Its roadmap can't be read: ROADMAP.md: line 1: the section `## Screen` has no key: end its heading with one, such as {#decks}",
        "Its goals can't be read: tests/spec.goals: line 1: not a header of mikado-test goals",
        "Its issues can't be read: issues/0007-screen.md: missing the title",
      ],
      buttons: [],
    },
  ]);
  const beacon = section(root, "overview").all("li").slice(-3);
  assert.deepEqual(
    beacon.map((card) => card.all("span")[0]!.text),
    ["Doing", "Handed", "Blocked by needs"],
  );
});

Deno.test("a block comes first on its deck and card, the reason as text", () => {
  const reason = "<b>No</b> network & <img src=x onerror=alert(1)>";
  const { root } = open(
    arrived(blockedOn({ kind: "something" }, reason)),
    ...unfold("beacon"),
  );
  const deck = section(root, "overview").all("section")[0]!;
  const first = deck.all("p")[0]!;
  assert.equal(first.getAttribute("class"), "blocked");
  assert.equal(first.text, `BLOCKED on #2 since 21 Dec 12:20: ${reason}`);
  const card = deck.all("li")[1]!;
  assert.equal(card.all("p")[0]!.text, `BLOCKED: ${reason}`);
  assert.deepEqual([deck.all("b"), deck.all("img")], [[], []]);
  assert.deepEqual(
    deck.all("li").map((li) => linesIn(li)[0]!.getAttribute("class")),
    ["title", "blocked", "title"],
  );

  const claimed = {
    reason,
    at: "21 Dec 12:20",
    issue: null,
    proven: false,
    waits: { kind: "something" } as const,
  };
  const { root: unproven } = open(arrived(withDeck({ blocked: claimed })));
  const said = section(unproven, "overview").all("p")[0]!;
  assert.equal(
    said.text,
    `BLOCKED (not verified) since 21 Dec 12:20: ${reason}`,
  );

  const { root: unblocked } = open(arrived(withDeck({ blocked: null })));
  const line = section(unblocked, "overview").all("p")[0]!;
  assert.equal(line.text, "beacon");
});

/** The sample with beacon blocked on its issue 2, waiting on `waits`. */
function blockedOn(
  waits: Waits,
  reason = "Which board?",
): ReturnType<typeof withDeck> {
  const blocked = {
    reason,
    at: "21 Dec 12:20",
    issue: 2,
    proven: true,
    waits,
  };
  const cards = sample.decks.find(({ repo }) => repo === "beacon")!.issues;
  return withDeck({
    blocked,
    issues: cards.state === "read"
      ? {
        ...cards,
        cards: cards.cards.map((card) =>
          card.number === 2 ? { ...card, blocked } : card
        ),
      }
      : cards,
  });
}

Deno.test("a block says what it waits on as the daemon says, on its deck and card", () => {
  const lines = (waits: Waits) => {
    const { root } = open(arrived(blockedOn(waits)), ...unfold("beacon"));
    const deck = section(root, "overview").all("section")[0]!;
    const card = deck.all("li")[1]!;
    return [deck.all("p").slice(0, 2), card.all("p").slice(0, 2)].map((ps) =>
      ps.map((p) => p.text)
    );
  };
  const awaited = [
    { id: 3, kind: "question" },
    { id: 5, kind: "document" },
  ] as const;
  const shown = (flag: string, below: string) => [
    [`${flag} on #2 since 21 Dec 12:20: Which board?`, below],
    [`${flag}: Which board?`, below],
  ];
  assert.deepEqual(
    lines({ kind: "held", awaited }),
    shown("WAITS FOR YOUR ANSWER", "To question 3, document 5"),
  );
  assert.deepEqual(
    lines({ kind: "putOff", awaited: [awaited[0]] }),
    shown("BLOCKED", "Waits on what you put off: question 3"),
  );
  assert.deepEqual(
    lines({ kind: "answered" }),
    shown("BLOCKED", "You answered; it hasn't gone on yet"),
  );
  assert.deepEqual(
    lines({ kind: "unasked" }),
    shown("BLOCKED", "Says it waits for your answer, but asked nothing"),
  );
  assert.deepEqual(
    lines({ kind: "repo", repo: "utsikt" }),
    shown("BLOCKED", "Waits for utsikt"),
  );

  const { root } = open(arrived(blockedOn({ kind: "held", awaited })));
  const to = section(root, "overview").all("section")[0]!.all("p")[1]!;
  assert.deepEqual(
    to.all("a").map((a) => a.getAttribute("href")),
    ["#item-3", "#item-5"],
  );
});

Deno.test("only issues being worked on are listed, the rest folded and counted", () => {
  const { root, dispatch } = open(arrived());
  const overview = section(root, "overview");
  assert.deepEqual(decks(root).map(({ lines }) => lines.slice(-2)), [
    ["Asked mdma, no answer yet", "1 next"],
    ["Messages not taken yet: 1", "1 next"],
    [
      "Waiting for you: 1",
      "No issues: no issues directory",
    ],
    ["Holds up beacon #3 Show the battery", "1 blocked by needs"],
    [
      "Its goals can't be read: tests/spec.goals: line 1: not a header of mikado-test goals",
      "Its issues can't be read: issues/0007-screen.md: missing the title",
    ],
  ]);
  assert.deepEqual(decks(root).map(({ buttons }) => buttons), [
    [],
    [],
    [],
    [],
    [],
  ]);
  const folds = () =>
    overview.all("details").filter((d) => d.getAttribute("class") === "rest");
  assert.deepEqual(folds().map((fold) => fold.getAttribute("open")), [
    null,
    null,
    null,
  ]);

  // What the browser does when the user opens one, by a click or the keyboard.
  const beacon = folds()[2]!;
  beacon.setAttribute("open", "");
  beacon.fire("toggle", { currentTarget: { open: true } });
  const deck = () => overview.all("section")[3]!;
  assert.deepEqual(
    deck().all("li").map((card) => card.all("span")[0]!.text),
    ["Doing", "Handed", "Blocked by needs"],
  );
  assert.deepEqual(texts(deck().all("button")), ["Work on this"]);
  // Only that repo's: the others stay folded.
  assert.deepEqual(
    decks(root).map(({ buttons }) => buttons.length),
    [0, 0, 0, 1, 0],
  );

  // It stays open across views, and closes again.
  dispatch(arrived());
  assert.equal(folds()[2], beacon);
  assert.equal(beacon.getAttribute("open"), "");
  assert.equal(deck().all("li").length, 3);
  beacon.fire("toggle", { currentTarget: { open: false } });
  assert.equal(beacon.getAttribute("open"), null);
  assert.equal(deck().all("li").length, 2);
});

Deno.test("a repo with nothing worked on shows only the counts, by stage", () => {
  const cards = sample.decks.find(({ repo }) => repo === "beacon")!.issues;
  assert.ok(cards.state === "read");
  const [doing, , waiting] = cards.cards;
  const next = { state: "next" } as const;
  const view = withDeck({
    issues: {
      state: "read",
      cards: [
        { ...doing!, stage: next },
        { ...doing!, number: 4, stage: next },
        waiting!,
      ],
    },
  });
  const { root } = open(arrived(view));
  const deck = section(root, "overview").all("section")[0]!;
  assert.deepEqual(deck.all("ul"), []);
  assert.deepEqual(texts(linesIn(deck)).slice(-1), [
    "2 next · 1 blocked by needs",
  ]);
  const { root: unfolded } = open(arrived(view), ...unfold("beacon"));
  assert.deepEqual(
    section(unfolded, "overview").all("li").map((card) =>
      card.all("span")[0]!.text
    ),
    ["Next", "Next", "Blocked by needs"],
  );
});

Deno.test("a deck where every card is listed has nothing to fold", () => {
  const view = withStage(3, { state: "doing", session: "runs", stale: false });
  const { root } = open(arrived(view));
  const deck = section(root, "overview").all("section")[3]!;
  assert.deepEqual(
    deck.all("details").filter((d) => d.getAttribute("class") === "rest"),
    [],
  );
  assert.deepEqual(
    deck.all("li").map((card) => card.all("span")[0]!.text),
    ["Doing", "Handed", "Doing"],
  );
});

Deno.test("a card waiting for the operator, or blocked, stays out of the fold", () => {
  const cards = sample.decks.find(({ repo }) => repo === "beacon")!.issues;
  assert.ok(cards.state === "read");
  const [doing, , waiting] = cards.cards;
  const next = { state: "next" } as const;
  const view = withDeck({
    issues: {
      state: "read",
      cards: [
        { ...doing!, number: 4, stage: next, title: "Plain" },
        {
          ...doing!,
          number: 5,
          stage: next,
          title: "Blocked",
          blocked: sample.decks[0]!.blocked,
        },
        { ...waiting!, number: 6, title: "Asks", forYou: 1 },
      ],
    },
  });
  const { root } = open(arrived(view));
  const deck = section(root, "overview").all("section")[0]!;
  const fold = deck.all("details").find((d) =>
    d.getAttribute("class") === "rest"
  )!;
  assert.equal(fold.all("summary")[0]!.text, "1 next");
  assert.deepEqual(
    deck.all("li").map((card) => card.all("summary")[0]!.text),
    ["#5 Blocked", "#6 Asks"],
  );
  assert.deepEqual(texts(deck.all("button")), ["Work on this", "Work on this"]);
});

Deno.test("each deck is named by its repo, and each button by its card", () => {
  const { root } = open(arrived(), ...UNFOLDED);
  const overview = section(root, "overview");
  const byId = (id: string | null) =>
    linesIn(overview).find((p) => p.getAttribute("id") === id)?.text;
  assert.deepEqual(
    overview.all("section").map((deck) =>
      byId(deck.getAttribute("aria-labelledby"))
    ),
    ["ludwig", "utsikt", "mdma", "beacon", "kiosk"],
  );
  assert.deepEqual(
    overview.all("button").map((b) => byId(b.getAttribute("aria-describedby"))),
    [
      "#20 Measure sessions opened by hand",
      "#8 Typed events",
      "#3 Show the battery",
    ],
  );
});

/** What beacon's #3 waits for in the sample. */
const WAITS =
  "Needs beacon #2 Read the sensors (open), utsikt #8 Typed events (open), mdma #4 (unknown)";

Deno.test("work on this sends the card, and waits until the view shows it handed", () => {
  const { root, effects, dispatch } = open(arrived(), ...UNFOLDED);
  const overview = section(root, "overview");
  const battery = () => overview.all("button").at(-1)!;
  battery().fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/work", body: { repo: "beacon", issue: 3 } },
  });
  assert.equal(battery().text, "Handing it over…");
  assert.ok(isDisabled(battery()));
  // The others are free.
  assert.ok(!isDisabled(overview.all("button")[0]!));
  battery().fire("click");
  assert.equal(effects.filter(({ type }) => type === "send").length, 1);
  dispatch({ type: "sent", item: { repo: "beacon", issue: 3 } });
  assert.ok(isDisabled(battery()));
  dispatch(
    arrived(withStage(3, { state: "handed", message: 11, taken: true })),
  );
  assert.equal(overview.all("button").length, 2);
  assert.equal(
    texts(linesIn(overview.all("li").at(-1)!)).join(" / "),
    "#3 Show the battery / Taken, no reply yet / " + WAITS,
  );
});

Deno.test("work that fails says why, and can be tried again", () => {
  const { root, dispatch } = open(arrived(), ...UNFOLDED);
  const overview = section(root, "overview");
  const battery = () => overview.all("button").at(-1)!;
  battery().fire("click");
  dispatch({
    type: "failed",
    item: { repo: "beacon", issue: 3 },
    error: "It can't be told whether a session runs.",
  });
  const card = overview.all("li").at(-1)!;
  assert.equal(
    card.all("p").at(-1)!.text,
    "It can't be told whether a session runs.",
  );
  assert.equal(battery().text, "Work on this");
  assert.ok(!isDisabled(battery()));
});

Deno.test("a failed start on a handed card says why until dismissed", () => {
  const { root, dispatch } = open(arrived(), ...UNFOLDED);
  const overview = section(root, "overview");
  overview.all("button").at(-1)!.fire("click");
  dispatch(
    arrived(withStage(3, { state: "handed", message: 11, taken: false })),
  );
  dispatch({
    type: "failed",
    item: { repo: "beacon", issue: 3 },
    error: "beacon couldn't be started",
  });
  const card = () => overview.all("li").at(-1)!;
  assert.deepEqual(texts(linesIn(card())), [
    "#3 Show the battery",
    "Not taken yet",
    WAITS,
    "beacon couldn't be started",
  ]);
  const dismiss = card().all("button").at(-1)!;
  assert.equal(dismiss.text, "Dismiss");
  dismiss.fire("click");
  assert.deepEqual(texts(linesIn(card())), [
    "#3 Show the battery",
    "Not taken yet",
    WAITS,
  ]);
  assert.equal(card().all("button").length, 0);
});

Deno.test("a card worked on where nothing runs, nobody knows, or nobody says so, says so", () => {
  const notes = (session: "runs" | "none" | "unknown", stale = false) => {
    const view = withStage(3, { state: "doing", session, stale });
    const { root } = open(arrived(view));
    return texts(linesIn(section(root, "overview").all("li").at(-1)!));
  };
  assert.deepEqual(notes("runs"), ["#3 Show the battery", WAITS]);
  assert.deepEqual(notes("runs", true), [
    "#3 Show the battery",
    "Stale: marked as being worked on, but no session says it works on it",
    WAITS,
  ]);
  assert.deepEqual(notes("none"), [
    "#3 Show the battery",
    "Marked as being worked on, but no session runs",
    WAITS,
  ]);
  assert.deepEqual(notes("unknown"), [
    "#3 Show the battery",
    "Marked as being worked on; not known whether a session runs",
    WAITS,
  ]);
  assert.deepEqual(notes("unknown", true), [
    "#3 Show the battery",
    "Stale: marked as being worked on, but no session says it works on it; not known whether a session runs",
    WAITS,
  ]);
});

Deno.test("a card opens to show its text as markdown, and stays open", () => {
  const { root, dispatch } = open(arrived());
  const overview = section(root, "overview");
  const card = () => overview.all("li")[0]!;
  const fold = () => card().all("details")[0]!;
  assert.equal(fold().getAttribute("open"), null);
  assert.deepEqual(texts(linesIn(card())), [
    "WAITS FOR YOUR ANSWER: The sandbox has no network, so the probe can't run",
    "To question 3, document 5, question 11",
    "#13 Overview of decks and cards",
    "Waiting for you: 1",
    "Asked mdma, no answer yet",
  ]);

  // What the browser does when the user opens it, by a click or the keyboard.
  const opened = fold();
  opened.setAttribute("open", "");
  opened.fire("toggle", { currentTarget: { open: true } });
  const isBody = (div: FakeElement) =>
    div.getAttribute("class") === "body markdown";
  const body = () => card().all("div").find(isBody);
  assert.deepEqual(texts(body()!.all("p")), [
    "One deck per repo.",
    "A card <b>per</b> issue.",
  ]);
  assert.deepEqual(card().all("b"), []);

  dispatch(arrived());
  assert.equal(fold(), opened);
  assert.equal(fold().getAttribute("open"), "");
  assert.ok(body());
  // Only this card: utsikt's and beacon's stay closed.
  assert.equal(overview.all("div").filter(isBody).length, 1);

  fold().fire("toggle", { currentTarget: { open: false } });
  assert.equal(fold().getAttribute("open"), null);
  assert.equal(body(), undefined);
});

Deno.test("an issue's markdown is rendered below the page's own headings", () => {
  const body = "# Plan\n\n- **one** `two`\n- [docs](https://example.com/)";
  const { root } = open(
    arrived(withDeck({
      issues: {
        state: "read",
        cards: [{
          ...sample.decks[0]!.issues.state === "read"
            ? sample.decks[0]!.issues.cards[0]!
            : assert.fail(),
          blocked: null,
          body,
        }],
      },
    })),
  );
  const card = section(root, "overview").all("li")[0]!;
  card.all("details")[0]!.fire("toggle", { currentTarget: { open: true } });
  assert.deepEqual(texts(card.all("h3")), ["Plan"]);
  assert.deepEqual(texts(card.all("strong")), ["one"]);
  assert.deepEqual(texts(card.all("code")), ["two"]);
  const [link] = card.all("a");
  assert.deepEqual(
    ["href", "target", "rel", "referrerpolicy"].map((a) =>
      link!.getAttribute(a)
    ),
    ["https://example.com/", "_blank", "noopener noreferrer", "no-referrer"],
  );
});

Deno.test("a card with no text below its title says so when opened", () => {
  const { root } = open(arrived());
  const card = section(root, "overview").all("li")[2]!;
  card.all("details")[0]!.fire("toggle", { currentTarget: { open: true } });
  assert.equal(
    texts(linesIn(card))[1],
    "No text below the title.",
  );
});

Deno.test("a repo's roadmap folds to one line; unfolded, its sections with their issues", () => {
  const roadmapIn = (root: FakeElement) => {
    const deck = section(root, "overview").all("section")[0]!;
    return deck.all("details").find((d) =>
      d.getAttribute("class") === "roadmap"
    )!;
  };
  const ludwig = (view = sample): typeof sample => ({
    ...view,
    decks: view.decks.filter(({ repo }) => repo === "ludwig"),
  });
  const fold = roadmapIn(open(arrived(ludwig())).root);
  assert.equal(fold.getAttribute("open"), null);
  assert.deepEqual(texts(linesIn(fold)), [
    "roadmap 2 sections · 1/2 done · 1 not tied",
  ]);
  assert.equal(fold.all("li").length, 0);

  const unfold: Action = {
    type: "roadmapUnfolded",
    repo: "ludwig",
    open: true,
  };
  const shown = roadmapIn(
    open(arrived(ludwig()), unfold, arrived(ludwig())).root,
  );
  assert.notEqual(shown.getAttribute("open"), null);
  assert.deepEqual(texts(linesIn(shown)), [
    "roadmap 2 sections · 1/2 done · 1 not tied",
    "Decks show work · 0/1 done · 1 dropped",
    "#13 Overview of decks and cards · Doing",
    "The bus · 1/1 done",
    "Unknown section",
    "#20 Measure sessions opened by hand · Next · `phones`",
  ]);
  assert.deepEqual(
    shown.all("a").map((a) => a.getAttribute("href")),
    ["#deck-0-13", "#deck-0-20"],
    "each links to its card",
  );
});

Deno.test("a roadmap without sections, cut, untied, unread or absent says so or shows nothing", () => {
  const lines = (roadmap: Deck["roadmap"], ...actions: Action[]) => {
    const { root } = open(arrived(withDeck({ roadmap })), ...actions);
    const deck = section(root, "overview").all("section")[0]!;
    const fold = deck.all("details").filter((d) =>
      d.getAttribute("class") === "roadmap"
    );
    const bad = linesIn(deck).filter(({ text }) =>
      text.startsWith("Its roadmap")
    );
    return texts([...bad, ...fold.flatMap(linesIn)]);
  };
  const unfold: Action = {
    type: "roadmapUnfolded",
    repo: "beacon",
    open: true,
  };
  const read: Deck["roadmap"] = {
    state: "read",
    sections: [{
      key: "sensors",
      title: "Sensors",
      done: 0,
      total: 0,
      dropped: 0,
      issues: [],
    }],
    done: 0,
    total: 0,
    notTied: 0,
    unknown: [],
    untied: [],
    cut: null,
  };
  assert.deepEqual(lines(read, unfold), [
    "roadmap 1 section · 0/0 done",
    "Sensors · 0/0 done",
  ]);
  const untied: Deck["roadmap"] = {
    ...read,
    notTied: 300,
    untied: [{
      number: 2,
      title: "Read the sensors",
      stage: { state: "next" },
    }],
    cut: "more than 200 issues",
  };
  assert.deepEqual(lines(untied, unfold), [
    "roadmap 1 section · 0/0 done · 300 not tied",
    "Sensors · 0/0 done",
    "Not on the roadmap",
    "#2 Read the sensors · Next",
    "Not every open issue is listed: more than 200 issues",
  ]);
  assert.deepEqual(lines({ state: "bad", problem: "ROADMAP.md: x" }), [
    "Its roadmap can't be read: ROADMAP.md: x",
  ]);
  const issuesBad: Deck["roadmap"] = {
    state: "issuesBad",
    sections: [{ key: "sensors", title: "Sensors" }],
  };
  assert.deepEqual(lines(issuesBad), [
    "roadmap 1 section · its issues can't be read",
  ]);
  assert.deepEqual(lines(issuesBad, unfold), [
    "roadmap 1 section · its issues can't be read",
    "Sensors",
  ], "no counts, as if nothing were tied");
  assert.deepEqual(lines({ state: "unread" }), []);
  assert.deepEqual(lines({ state: "none", why: "no roadmap" }), []);
});

Deno.test("a repo's goals fold to one line; unfolded, the open ones as a tree", () => {
  const goalsIn = (root: FakeElement) => {
    const deck = section(root, "overview").all("section")[0]!;
    const fold = deck.all("details").find((d) =>
      d.getAttribute("class") === "goals"
    )!;
    return { deck, fold };
  };
  const ludwig = (view = sample): typeof sample => ({
    ...view,
    decks: view.decks.filter(({ repo }) => repo === "ludwig"),
  });
  const folded = open(arrived(ludwig()));
  const { fold } = goalsIn(folded.root);
  assert.equal(fold.getAttribute("open"), null);
  assert.deepEqual(texts(linesIn(fold)), [
    "goals 1/3 done · on: Decks show work",
  ]);
  assert.equal(fold.all("li").length, 0);

  const unfold: Action = { type: "goalsUnfolded", repo: "ludwig", open: true };
  const { root } = open(arrived(ludwig()), unfold, arrived(ludwig()));
  const shown = goalsIn(root).fold;
  assert.notEqual(shown.getAttribute("open"), null);
  assert.deepEqual(texts(linesIn(shown)), [
    "goals 1/3 done · on: Decks show work",
    "Overview · 3 open",
    "failing: spec::cards_sort",
    "next: Cards sort (claim, failing)",
    "ON Decks show work · 2 open",
    "next: A deck per repo (example, todo)",
    "1 done",
  ]);
  const marked = shown.all("li").filter((li) =>
    li.getAttribute("class") === "goal marked"
  );
  assert.deepEqual(marked.map((li) => linesIn(li)[0]!.text), [
    "ON Decks show work · 2 open",
  ]);
});

Deno.test("goals shown again, unknown, unread or absent say so or show nothing", () => {
  const lines = (goals: Deck["goals"], ...actions: Action[]) => {
    const { root } = open(arrived(withDeck({ goals })), ...actions);
    return decks(root)[0]!.lines.filter((line) =>
      line.startsWith("goals") || line.includes("open") ||
      line.startsWith("not fresh") || line.startsWith("failing") ||
      line.includes("shown")
    );
  };
  const node = (name: string): GoalNode & { kind: "goal" } => ({
    kind: "goal",
    name: `spec::${name}`,
    title: name,
    rank: 1,
    open: 1,
    failing: [],
    failingMore: 0,
    next: [],
    marked: false,
    subgoals: [],
  });
  const again: GoalNode = {
    kind: "again",
    name: "spec::Shared",
    title: "Shared",
  };
  const unfold: Action = { type: "goalsUnfolded", repo: "beacon", open: true };
  const read: Deck["goals"] = {
    state: "read",
    fresh: { state: "fresh" },
    done: 0,
    total: 400,
    open: [
      {
        ...node("Top"),
        failing: ["spec::a"],
        failingMore: 7,
        subgoals: [again],
      },
    ],
    cut: "more than 300 goals",
    marked: null,
  };
  assert.deepEqual(lines(read, unfold), [
    "goals 0/400 done",
    "Top · 1 open",
    "failing: spec::a and 7 more",
    "Shared (shown above)",
    "Not every open goal is shown: more than 300 goals",
  ]);
  assert.deepEqual(lines({ state: "unread" }), []);
  assert.deepEqual(lines({ state: "none", why: "no goals file" }), []);
});

Deno.test("a deck says when its issues aren't read yet, or none are open", () => {
  const lines = (issues: Deck["issues"]) =>
    decks(open(arrived(withDeck({ issues }))).root)[0]!.lines.slice(-1);
  assert.deepEqual(lines({ state: "unread" }), ["Its issues aren't read yet."]);
  assert.deepEqual(lines({ state: "read", cards: [] }), ["No open issues."]);
  assert.deepEqual(lines({ state: "none", why: "not on the list" }), [
    "No issues: not on the list",
  ]);
});

Deno.test("a deck says first when its session isn't responding, and what Ludwig did", () => {
  const line = (notResponding: Deck["notResponding"]) => {
    const { root } = open(arrived(withDeck({ blocked: null, notResponding })));
    const deck = section(root, "overview").all("section")[0]!;
    const first = deck.all("p")[0]!;
    return [
      texts([first])[0],
      first.getAttribute("class"),
      first.all("b").length,
    ];
  };
  const since = (restart: RestartShown) => ({
    since: "14:40",
    ping: 12,
    restart,
  });
  const flagged = "blocked not-responding";
  const start =
    "NOT RESPONDING since 14:40: it didn't take Ludwig's message 12; ";
  assert.deepEqual(line(since({ state: "restarting" })), [
    `${start}Ludwig restarts it with its conversation`,
    flagged,
    0,
  ]);
  assert.deepEqual(line(since({ state: "restarted", at: "14:41" })), [
    `${start}Ludwig restarted it with its conversation at 14:41`,
    flagged,
    0,
  ]);
  assert.deepEqual(
    line(since({ state: "failed", why: "<b>systemd</b> is gone" })),
    [`${start}Ludwig couldn't restart it: <b>systemd</b> is gone`, flagged, 0],
  );
  assert.deepEqual(line(since({ state: "notAgain", last: "14:00" })), [
    `${start}not restarted again: Ludwig restarted it at 14:00, less than an hour before`,
    flagged,
    0,
  ]);
  assert.deepEqual(line(since({ state: "joined" })), [
    `${start}not restarted while you have it open in a terminal`,
    flagged,
    0,
  ]);
  assert.deepEqual(
    line(since({ state: "cannotTell", why: "<b>no</b> /proc" })),
    [
      `${start}not restarted: Ludwig can't tell whether you have it open in a terminal (<b>no</b> /proc)`,
      flagged,
      0,
    ],
  );
  assert.notEqual(line(null)[1], flagged);
});

Deno.test("a message from Ludwig says so, and never passes for yours", () => {
  const sent = sample.messages.slice(1, 2).map((message) => ({
    ...message,
    from: null,
    ludwig: true,
    at: "12:00",
    reply: null,
  }));
  const { root } = open(
    arrived({ ...withItems([]), sessions: [], messages: sent }),
  );
  const shown = texts(root.all("p")).filter((text) => /12:00$/.test(text));
  assert.deepEqual(shown, ["Ludwig to repo beacon 12:00"]);
});

Deno.test("a deck asking for an answer says so even while it listens", () => {
  const headline = (change: Partial<Deck>) =>
    decks(open(arrived(withDeck(change))).root)[0]!.lines[2];
  assert.equal(
    headline({ session: "runs", listening: true, asking: [4] }),
    "Waits for an answer. Never heard from",
  );
  assert.equal(
    headline({ session: "runs", listening: true, lastSeen: "12:30" }),
    "Listens for messages. Last heard from 12:30",
  );
});

Deno.test("what a session does is a line of text, marked if only it says so", () => {
  const line = (doing: Deck["doing"]) => {
    const { root } = open(arrived(withDeck({ blocked: null, doing })));
    const deck = section(root, "overview").all("section")[0]!;
    const now = deck.all("p").find((p) => p.getAttribute("class") === "now");
    return now && [texts([now])[0], now.all("b").length];
  };
  const text = "Writing <b>the</b> guide";
  assert.deepEqual(line({ text, minutes: 12, proven: true }), [
    "now: Writing <b>the</b> guide (12m ago)",
    0,
  ]);
  assert.deepEqual(line({ text: "Testing", minutes: 0, proven: false }), [
    "now: Testing (0m ago) (not verified)",
    0,
  ]);
  assert.equal(line(null), undefined);
});

Deno.test("next to what a repo does are the issues worked on, as text", () => {
  const line = (onIssues: Deck["onIssues"], moreOnIssues = 0) => {
    const { root } = open(
      arrived(withDeck({ blocked: null, onIssues, moreOnIssues })),
    );
    const deck = section(root, "overview").all("section")[0]!;
    const state = linesIn(deck)[1]!;
    return [texts([state])[0], state.all("b").length];
  };
  const issue = (number: number, title: string | null) => ({
    number,
    title,
    by: [],
    stale: false,
  });
  assert.deepEqual(line([]), ["not running", 0]);
  assert.deepEqual(line([issue(7, "Read <b>the</b> sensors")]), [
    "not running · #7 Read <b>the</b> sensors",
    0,
  ]);
  assert.deepEqual(
    line(
      [
        { ...issue(7, "Sensors"), by: ["session a1b2c3d4", "agent minion"] },
        { ...issue(1, null), stale: true },
      ],
      2,
    ),
    [
      "not running · #7 Sensors (session a1b2c3d4, agent minion) · #1 (stale) · 2 more",
      0,
    ],
  );
});

Deno.test("a deck says first what its repo does now, and since when", () => {
  const line = (now: RepoNow, questions = 0) => {
    const { root } = open(
      arrived(
        withDeck({ blocked: null, onIssues: [], now: { ...now, questions } }),
      ),
    );
    const deck = section(root, "overview").all("section")[0]!;
    return texts(linesIn(deck))[1];
  };
  assert.equal(
    line({ state: "working", minutes: 12, agents: 0, outside: false }),
    "working · 12 min",
  );
  assert.equal(
    line({ state: "working", minutes: 3, agents: 2, outside: false }),
    "working: 2 agents in the background · 3 min",
  );
  assert.equal(
    line({ state: "working", minutes: 0, agents: 1, outside: false }),
    "working: 1 agent in the background · 0 min",
  );
  assert.equal(
    line({ state: "working", minutes: 111, agents: 0, outside: true }),
    "working · 111 min · outside Ludwig",
  );
  assert.equal(
    line({ state: "waiting", for: "Allow <b>Bash</b>?" }),
    "waiting for you: Allow <b>Bash</b>?",
  );
  assert.equal(line({ state: "idle", since: "19:04" }), "idle since 19:04");
  assert.equal(
    line({ state: "working", minutes: 12, agents: 0, outside: false }, 1),
    "working · 12 min · 1 question for you",
  );
  assert.equal(
    line({ state: "idle", since: "19:04" }, 2),
    "idle since 19:04 · 2 questions for you",
  );
  assert.equal(line({ state: "notRunning" }), "not running");
  assert.equal(
    line({ state: "unknown", since: "18:30" }),
    "not known what it does, since 18:30",
  );
});

Deno.test("without decks there is no overview", () => {
  const { root } = open(arrived({ ...sample, decks: [] }));
  assert.equal(section(root, "overview"), undefined);
});

Deno.test("what a card waits for and holds up is text, and a cycle is marked", () => {
  const view = sample;
  const decks = view.decks.map((deck) =>
    deck.repo !== "beacon" || deck.issues.state !== "read" ? deck : {
      ...deck,
      issues: {
        ...deck.issues,
        cards: deck.issues.cards.map((card) =>
          card.number !== 3 ? card : {
            ...card,
            cycle: true,
            needs: [
              {
                repo: "beacon",
                number: 3,
                title: "<b>Show</b>",
                state: "open",
              },
            ] as const,
            holdsUp: [{ repo: "beacon", number: 3, title: "<b>Show</b>" }],
          }
        ),
      },
    }
  );
  const { root } = open(arrived({ ...view, decks }), ...UNFOLDED);
  const card = section(root, "overview").all("li").at(-1)!;
  assert.deepEqual(texts(linesIn(card)), [
    "#3 Show the battery",
    "In a cycle: it waits for itself",
    "Needs beacon #3 <b>Show</b> (open)",
    "Holds up beacon #3 <b>Show</b>",
  ]);
  assert.deepEqual(card.all("b"), []);
  assert.equal(card.all("span")[0]!.text, "Blocked by needs");
  const work = card.all("button")[0]!;
  assert.equal(work.text, "Work on this", "it can be handed");
  assert.ok(!isDisabled(work));
});

Deno.test("a device is paired on this computer, and revoked from either door", () => {
  const { root, effects, dispatch } = open(arrived(), {
    type: "door",
    door: "local",
  });
  const devices = () => section(root, "devices");
  button(devices(), "Pair a device").fire("click");
  assert.deepEqual(effects.at(-1), { type: "pair" });
  assert.ok(isDisabled(button(devices(), "Asking…")));
  const invite = {
    code: "AAAQEAYE",
    url: "https://host.local:5840/pair#AAAQEAYE",
    fingerprint: "AB:CD",
    qr: ["101", "010", "111"],
  };
  dispatch({ type: "pairing", pairing: { state: "shown", invite } });
  const shown = devices().text;
  for (const part of [invite.code, invite.url, invite.fingerprint]) {
    assert.ok(shown.includes(part));
  }
  const qr = devices().all("svg")[0]!;
  assert.equal(qr.getAttribute("viewBox"), "0 0 11 11");
  const dark = qr.all("rect").slice(1).map((r) =>
    `${r.getAttribute("x")},${r.getAttribute("y")}`
  );
  // The modules of 101/010/111, past a margin of 4.
  assert.deepEqual(dark, ["4,4", "6,4", "5,5", "4,6", "5,6", "6,6"]);
  const link = devices().all("a")[0]!;
  assert.equal(link.getAttribute("href"), "/ca.crt");
  assert.match(shown, /iPhone.*Android/);
  button(devices(), "Done").fire("click");
  assert.ok(!devices().text.includes(invite.code));

  button(devices(), "Pair a device").fire("click");
  dispatch({
    type: "pairing",
    pairing: { state: "failed", error: "the page is not on the network" },
  });
  assert.match(devices().text, /the page is not on the network/);

  button(devices(), "Revoke").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/revoke", body: { device: 2 } },
  });
  assert.ok(isDisabled(button(devices(), "Sending…")));
  dispatch({
    type: "failed",
    item: { tracked: "revoke 2" },
    error: "Disk full",
  });
  assert.match(devices().text, /Disk full/);
  button(devices(), "Revoke").fire("click");
  dispatch({ type: "sent", item: { tracked: "revoke 2" } });
  dispatch(arrived({ ...sample, devices: [] }));
  assert.match(devices().text, /No device is paired\./);
});

Deno.test("pairing starts only on this computer's page", () => {
  const { root, dispatch } = open(arrived(), { type: "pairDevice" });
  const devices = () => section(root, "devices");
  assert.equal(
    devices().all("button").map(({ text }) => text).join(),
    "Revoke",
  );
  dispatch({ type: "door", door: "lan" });
  dispatch({ type: "pairDevice" });
  assert.match(devices().text, /on Ludwig's own computer/);
  assert.ok(!devices().text.includes("Pair a device"));
  dispatch(arrived({ ...sample, devices: [] }));
  assert.equal(section(root, "devices"), undefined);
});

Deno.test("the header's switch shows the chosen colors, and a click chooses", () => {
  const { root, effects } = open(arrived());
  const pressed = () =>
    root.all("button")
      .filter((b) => b.getAttribute("aria-pressed") === "true")
      .map(({ text }) => text);
  const header = root.all("header")[0]!;
  assert.deepEqual(texts(header.all("button")), ["Auto", "Light", "Dark"]);
  assert.deepEqual(pressed(), ["Auto"]);
  button(header, "Dark").fire("click");
  assert.deepEqual(pressed(), ["Dark"]);
  assert.deepEqual(effects.at(-1), { type: "theme", theme: "dark" });
});

/** The runs that wait for the operator, as the page shows them. */
const runCards = (root: FakeElement) =>
  section(root, "waiting").all("div").filter((div) =>
    (div.getAttribute("class") ?? "").split(" ").includes("run")
  );

Deno.test("a run waits as Ludwig's question for its repo, each argument in a box", () => {
  const { root, shown } = open(arrived());
  assert.equal(shown.title, "(5) Ludwig");
  const [card, ...more] = runCards(root);
  assert.ok(card);
  assert.deepEqual(more, []);
  assert.equal(card.getAttribute("role"), "group");
  assert.match(card.getAttribute("class")!, /\bband color-amber\b/);
  assert.deepEqual(texts(linesIn(card)), [
    "Ludwig for ludwig 21 Dec 12:12",
    "Run ci with ludwig's secret? Exactly this runs, each argument in a box:",
    "Answer by 21 Dec 12:42; after that it can't run.",
  ]);
  assert.deepEqual(
    card.all("code").filter((c) => c.getAttribute("class") === "arg")
      .map(({ text }) => text),
    ["/nix/store/abc-gh/bin/gh", "run", "view", "4021"],
  );
  assert.deepEqual(texts(card.all("button")), ["Run", "Refuse"]);
  // It comes before the sessions' questions, and is none of them.
  const waiting = section(root, "waiting");
  assert.ok(waiting.text.indexOf("Run ci") < waiting.text.indexOf("Is this"));
  assert.ok(!root.all("article").some((a) => a.all("div").includes(card)));
});

/** The pushes that wait for the operator, as the page shows them. */
const pushCards = (root: FakeElement) =>
  section(root, "waiting").all("div").filter((div) =>
    (div.getAttribute("class") ?? "").split(" ").includes("push")
  );

Deno.test("a push waits as Ludwig's for its repo, with the command to copy", () => {
  const { root, shown } = open(arrived());
  assert.equal(shown.title, "(5) Ludwig", "it counts as waiting");
  const [card, ...more] = pushCards(root);
  assert.ok(card);
  assert.deepEqual(more, []);
  assert.equal(card.getAttribute("role"), "group");
  assert.match(card.getAttribute("class")!, /\bitem push band color-sky\b/);
  assert.deepEqual(texts(linesIn(card)), [
    "Ludwig for mdma",
    "To push to origin: master +1, tag 0.69.1",
    "It goes to git@github.com:n/mdma.git",
    "Before you push, look at what a session could have set that the push obeys: .git/hooks/pre-push.",
  ]);
  assert.deepEqual(
    card.all("pre").filter((pre) => pre.getAttribute("class") === "command")
      .map(({ text }) => text),
    ["git -C /projects/mdma push origin master 0.69.1"],
  );
  assert.deepEqual(card.all("button"), [], "he runs it himself");
  // After the runs, before the sessions' questions, and none of them.
  const waiting = section(root, "waiting");
  assert.ok(waiting.text.indexOf("Run ci") < waiting.text.indexOf("To push"));
  assert.ok(waiting.text.indexOf("To push") < waiting.text.indexOf("Is this"));
  assert.ok(!root.all("article").some((a) => a.all("div").includes(card)));
});

Deno.test("a push alone is something waiting, shown as text and never markup", () => {
  const push = {
    ...sample.pushes[0]!,
    command: "git -C '/a <b>b</b>' push origin master",
    warning: null,
  };
  const { root, shown } = open(arrived({ ...withItems([]), pushes: [push] }));
  assert.equal(shown.title, "(1) Ludwig");
  assert.doesNotMatch(root.text, /Nothing is waiting/);
  const [card] = pushCards(root);
  assert.equal(card!.all("pre")[0]!.text, push.command);
  assert.deepEqual(card!.all("b"), []);
  assert.deepEqual(
    texts(linesIn(card!)),
    [
      "Ludwig for mdma",
      "To push to origin: master +1, tag 0.69.1",
      "It goes to git@github.com:n/mdma.git",
    ],
    "no warning",
  );
});

Deno.test("the arguments of a run are shown as they are, none lost, none markup", () => {
  const argv = ["/usr/bin/gh", "", "a  b", "<b>x</b>", "--"];
  const run = { ...sample.runs[0]!, argv };
  const { root } = open(arrived({ ...sample, runs: [run] }));
  const [card] = runCards(root);
  const args = card!.all("code").filter((c) =>
    c.getAttribute("class") === "arg"
  );
  assert.deepEqual(args.map(({ text }) => text), argv);
  assert.deepEqual(card!.all("b"), []);
});

Deno.test("a run on a branch's files shows what changed since the tree he approved", () => {
  const text =
    "--- a/infra/main.tf\n+++ b/infra/main.tf\n@@ -1 +1 @@\n-a\n+<b>b</b>\n";
  const diff = {
    tree: "aaaaaaaaaaaa",
    since: "bbbbbbbbbbbb",
    text,
    truncated: false,
    note: null,
    blocked: null,
  };
  const run = { ...sample.runs[0]!, diff };
  const { root } = open(arrived({ ...sample, runs: [run] }));
  const [card] = runCards(root);
  assert.ok(
    texts(linesIn(card!)).includes(
      "It runs on tree aaaaaaaaaaaa of the repo's files. What changed since bbbbbbbbbbbb, the last you approved for it:",
    ),
  );
  const [pre] = card!.all("pre");
  assert.equal(pre!.text, text, "every line as git wrote it");
  assert.deepEqual(
    pre!.all("span").map((line) => line.getAttribute("class")),
    ["meta", "meta", "hunk", "removed", "added"],
  );
  assert.deepEqual(card!.all("b"), [], "no markup of the repo's");
  assert.ok(!isDisabled(runButton(card!)), "he read it whole");

  const never = { ...diff, since: null, text: "+plan:\n", truncated: false };
  const first = open(arrived({ ...sample, runs: [{ ...run, diff: never }] }));
  const shown = runCards(first.root)[0]!.text;
  assert.ok(
    shown.includes("which you never approved for it. All of it:"),
    shown,
  );
  assert.ok(!shown.includes("cut here"));
  for (
    const [other, says, approvable] of [
      [{ ...diff, text: "" }, "Nothing changed.", true],
      [
        { ...diff, text: "", blocked: "Ludwig can't show what changed" },
        "Ludwig can't show what changed. You can only refuse it.",
        false,
      ],
    ] as const
  ) {
    const { root } = open(
      arrived({ ...sample, runs: [{ ...run, diff: other }] }),
    );
    const card = runCards(root)[0]!;
    assert.ok(card.text.includes(says), card.text);
    assert.deepEqual(card.all("pre"), []);
    assert.equal(!isDisabled(runButton(card)), approvable, card.text);
    assert.ok(!isDisabled(refuseButton(card)), "he can always refuse");
  }

  const cut = {
    ...diff,
    truncated: true,
    blocked: "the diff is too long to read here whole: list fewer paths",
  };
  const long = open(arrived({ ...sample, runs: [{ ...run, diff: cut }] }));
  const card2 = runCards(long.root)[0]!;
  assert.ok(card2.text.includes("The diff is longer; it is cut here."));
  assert.ok(card2.text.includes("too long to read here whole"), card2.text);
  assert.ok(isDisabled(runButton(card2)), "a cut diff is never approved");

  const gone = { ...diff, since: null, note: "Ludwig no longer has tree b" };
  const all = open(arrived({ ...sample, runs: [{ ...run, diff: gone }] }));
  assert.ok(
    runCards(all.root)[0]!.text.includes("Ludwig no longer has tree b."),
  );
});

Deno.test("a run is answered once, Run or Refuse, and a refusal says why", () => {
  const { root, effects, dispatch } = open(arrived());
  const card = () => runCards(root)[0]!;
  button(card(), "Run").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/runs", body: { id: 2, run: true } },
  });
  assert.ok(isDisabled(button(card(), "Sending…")));
  assert.ok(isDisabled(button(card(), "Refuse")));
  const sent = effects.length;
  button(card(), "Refuse").fire("click");
  assert.equal(effects.length, sent, "nothing more is sent while one goes");
  const expired =
    "run 2 expired: it was asked 30 minutes ago or more, and nothing ran";
  dispatch({ type: "failed", item: { tracked: "run 2 run" }, error: expired });
  assert.ok(card().text.includes(expired));
  button(card(), "Refuse").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/runs", body: { id: 2, run: false } },
  });
  dispatch({ type: "sent", item: { tracked: "run 2 refuse" } });
  dispatch(arrived({ ...sample, runs: [] }));
  assert.deepEqual(runCards(root), []);
  assert.equal(
    after(arrived(), arrived({ ...sample, runs: [] })).tracked.size,
    0,
  );
});

Deno.test("a session's question that looks like a run is no run, and answers as text", () => {
  const lookalike = {
    ...question(3),
    session: "ludwig",
    text: "Ludwig for ludwig: Run ci with ludwig's secret?",
    parts: [onePart(["Run", "Refuse"])],
  };
  const { root, effects } = open(
    arrived({ ...withItems([lookalike]), runs: [] }),
  );
  assert.deepEqual(runCards(root), []);
  const [article] = root.all("article");
  assert.ok(!article!.getAttribute("class")!.split(" ").includes("run"));
  assert.ok(!article!.text.includes("Answer by"));
  button(article!, "Run").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: { path: "/replies", body: { item: 3, text: "Run" } },
  });
});

Deno.test("a deck shows its newest runs and what each came to", () => {
  const line = (id: number, stage: RunLine["stage"]): RunLine => ({
    id,
    name: "ci",
    argv: ["/usr/bin/gh", "run"],
    at: "21 Dec 12:20",
    stage,
  });
  const stages: RunLine["stage"][] = [
    { state: "waiting" },
    { state: "running" },
    { state: "exited", exit: 0 },
    { state: "exited", exit: 3 },
    { state: "timedOut" },
    { state: "withheld" },
    { state: "unchecked" },
    { state: "notRun", why: "bws failed" },
    { state: "refused" },
    { state: "expired" },
    { state: "unknown" },
    { state: "unanswered" },
    { state: "lost", why: "disk full" },
  ];
  const runs = stages.map((stage, i) => line(i + 1, stage));
  const { root } = open(arrived(withDeck({ runs })));
  const shown = section(root, "overview").all("p").filter((p) =>
    p.getAttribute("class") === "ran-line"
  );
  assert.deepEqual(
    texts(shown).map((text) => text.split(": ").slice(1).join(": ")),
    [
      "waits for you",
      "running",
      "ran, exit 0",
      "ran, exit 3",
      "timed out",
      "ran, output withheld: it held the secret",
      "ran, output withheld: it was cut, and the secret is too long to check across the cut",
      "not run: bws failed",
      "refused",
      "expired unanswered",
      "unknown: Ludwig restarted",
      "not run: Ludwig restarted before it was answered",
      "ended, but not recorded: disk full",
    ],
  );
  assert.ok(
    shown.every(({ text }) => text.startsWith("Command ci, 21 Dec 12:20: ")),
  );
});

const WARNING = "The session may already have acted on this answer. " +
  "Amending tells it and records the new text; it undoes nothing it did.";

/** The entry of the history that asked this. */
const entryOf = (root: FakeElement, asked: string) =>
  section(root, "history").all("li").find((li) => li.text.includes(asked))!;

Deno.test("an answer in the history is amended in a box below what that does", () => {
  const { root, effects, dispatch } = open(arrived());
  const merge = () => entryOf(root, "Merge the page branch?");
  assert.deepEqual(texts(merge().all("button")), ["Amend"]);
  assert.ok(!merge().text.includes(WARNING));
  button(merge(), "Amend").fire("click");

  assert.deepEqual(texts(merge().all("p")).slice(-2), ["Yes", WARNING]);
  const [box] = merge().all("textarea");
  assert.equal(box!.value, "Yes", "the box has the answer as it is");
  assert.equal(box!.getAttribute("aria-describedby"), "amend-1-1-warning");
  assert.ok(isDisabled(button(merge(), "Send amendment")), "nothing new");
  box!.type("  ");
  assert.ok(isDisabled(button(merge(), "Send amendment")), "nothing at all");
  box!.type("No, not yet");
  button(merge(), "Send amendment").fire("click");
  assert.deepEqual(effects.at(-1), {
    type: "send",
    request: {
      path: "/amendments",
      body: { item: 1, part: 1, text: "No, not yet" },
    },
  });
  assert.ok(isDisabled(button(merge(), "Sending…")));
  assert.ok(isDisabled(button(merge(), "Cancel")));
  assert.notEqual(box!.getAttribute("readonly"), null);

  dispatch({ type: "failed", item: { amendment: "1:1" }, error: "Disk full" });
  assert.ok(merge().text.includes("Disk full"));
  assert.equal(box!.value, "No, not yet", "what he typed stays");
  button(merge(), "Send amendment").fire("click");
  dispatch({ type: "sent", item: { amendment: "1:1" } });
  assert.deepEqual(merge().all("textarea"), []);
  assert.deepEqual(texts(merge().all("button")), ["Amend"]);
});

Deno.test("a box to amend is closed without sending anything", () => {
  const { root, effects } = open(arrived());
  const merge = () => entryOf(root, "Merge the page branch?");
  button(merge(), "Amend").fire("click");
  merge().all("textarea")[0]!.type("No");
  const sent = effects.length;
  button(merge(), "Cancel").fire("click");
  assert.equal(effects.length, sent);
  assert.deepEqual(merge().all("textarea"), []);
  button(merge(), "Amend").fire("click");
  assert.equal(merge().all("textarea")[0]!.value, "Yes", "the answer, again");
});

Deno.test("an amended answer shows as it is now, when, and what it was before", () => {
  const { root, dispatch } = open(arrived());
  const release = () => entryOf(root, "Before the release");
  const [version] = release().all("li");
  assert.deepEqual(texts(linesIn(version!)), [
    "Which version?",
    "You:",
    "0.3.0",
    "amended 21 Dec 12:12 · told in message 13",
    "earlier",
    "21 Dec 12:12",
    "0.2.0",
  ]);
  const [link] = version!.all("a");
  assert.equal(link!.getAttribute("href"), "#item-13");
  assert.ok(
    section(root, "messages").all("div").some((div) =>
      div.getAttribute("id") === "item-13"
    ),
  );
  const [earlier] = version!.all("details");
  assert.equal(earlier!.getAttribute("open"), null, "folded");
  earlier!.fire("toggle", { currentTarget: { open: true } });
  assert.notEqual(release().all("details")[0]!.getAttribute("open"), null);

  const amendedTwice = {
    ...sample,
    history: sample.history.map((entry) =>
      entry.id !== 12 ? entry : {
        ...entry,
        parts: entry.parts.map((part) =>
          part.amended === null ? part : {
            ...part,
            answer: "1.0.0",
            amended: {
              at: "21 Dec 12:20",
              was: [
                { text: "0.3.0", at: "21 Dec 12:12" },
                { text: "0.2.0", at: "21 Dec 12:12" },
              ],
              notice: 14,
            },
          }
        ),
      }
    ),
  };
  dispatch(arrived(amendedTwice));
  assert.deepEqual(texts(linesIn(release().all("li")[0]!)).slice(2), [
    "1.0.0",
    "amended 21 Dec 12:20 · told in message 14",
    "earlier",
    "21 Dec 12:12",
    "0.3.0",
    "21 Dec 12:12",
    "0.2.0",
  ]);
});

Deno.test("only an answer that can be amended has the button", () => {
  const { root } = open(arrived());
  const [waiting] = section(root, "waiting").all("article").filter((item) =>
    item.text.includes("Vision questions")
  );
  const [who, port] = waiting!.all("li");
  assert.deepEqual(texts(who!.all("button")), ["Amend"]);
  assert.ok(!port!.all("button").some(({ text }) => text === "Amend"));
  button(who!, "Amend").fire("click");
  assert.equal(
    waiting!.all("textarea")[0]!.value,
    "Joakim, on his phone too",
  );

  const unknown = {
    ...sample,
    history: sample.history.map((entry) => ({
      ...entry,
      parts: entry.parts.map((part) => ({ ...part, amendable: false })),
    })),
  };
  const other = open(arrived(unknown));
  const amends = section(other.root, "history").all("button");
  assert.deepEqual(texts(amends), [], "its repo isn't known");
});

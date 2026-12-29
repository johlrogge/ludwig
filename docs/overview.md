# Overview: decks and cards (#13)

Approved by Joakim on 2026-12-21: "One deck per repo, one card per issue that isn't done: what is being worked on, what is next, and what waits for you or for another repo. A card for an issue marked as being worked on, in a repo with no session running, says so. Each card next in line has a button 'work on this': Ludwig starts the repo's session if needed and hands it the issue." Ludwig itself is on the repo list (question 114). #20 (measure sessions opened by hand) is separate.

Settled by the coordinator: a bad issue file hides the repo's cards and names the file; no "resume" button yet; the message reads "work on #N (title)".

## Decision

Issue files are a source, not facts. The daemon reads `issues/*.md` only from directories in the operator's `repos.json`, keeps them in memory, and looks again while the page is open. It never opens a directory that a session names. Facts carry only an issue number, of the repo the fact is about. Undoing this means sessions report issues as facts instead.

## Contract

`api.ts`, header:

```
// POST /work     WorkRequest: hands an open issue to its repo: a message from the operator,
//                "work on #N (title)", and the repo's session is started unless one runs.
//                404 for a repo or issue that isn't known; 409 if the issue isn't open, was
//                handed already and has no reply yet, or it can't be told whether a session
//                runs; 500 if it couldn't be recorded. If the message was recorded but the
//                start failed, the start's own status (409/500) comes back; the message waits
//                for the next session.
```

```ts
// View gets:  readonly decks: readonly Deck[];   // listed repos in list order, then others heard from
// Item and Message get:  readonly issue: number | null;  // an issue of the repo the item is from;
//                                                        // for the operator's message, of the repo it is to
export interface Deck {
  readonly repo: string;
  /** "runs" if Ludwig's run of it runs or Claude Code lists a session of it; "unknown" if neither can be told. */
  readonly session: "runs" | "none" | "unknown";
  /** When a session of it was last heard from, ready to show, or null. */
  readonly lastSeen: string | null;
  /** Whether a session of it waits in `ludwig inbox` now. */
  readonly listening: boolean;
  /** The ids of its questions that a session of it waits for an answer to now. */
  readonly asking: readonly number[];
  /** Its questions and documents in `waiting`. */
  readonly forYou: number;
  /** Messages to it that no session has taken. */
  readonly untaken: number;
  readonly issues: Issues;
}
export type Issues =
  | { readonly state: "none"; readonly why: string }    // "not on the list", "no issues directory"
  | { readonly state: "unread" }                        // before the first look
  | { readonly state: "bad"; readonly problem: string } // "issues/0007-x.md: missing …"; no cards
  | { readonly state: "read"; readonly cards: readonly Card[] }; // doing, handed, next; then by number
export interface Card {
  readonly number: number;
  readonly title: string;
  readonly stage: Stage;
  /** Open questions and documents that name it. */
  readonly forYou: number;
  /** Repos with an unanswered question from this repo that names it. */
  readonly waitsFor: readonly string[];
}
export type Stage =
  | { readonly state: "doing"; readonly session: "runs" | "none" | "unknown" }
  | { readonly state: "handed"; readonly message: number; readonly taken: boolean } // work-on message without a reply
  | { readonly state: "next" };                                                     // the only stage with "work on this"
export interface WorkRequest { readonly repo: string; readonly issue: number; }
```

CLI: `--issue <N>` (`13` or `#13`) on `say`, `ask` and `show`, with or without `--to`. The number is an issue of the sender's repo; the daemon doesn't check it.

Settled while writing the contract: `forYou`, on decks and cards, counts open items in `waiting` and in `later`. `asking` lists every question that a session of the repo waits on, to the operator or to a repo. The sample has message 10, "work on #2 (Read the sensors)" from the operator to beacon, behind the handed card; the server must produce it.

Extended for #25 (a blocked status): `Deck` gets `blocked: { reason, at, issue, proven } | null`, the latest block of the repo (`proven` when it came through the repo's own door; the page says "(not verified)" otherwise), ended by `ludwig unblocked`, by a status to the operator from the same repo, or when the run of that repo which ran when it was said ends (stopped, failed, gone, or another run started; derived in the hub from what it saw run, not a fact); `Card` gets `blocked: string | null`, the reason when the block names its issue. A block is a fact (`Blocked`, `Unblocked`); one from a repo other than `ludwig` also sends a message from it to `ludwig`, so the coordinator hears of it at once.

Extended for #59 (a block says what it waits on): `ludwig blocked --on operator|<repo>` stores `on` in the `Blocked` fact (absent: something else); `operator` is no repo's name. `blocked`, on the deck and on the card of its issue alike, gets `waits`, derived at each view: `something`, `repo { repo }`, or on the operator `held { awaited }` (open, not put off), `putOff { awaited }`, `answered` (all closed since the block was said) or `unasked`. Only `held` when it is said keeps the message to `ludwig` back; otherwise it says what of the claim holds. An answer doesn't end the block; the checks tell `ludwig` once per block when it turns `putOff` after it was said (at the next check) and when it is still `answered` after 15 minutes. That it was told is a fact (`BlockTold { news }` about the repo, from Ludwig), stored with the message, which the bus folds onto the block: a failed send is tried again, and a daemon that starts again doesn't repeat it.

Extended for #60 (Ludwig reads the reply to its check): each check that Ludwig sends is marked by a fact `Check { ping, step: sent }` about the repo, from Ludwig, in the same append. At each check the hub holds the repo's latest reply (to the follow-up, else to the check), parsed once into `bus::Said` (working, blocked, idle, or another word; trimmed, in any case), against its deck (`checks::Stands`: the issues on the deck's `onIssues`, what a standing block waits on, and the messages to it that wait for it, untaken or owing a reply, Ludwig's own aside): `working` fits an issue doing, `blocked` a standing block on the operator or a repo, `idle` none of the three. A check taken without a reply within 10 minutes is a misfit too; one untaken then while its run runs is not responding, and settled; one whose run ended before it was taken is told at once. That the run runs is derived from what runs now (`checks::Run::of` on `Runs::read_run_of`: a run that started by the check's time; while Ludwig can't tell what runs, before the first look or while looks fail, the check waits), so it holds across a daemon restart; there an untaken check whose run still runs is settled without a not-responding, and a fresh check follows. A block on something else is asked once what it waits on, and settled whatever comes after. `checks::reply_step` folds that into one outcome: a fit is settled (`step: settled`) and nobody hears of it; a misfit gets one follow-up from Ludwig to the repo saying what doesn't fit and which command makes it true (`step: { followed_up: { message } }`), unless the run that the check was for ended, when `ludwig` hears at once, as it does when the run ends while a follow-up waits; if the follow-up has no reply within 10 minutes and it still doesn't fit, or its reply doesn't fit either, `ludwig` gets one message (`step: told`). Every check ends so, within 20 minutes while Ludwig can tell what runs, and the bus forgets it: a reply after that is not read. Each step is stored with its message, so a failed send is tried again and a daemon that starts again repeats none. Checks from before #60 have no `sent`, and are not read. Nothing of it is on the page beyond the messages.

Extended for #27 (expand an issue): `Card` gets `body: string`, the issue file's text after its `# Title` line, trimmed, from the same capped read as the title. It is Markdown, kept raw; the page shows it as plain text with its line breaks when the card is opened, which is page state only (#28 renders it).

Extended for #31 (issues are a graph): an issue's front matter may list `needs: [12, ludwig#30]`, strictly, or the file is bad. The hub folds the graph once per view from the same looks as the decks (`graph.rs`). `Card` gets `needs: [{repo, number, title | null, state: "open" | "doing" | "done" | "unknown"}]`, `holdsUp: [{repo, number, title}]` (issues not done, of any listed repo, that need it) and `cycle: boolean`. A reference to a repo that isn't listed or read, or to an issue that isn't there, is unknown, never done. `Stage` gets `waiting`: an open, unhanded issue with any need not done; `next` now means all its needs are done. Order: doing, handed, next, waiting. A waiting issue can still be handed; the message goes on "; it waits for " and what isn't done, as "repo#N (state)": the message is recorded as from the operator, so it carries no other repo's titles.

Extended for #35 (a color per repo): `Color` is a name of a fixed palette of ten (`components/palette`). `repos.json` may wish for one per repo; `palette::assign` gives out the colors once, when `Runs` is made from the list: wishes in list order, first come first served (a refused one is a lasting problem); then each repo the color its name hashes to (FNV-1a), if free, so a new repo or wish moves at most the one repo it collides with; then the least used color that no neighbour on the list has. `Deck`, `Item`, `HistoryEntry`, `Session` and `Message` (its sender) get `color: Color | null`, null for repos off the list and the operator. The page maps a name to a class; the shades per theme are CSS variables.

Extended for #37 (sessions read Ludwig's guide, and say what they do): `Deck` gets `doing: { text, minutes, proven } | null`, what a session of the repo last said with `ludwig doing`, held in memory in the hub (`progress.rs`), never a fact. It is keyed by repo and session; what came through the repo's own door is never replaced or cleared by a mere claim. It clears on `ludwig say` (a status, without `--to`), a block, or when the session goes idle: when Claude Code lists it as idle at a look that began after it was said (Claude Code can't see into a sandbox; there the hooks report idle, #3). It is dropped when the session ends, when its run ended after it was said, and, unless proven, after 30 minutes without a message, poll or arrival from that session. `minutes` is derived by the server, and the looks at what runs republish it. `ludwig inbox` compares the guide's version on every connect and poll with the one the session last saw, kept by its commands in `$XDG_STATE_HOME/ludwig/guide/`, and tells it once when they differ. If that can't be read or written, the command says so once on stderr and goes on without it. A message's `taken` reads "Taken by repo X" on the page.

Extended for #3 (hooks for the sessions Ludwig starts): the runner passes `claude --settings '<json>'` with only a `hooks` key: `out=$(ludwig hook) && [ -n "$out" ] && printf '%s\n' "$out"; exit 0` (timeout 5 s), which exits 0 and prints only what a successful `ludwig hook` printed, on SessionStart, UserPromptSubmit, PostToolUse, Notification, Stop and SessionEnd, never PreToolUse or PermissionRequest. `sessions::hook::read` turns the hook's stdin into `Reported`: Started; Doing(Working) on a prompt or a tool's result; Doing(Waiting{for}) on a permission prompt or an elicitation, with its message made into one line by `bus::text::one_line`, the rule and the 200-character limit that `ludwig doing` has too; Doing(Idle) on an idle notification or Stop; Ended. `ludwig hook` tries once within 2 s, runs no git (the repo is the name of `$CLAUDE_PROJECT_DIR`, and the door proves it), always exits 0, sends `Arrive` too on SessionStart, and prints one line telling the session to run `ludwig guide` if it never read it. Each report carries the next `sequence` of the session and `missed: {count, since}`, what the session counted as missed since it started; both are kept in `$XDG_STATE_HOME/ludwig/hooks/<sha256 of the session id>`, and a failure is said on stderr. The hub takes the session's count from the first report it gets, and after that adds only the gaps in the sequence, so a report whose reply was lost, or one sent twice, is never counted again. The daemon takes `Told` only through a repo's own door, keeps the latest report per repo and session in memory (`Activities`, never a fact), and counts it only while the repo's run that it came during runs. A session's activity is whichever is newer: the latest good look that listed it, or the report; so `doing` clears on idle in a sandbox through `idle_since`, as it does outside. Missed reports show in `problem` as "<repo>: N reports missed since HH:MM" until the session ends, or reports have kept coming for 10 minutes after the last gap (a report after it, and its time, or the session's own `since` for what it counted, 10 minutes before now); a gap after that begins a new line. Sessions opened by hand get no hooks: the looks cover them.

Extended for #42 (see whether a repo is working): the sessions Ludwig starts also get hooks on SubagentStart and SubagentStop (`agent_id`), which `sessions::hook::read` makes `Reported::Agent { id, runs }`; the hub keeps the ids of each session's subagents that began and haven't ended (at most 64; an end that didn't begin changes nothing; SessionEnd ends them; a PostToolUse with an `agent_id`, if Claude Code sends one from inside a subagent, counts as that agent running; after 30 minutes without any report from the session, while its run isn't busy, they are forgotten, as an end may have been lost), and an agent's report leaves what the session does as it was. `runner::Usage` gets `cpu`, the run's processor time so far, from `usage_usec` in its control group's `cpu.stat` (what systemd's `CPUUsageNSec` reads); `Runs` keeps it at each good look of what runs (every 2 s) for the last 30 s, and a run is busy that used more than 1 s in them. One fold, `hub::now`, gives each deck `now`: `waiting { for }` (a hook's permission prompt: the session is stuck) > `working { minutes, agents }` (a hook says working, a subagent runs, or the run is busy) > `idle { since }` > `notRunning` > `unknown { since }`, where nothing tells; processor time never says idle, as thinking uses none. A state keeps the time it began while it goes on (`Nows`, in memory, folded at every publish); `since` is "HH:MM" on the same day, else as other times. `now` also has `questions`, the repo's open questions to the operator not put off (`Threads::questions`): a question is no state, as the repo may work on while it waits, so the line reads e.g. "working · 12 min · 1 question for you". The page puts it as the first line of the deck.

Extended for #23 (answer from a phone), slice S1: the page has two doors. `web::router(hub, Door)`: `Door::Local { port, network }` is 127.0.0.1 over HTTP without a login, as before; `Door::Lan { names, port }` exists only when `~/.config/ludwig/page.json` (`{"port": 5840}`) does, over HTTPS, for the hosts `<hostname>.local` and `ludwig.local` at that port. On it `only_paired` refuses with 401 every request without the `__Host-ludwig` cookie of a paired device, except `/pair`, its script and what that loads; a browser asking for a page gets one that sends it to `/pair`. `Hub::pairing_code` (in memory, `devices::Pairing`: 8 base32 characters, once, 5 minutes, dead after 5 wrong tries) is only reachable through `POST /pairing` on the local door, which answers `{code, url, fingerprint}`; `GET /ca.crt` too. `POST /pair {code, name}` stores `DevicePaired { name, hash }` about `Subject::Device { device }`, the SHA-256 of a 32-byte key that only the cookie holds; `POST /revoke {device}`, on either door, stores `DeviceRevoked`. `devices::Devices` folds both; `View.devices` is `{id, name, pairedAt}[]`, never a hash or a code. The SSE stream gets `event: door` (`local` or `lan`) after `page`; a device's stream ends at the first view after it is revoked, which the revoke publishes. `components/tls` makes a certificate authority on first use, name-constrained to the names, and a server certificate from it, in `$XDG_DATA_HOME/ludwig/tls/`; the operator installs `ca.crt` on each device. The page shows "Pair a device" on the local door only, and the devices with Revoke on both.

Settled in review: the CA also excludes every IP address (0.0.0.0/0, ::/0); a CA without that is made again. The network door does at most 32 handshakes at once and closes what comes past that. The daemon looks at the certificate daily, renews it with 30 days left and serves the new one at once; a renewal that fails, or one that is close to expiring, is a problem on the page. Only `GET` of the pairing files and `POST /pair`, spelled exactly so, need no cookie. `PairingResponse` has `qr`, the module rows of the link's QR code from the `qrcode` crate, never in the view; the page draws it as an SVG, one unit to a module (utsikt v0.6.0). A revoke's progress is kept per subject (`tracked`), with one rule for its response. The server's certificate and key are one file, `server.pem`, written at once; one whose key isn't its own is made again. A CA made in place of one that was there is a problem on the page, with the new fingerprint, until restart: each phone must install it. If what renews the certificate ends or panics, the page says so.

## Where each part lives

- **`components/issue`:** `IssueNumber` gets serde. A seam `trait IssueFiles { fn files(&self, dir) -> io::Result<Option<Vec<(String, String)>>> }` with `DirFiles` and `MemoryFiles`. `issue::read(&dyn IssueFiles, dir) -> Shelf { NoDir | Bad(String) | Read(Vec<Issue>) }` parses for both. `read_issue_files` moves here from `projects/ludwig/src/main.rs`, so `just issues` and the daemon share one reader.
- **`components/bus`:** `Status`, `Question`, `Document` and `Message` get `#[serde(default, skip_serializing_if)] issue: Option<IssueNumber>`, the issue of the repo the fact is about; old lines still read. The bus folds it into `Message` and `RepoMessage`; `say`, `ask`, `show` and `write_to` take it. New `threads.rs`: `bus.threads(repo) -> BTreeMap<IssueNumber, Thread { for_you, waits_for, asked: Option<(MessageId, taken)> }>`, and per repo `forYou` and `untaken`.
- **`components/hub`:**
  - `issues.rs`: `Shelves`, the latest `Shelf` per listed repo, in memory like `Runs`. `refresh_issues` / `give_up_refresh_issues` copy `refresh_sessions`: take the dirs under the lock, read outside it, take the result in.
  - `Calls` in `Owner`, in memory: the last `NextMessage` and `AnswerTo(item)` per repo, with `(owner.now)()`, written in `next_message` and `answer_to`. Current for 5 s. Through a repo's own door it is proven; through the shared socket it is what the caller claims.
  - `sessions.rs`: `Activities::runs_in(repo) -> Option<bool>`, `None` without a fresh good look. A session proven through a door, of a repo whose run is running and isolated, and heard from since that run started, is never `Ended` because `claude agents` can't see it (each sandbox has its own home and pid namespace); its activity is `{state: "unknown", ran: true}`.
  - `decks.rs`: decks from bus, runs, activities, shelves and calls. `session` is `runs` if the `Run` runs; otherwise from `Activities`, `unknown` without a fresh look.
  - `Hub::work_on(repo, n)`: under the owner lock, the issue is known and open, `threads.asked` is none, and the session isn't unknown; only then `write_to(…, Some(n))`. After the lock, if no session runs, `self.start(repo, New)`. The lock and `asked` refuse a second click; the `handed` stage hides the button.
- **`serve.rs`:** a third loop, `look_at_issues`, only while the page is watched, every 5 s, with the same give-up. `Hub::open` takes a `DirFiles`.
- **A bad file:** `{state: "bad", problem}` naming the file, no cards. Old cards are never shown as current.

## Split

After the contract commit (`api.ts` and `components/page/web/tests/view.json` with decks, cards in all three stages, a `bad` deck, a `none` deck, a listening deck and an asking deck):

- **Server:** `components/issue`, `components/bus` (`fact.rs`, `lib.rs`, `repo_messages.rs`, `view.rs`, `threads.rs`, a sample `tests/issues.jsonl`), `components/hub` (`lib.rs`, `view.rs`, `sessions.rs`, `issues.rs`, `decks.rs`), `components/ipc` (`issue` on `Say`/`Ask`/`Show`, `serde(default)`), `components/web` (`/work`), `projects/ludwig/src` (`talk.rs`, `serve.rs`, `main.rs`). Done when the hub's `view.json` test passes unchanged.
- **Page:** `components/page/web/src/{state.ts,page.ts,style.css}`, `tests/{sample.ts,state_test.ts,page_test.ts}`. Card actions reuse the `RunAttempt`/`expect` pattern for a pending click. Never edit the files copied from utsikt.

## Tests

- **issue:** `MemoryFiles`: no dir → `NoDir`, a bad file → `Bad` naming it, README skipped; one `DirFiles` test in a temp dir.
- **bus:** old and new lines read; a question with an issue → `for_you` 1, after the reply 0; `ask --to utsikt --issue 8` → `waits_for` utsikt until answered; `write_to` with an issue → asked, not taken → taken → replied → nothing.
- **hub** (in memory, fixed clock): the stages doing/none, doing/runs by a unit, doing/runs by `Activities` only, unknown before any look; `work_on` records "work on #10 (Start sessions)" and starts once, a second call 409 with still one message and one start; a session that runs → message, no start; unknown activity → refused, nothing recorded; a done or doing issue → refused; a failed start → error returned, card `handed`; an isolated running run, heard through its door, not listed by `claude agents` → not `Ended`, deck `runs`; `NextMessage` → listening, 6 s later not; `AnswerTo(7)` → 7 under `asking` until answered or the polls stop; a running unit and no `Activities` look → `runs`, and work-on sends without starting; the `view.json` sample.
- **web:** `/work` answers 204, 404, 409. **ipc:** a request without `issue` still reads. **CLI:** `--issue 13` and `--issue #13` parse; `--issue x` is an error.
- **page:** only `next` has the button, and it sends `{repo, issue}`; it is disabled while pending; doing/none reads "no session"; the `bad` and `none` decks render their text.

## Later

Tasks and who works on a card; a card's story (#2); "blocked by" and a graph; folding decks; GitHub issues for MDMA; `issue` on the page's message box; a resume button.

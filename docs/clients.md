# Clients

MailMind's clients are one Rust library and a shell per platform. The design is the "MailMind client
architecture" document; this page says what is built, how the pieces talk, and what each step found.

| Where | What it is | Read |
| --- | --- | --- |
| `core/` | The Rust core: the encrypted store, the contract (`mm-app`: lists as views, changes as commands), its carriers | [core/CLAUDE.md](../core/CLAUDE.md) |
| `shells/apple/` | SwiftUI for iPhone, iPad and Mac, over UniFFI's Swift | [shells/apple/CLAUDE.md](../shells/apple/CLAUDE.md) |
| `shells/android/` | Compose, over UniFFI's Kotlin | [shells/android/CLAUDE.md](../shells/android/CLAUDE.md) |
| `shells/web/` | React, over the core compiled to WebAssembly in a dedicated worker | [shells/web/CLAUDE.md](../shells/web/CLAUDE.md) |
| `shells/desktop/` | Tauri around the web shell's page, over the core running natively | [shells/desktop/CLAUDE.md](../shells/desktop/CLAUDE.md) |
| `budgets.toml` | The limits every client is held to, and what was measured | |

What runs today is the core's server, `mailmind-server` (`core/crates/mm-server`), with the page in `web/`, and the
Mac app, which runs the same app in its own process (`mm-host`). Both make and upgrade the same encrypted file (a raw
32-byte key, SQLCipher 4's defaults; [migrations.md](migrations.md)).

## One contract, three carriers

Everything two platforms would have to agree on lives in the core, and a shell only shows what the core sends. What
crosses between the two is declared once, in `mm-app`, and reaches a shell in one of three ways:

- **HTTP** (`mm-server`'s `routes/contract.rs`) for the page: a POST to `/api/command`, or to `/api/view/open`, `show`,
  `hear`, `close` or `row`, whose body and answer are the contract's types as JSON.
- **UniFFI** (`mm-ffi`'s `CoreHost`) for the Mac, iPhone, iPad and Android apps, which run the mail engine in their own
  process (`mm-host` runs `mm-server`'s `App`): each call is a typed function, answered by the same code behind the
  same perimeter as the page's. A process has one engine over a data folder, which all its windows share, as two would
  each send what waits in the outbox: opening a second is refused until the first has closed, and closing returns once
  what the engine was doing has ended.
- **JSON lines** (`mm_app::wire`) for the demos of step 0: the browser's worker (`mm-wasm`), the desktop's Tauri command
  and the daemon (`mm-daemon`). They speak to a `Session`, a mailbox that is only a store: with no mail server behind it
  there is nothing to change and no change to hear, so it lists folders and carries no command. The apps' own demos
  hold a `Session` too, through UniFFI.

A contract change starts in `mm-app`, then reaches every carrier in the same change. `just gen-api` writes its
TypeScript (`web/src/lib/contract.gen`, through ts-rs, which the page and both web demos import) and `just gen-bindings`
its Swift and Kotlin; `just verify` and CI fail where the TypeScript differs from the core, and CI where the bindings
do. `api/openapi.json` names the contract's types on those six routes and leaves what is in them to the contract.

### Which way a screen asks

One rule, in every client:

- **A list of mail is a view.** A folder, every account's Inbox, each Inbox tab, Snoozed, Muted, Waiting, Reply later, a
  search, a lane and the brief's lists: `MailList` names them all. A lane is a search asked for by its name
  (`MailLane`), and what each leaves out is the core's to say (`mm_discovery::search::Lane`).
- **A change to the mail a person has before them is a command.** Filing, moving, a mark, a snooze, muting, Reply later,
  a follow-up dismissed, Undo, and the tray's retry and discard: `Command` names them all.
- **Everything else is a typed route** of `api/openapi.json` ([routing.md](routing.md)): a message's body, the
  conversation open, the rail and its counts, the brief, writing and sending, the AI, Settings. So is a change whose
  mail the core picks, for a person to confirm (a sweep, a sender's cleanup, the AI's plan): its answer names the group
  an `undo` command takes back, as `/api/tidy` does the last run of Tidy, which goes by itself. The page's types and the
  Mac's, iPhone's and iPad's are written from the document (`just gen-api`, `just apple gen-api`; `just verify` fails
  where they are stale).

So a new list of mail is a new `MailList`, and a new thing to do to a row a new `Command`, never a route: every client
then has its windows, its changes heard, its Undo and its refusals at once. A list of something else (senders, files,
drafts, rules) is a route.

## How a list works

A shell opens a list (`OpenList`: which `MailList`, and the rows it shows first) and is answered with the view's number,
its first batch, how the reading of its folder goes (`sync`), what of the mail a person puts aside it holds none of
(`leaves_out`) and, for an Inbox tab, what each tab holds (`counts`).

- `ShowRows` says which rows are on screen now. The core holds a range from one page (50 rows) before them to one page
  after, and sends only the rows newly inside it, so scrolling within a page is answered with nothing.
- Each `ViewBatch` names the held range. The shell keeps the rows inside it and drops the rest, so its memory does
  not grow with the mailbox.
- `HearChange` has the view take its list again, as the event stream says mail changed or the shell changed some: the
  answer is what moved (`ViewBatch.moved`, the runs of rows the shell holds that the list still holds as they were, each
  to its new place) and the rows the shell lacks now, or nothing where the list is as it was. It is an answer, never a
  push: events carry ids and counts only.
- A shell asks one thing of a view at a time, and of the windows wanted meanwhile only the last. A view the core has let
  go (it holds the 16 last asked anything), or a batch that would leave the shell lacking a row it is to hold, opens the
  list again at the window shown.
- Rows carry the message key (`message_identity.key`), never a row number. Refusals are values whose words never
  hold a person's data.
- `CloseView` lets a view go, and `FindRow` reads the row of one message a shell came to from no list.

## How a change works

- A `Command` names each row as the list shows it (`RowName`): a copy by its key, folder and uid, and its conversation
  too where the row stands for a whole one (`MessageRow.whole`). The core works out which messages that is: a filing
  takes all of the conversation's messages in the row's folder, a mark those that make the row read as it does, junk the
  row's own message alone, and a snooze, a mute, Reply later or a follow-up dismissed the whole conversation, in every
  folder. Any number of rows is one command and one Undo.
- A shell takes the rows off its list as it asks. A message open among them gives way: to the next, on the page and the
  Mac, and to the list on the phones, the iPad and Android. Rows snoozed or muted go only where the list says it holds
  none of those (`leaves_out`): a search goes on finding what is muted, and what is snoozed where it asks for that, so
  there the row and the reader stay.
- `CommandDone` says what came of it: how many it took and how many it didn't, the copies filed, when a snooze wakes,
  and `undo_group`, what one `undo` takes back, where it can be. The core names the group; `undo` with none takes back
  the last thing done that can be.
- Filing, moving and a mark are answered once accepted, and asked of the mail server after; its later no comes as an
  event (`given_back`), and the row is listed again as it was. An Undo is answered once it was carried out, a discard
  once the change is withdrawn ([writes-and-undo.md](writes-and-undo.md)).
- A message a person opened is read, and a shell says so by itself (`opened`). Nobody asked for the mark, so where it
  isn't made nothing is said: not by the shell, and no `given_back` comes of it.
- An Undo of thousands takes its mail server a while. A shell that has had no answer for a second says it is under way
  ("Undoing…") until it says what came of it, and its lists fill meanwhile, as the core tells of each two hundred that
  are back (`undo-done`).
- What a shell offers to take back is the last thing done. An Undo asked for before that has been answered takes back
  that one, and nothing before it where the core said no. One that didn't go, or that left some, is offered again,
  unless something was done since, whose own Undo stays the one offered. The event `undo-gone` names a group with
  nothing left to take back, whichever client or mail server saw to it, and a shell that offers its Undo does so no
  more.

## Step 0: the walking skeleton

One message list from a 100,000-message fictional mailbox (`mm-fixtures`, every address at example.test), on
every target, with the budgets measured. Measured on an Apple silicon Mac (M5, macOS 26.4), 2026-11-12 and 13, on
a machine shared with other builds, so numbers vary by 10 to 20% run to run.

| Target | Status |
| --- | --- |
| Mac, native table | Runs and scrolls; measured |
| Mac, Tauri | Runs and scrolls; measured |
| Browser (Chromium) | Runs and scrolls; measured, and scrolled in CI |
| iPhone and iPad | Builds for device and simulator; runs and scrolls in CI's iPhone simulator, but once ended before its first rows, unexplained (#14); not measured |
| Android | Runs and scrolls on CI's emulator (API 29, x86_64); no SDK here, not measured |
| Windows and Linux, Tauri | Run and scroll in CI; measured on CI's runners (launch, idle memory, frame times, in the clients run's summary), with no limits in `[desktop]` yet |

| What | Measured | Limit |
| --- | --- | --- |
| Core: open and first rows of 100,000 | 10.7 ms | 150 ms |
| Core: idle memory | 3.5 MB | 40 MB |
| Core: next page while scrolling, p95 | 0.05 ms | 3 ms |
| Mac: launch to first rows | 218 ms | 800 ms |
| Mac: memory idle, and after scrolling all 100,000 | 28 MB, 41 MB | 200 MB |
| Mac: main thread per frame, p95, fast scroll, whole-list sweep and far jumps | 3.3, 5.9, 5.8 ms | 8 ms |
| Mac (Tauri): launch to first rows, screen locked | 724 ms | 800 ms |
| Mac (Tauri): memory idle, app and its web view's processes, screen locked | 83.9 MB | 200 MB |
| Browser: navigation to first rows | 99 ms | 800 ms |
| Browser: the core as WebAssembly, Brotli | 0.51 MB | 2.5 MB |
| Apple: what the core adds to a stripped app | 1.61 MB | 8 MB |

What the numbers say:

- **Ordering the inbox was nearly all of opening it.** Version 50's indexes left SQLite sorting all 100,000 rows
  before the first page: 122 ms natively and 1,021 ms in the browser, where every page is decrypted without AES
  instructions. Version 51 adds `idx_msg_listed`, `messages(folder, ts DESC, pk DESC, account) WHERE
  pending_removal IS NULL`, the order a list shows, so the first page is the first rows read: 10.7 ms natively,
  99 ms in the browser.
- **A native table keeps the Mac within a frame; SwiftUI's `List` did not.** The list is an `NSTableView` on the Mac
  and a `UICollectionView` on iPhone and iPad, each with one row height, behind a thin representable. Deep in the
  list it takes 5.9 ms a frame at p95 and 41 MB after scrolling everything; the `List` took 19.6 ms and 116 MB under
  the same conditions. Both were measured held awake: behind a locked screen macOS naps an app to about half speed,
  which is where the first recorded 296 ms came from. The iOS table has not run here: there is no simulator runtime.
- **The crossing is not a cost.** A 50-row batch through UniFFI takes about 85 µs, about 1% of a frame.

## Steps 1 and 2: the contract frozen, the leaves ported

**Step 1.** The golden suites and the browser tests run against the server as a program
(`tests/support/served.py`): they reach it only through HTTP and a line protocol that sets its
clock and runs its jobs (`work outbox`, `work sync`, `settle`), so any server can be held to the same tests. The
mail frame's tests take the sanitizer away through it too (`unsanitized on`), to show the sandbox holds alone.

**Step 2.** The pure functions came first, each held to the Python it replaced as its oracle: a message's identity
(`mm-kernel`), the search grammar (`mm-discovery`), the classifier and its rule sets (`mm-curation`), threading
(`mm-mailbox`), MIME (`mm-content`, on mail-parser) and the sanitizer (`mm-content`, on html5ever's tokenizer). The
port found and fixed: two conversations that shared a thread staying apart;
classifier patterns matching inside longer words; a forwarded email's attachment cut short; CSS a browser read
otherwise than the sanitizer had checked it, so that a message could make its frame's elements `position: fixed`;
and an `<embed>` or an unclosed `<head>` taking the rest of a message with it.

## Step 3: the Rust server, a route at a time

`core/crates/mm-server` is the server, built a slice at a time and held to the served suites
(`tests/api`, `tests/e2e/browser`) through `core/crates/mm-served` (see [testing.md](testing.md)).

The first slice was the perimeter, with the page and its files, `/api/accounts` and `/api/folders`. The second, four
areas side by side, brought the Mailbox's reads, a message opened, search, rules and the Screener, the local states
(snooze, mute, follow-ups, Reply Later, tasks), and IMAP with the sync and the change queue. On 2026-11-14 it answered
every route, the debug routes last, and every served test passed on it. Step 4 followed on 2026-12-04: the Python app
it replaced was removed, and with it the Python command line. How a slice is built:

- **A use case goes in its context's crate** (`mm-mailbox`, `mm-discovery`, `mm-curation`, `mm-attention`,
  `mm-compose`, `mm-accounts`), with what it needs of the world as traits in that crate's `ports`. Its SQL goes in
  `mm-store`, in a module named for the context. A network protocol has a crate of its own (`mm-imap`), on `mm-net`,
  which holds the TCP connection and the TLS every protocol shares.
- **One write block is `Database::write`**, a BEGIN IMMEDIATE; `Database::read` never writes.
  The documents a context keeps whole and the undo stack are `mm_store::blocks`.
- **A route is a plain `async fn` on a literal path** in `mm-server/src/routes/<context>.rs`, merged once in
  `routes::router` (axum refuses a path routed twice when the server starts). It reads a query with `query::Query` and
  a POST's body with `body::read`, runs the use case through `routes::run` (on the blocking pool, off the async
  threads) and answers its value as JSON or its refusal as a problem document.
- **A change to mail on a server goes through `MailCommands`** (`mm_mailbox::commands`), and IMAP work through the
  account's gate (`mm_mailbox::gates`). The page hears of a
  change on the event stream (`mm-server/src/events.rs`).
- **Contexts meet in `mm-server`**: `wiring`, `sync_wiring` and `bound` adapt one context's use case to another's
  port, and `App::assemble` builds them all.
- **A test reaches the server only through `Seams`** (`Clock`, `Outside`, `Keychain`), which `mm-served` fills with
  the frozen clock, the tripwire and the fake Keychain. The server has no test hooks; the served suites' `work` line
  runs one pass of a job (`mm-testworld/src/jobs.rs`, which the Mac app's host shares for a test's home).
- **The log is `mm_kernel::log`**, and `mm_server::logging` is where its lines go: standard error, and from the moment
  a data folder is open, `mailmind.log` in it (JSON lines with a UTC time, fields only
  from the `Field` allowlist, a value holding `@` or `%40` withheld, readable by its owner only, rotated at 1 MiB with
  `.1` to `.3` kept). `mailmind-server` and the Mac app's host (`mm-host`, as `Host::open` opens a home) install it.
  `MAILMIND_LOG_LEVEL=debug` adds debug lines at the terminal, never in the file.
- **A panic is a fault of its own, `Panic`.** The hook `mailmind-server` and `CoreHost::open` install logs the
  thread's name and the file and line, never the panic's words, which can quote mail. Every background lane's round,
  each look at what is due in a durable queue, the sync (`sync_guarded`) and each account's flight and sync in it, a
  folder's sync as
  it opens, each folder's read of a first scan's older mail, IDLE's workers and its dispatcher run under
  `mm_kernel::errors::caught`, so a panic
  ends that round as a failure, is logged, comes down off its running flag, and the lane goes on. An account's flight
  is taken as a sync takes the account and lands however the sync ends, a round that panicked before it began too, so
  no account is left waiting on a sync that never ran. In a queue, each row's try is caught too, and one that panics
  is an attempt that failed: a change to the mail backs off with the class `Panic` and is given back at
  its last attempt; a send is judged by how far its row got (gone out: its bookkeeping is owed; its last bytes begun:
  it waits for a person; else it backs off as `send failed`). Neither keeps its row claimed until a restart, and the
  rest of its account's lane still goes.
- **A wake from sleep or a change of network** is the shell's to hear (the Mac app's `Waking`: NSWorkspace's wake,
  and an `NWPathMonitor` path whose interfaces or gateways changed, or that came back after none, a burst told once),
  and `CoreHost::woke` (`Host::woke`) what it tells the core: IDLE's workers let their connections go and open fresh
  ones at once (`Supervisor::renew`), the sync runs its round now, and so does the reading of a first scan's older
  mail, which the sleep may have cut short (in a host that only reads too, which reads that mail). Trouble that may
  pass starts afresh (`Syncing::woke`), so a sync that failed as the Mac went to sleep neither shows by its age on
  waking nor counts toward two in a row with the sync on waking. A connection waiting in IDLE is probed with TCP
  keepalive (after a minute quiet, every 15 seconds, lost after four unanswered), so one that died without a word fails
  in about two minutes rather than at IDLE's 24-minute renewal.

## Step 5: every client on the core's views and commands

Every list of mail and every change to mail goes through the contract, in the page and in the three native apps (#90).

- **The server holds the lists** (`mm_server::views`), each a `ListView` over a `RowSource` of `MessageRow`s. A list is
  taken in one of three ways. A real folder or every account's Inbox, as one row a conversation when grouped, and a
  search take their order whole as the view opens (`Lists::open_held`, `Search::order`) and read each window by those
  places, each row as it stands now (`Lists::held_rows`, `Search::placed`): mail that lands while a view is held moves
  none of its rows until the view hears of it, and a conversation new mail lands in keeps its place and shows what it
  holds now. The lists that aren't folders and the brief's are a person's few marked conversations, read whole
  (`Lists::marked`, `Digest::list`), so their rows are held as the list stood when the view opened or last heard a
  change. A window holding a row the list no longer has, asked before the view heard the change, is not found, and the
  shell opens the list again.
- **A row says the same in every shell**: the copy it is, its sender and whom it went to, its conversation's sums, what
  the AI's verdict asks, and how long ago it came in the person's zone (`when`), in place of which a row of Snoozed says
  when it wakes, one of Waiting what it waits on and one of Reply later that it is to be answered. `MessageRow::listed`
  makes them all, from the columns the Mailbox reads of a copy. A search's rows and the brief's are in an order of
  their own, so a shell marks them by no day.
- **An Inbox tab is a view of its own** (`only`), which holds just the rows that tab shows, with what each tab holds
  beside it. `keep` names the row open in the reader, and its conversation where it is read as one: a tab holds it where
  it stands though it no longer fits (read, or answered), so reading a mail in Unread doesn't pull it out from under
  you, and so does a search as it hears a change, so `is:unread` doesn't either.
- **A folder whose first reading goes on** opens again at each step the event stream says of it (`folder-synced`), as
  only an opening says how that went. One that failed is said and waits for a person's Retry: read again on the event,
  it would be read for as long as its server says no.
- **A window shows at most 500 rows** (`mm_app::MOST_SHOWN`, which the native shells ask of the core), and a view's
  number is counted from a place each run draws at random, so one a page kept from before the server started again is
  not found rather than naming another list's view.
- **The page** (`features/mailbox/listView.ts`, `data.ts`) draws the rows its view holds, with spacers for the rest at
  the rows' measured height, and says as it scrolls which rows are on screen (`useHeldScroll`, by each row's place in
  `data-at`), once a frame; it keeps the row on screen where it stood as rows come and go above it and as what stands over
  them grows, but at its very top, where what lands shows. When the event
  stream says mail changed (`app/realtime.ts`), or the page changed some itself, each list on screen has its view hear
  it (`listsChanged`); what changed while nobody was looking at the tab is read again once it is back. It keeps a view a
  list, eight at most. Its verbs are `features/mailbox/actions.ts`, and what a command does to its rows is shown ahead
  of the lists (`ahead.ts`), never written into what a view sent, which would leave the page and the view apart: from
  the click a filed row is left out and a marked one marked, until its list has been read by a reading begun after the
  answer, which says how the row stands. A row selected with `x` goes on with its conversation, whose row is another
  message's once mail comes in it (`rows.ts`'s `sameRow`): it stays selected, and a verb takes it as it stands then.
- **The Mac, the iPhone and the iPad** hold every list in one model (`shells/apple`'s `MailListModel`), over one seam to
  the core (`CoreCalls`), which a test answers in its place. The table says which rows show (`setVisible`), the model
  asks the view for them, and rows a person files are left out from the click until the list read after the core's
  answer says how they stand (`leave`, `stay`). Select All reads at once the rows it doesn't hold, from the window's own
  view, so each mark is the message shown at its place (`Mailbox.readMarks`, `MailListModel.reading`), and stays it as
  the list changes, or its conversation, as on the page (`Mailbox.goOnWithConversations`); a verb asked meanwhile takes
  what was marked as it was asked (`Mailbox.targets`). The Mac's lanes read the first 200 rows of theirs and 200 more
  when asked, and keep all they read (`Lists.read`).
- **Android** holds its list the same way (`MailListModel.kt`), for the mailbox over `CoreHost` and for the demo over a
  `Session`. Its rows leave at the tap too, until the list has heard since the answer (`leave`, `answered`), and a mark
  shows in the reader at once.
- **The conversation open is no view**: it is a few dozen messages with no window, read again whole through
  `/api/thread` as mail changes, by the page (`realtime.ts`'s `mail`) and the Mac app (`Mailbox.heard`,
  `ConversationModel.readAgain`). It opens on its latest message, which stays open where it is; what comes after goes
  under it, closed and unread until it is opened, though your own reply comes open on the page. A message a person has
  open stays when the server has it no more, filed or deleted on another device (`members.ts`'s `readOn`,
  `ConversationModel.readOn`), and so does all of it when the server has none left or can't be asked; a draft sent or
  thrown away goes (`draft`). Its row in the list is its latest message there, so mail that arrives in it makes that row
  another message's: the shell goes on by that message, in the folder it was opened in, and the reader keeps what it
  shows (`useMailbox`'s `follow`, `Mailbox.goOnWithConversations`). Mail that joins it to another conversation takes its
  id: asked with a message of it (`key`), the route answers it under the id it has now, and the shell goes on under
  that. On the Mac a reply being written in the reader's box, or closed there with its words kept since the conversation
  was opened, keeps the message it answers whatever comes (`Composing.answering`).

## The six questions

1. **Does a SQLCipher file written natively open unchanged in the browser?** Not as written: native builds use a
   write-ahead log, which the browser's VFS (no shared memory) cannot open. The same file in rollback-journal mode
   opens byte for byte. It blocks nothing: the browser is a cache filled over JMAP, never handed a native file.
2. **Which JMAP library compiles cleanly to WebAssembly?** io-jmap 0.7.0, with no shims, for about 122 KB Brotli.
   jmap-client 0.4.3 does not: it calls reqwest builder methods that exist only natively.
3. **What does a crossing cost, and does BoltFFI do better?** UniFFI 0.32.2: a call about 3.5 ns, a 50-row batch
   80 to 93 µs (Mac). BoltFFI carries the batch about 11 times faster (about 8 µs), but its Swift fails Swift 6's
   concurrency checks and its classes are not `Sendable`. Both are about 1% of a frame, so UniFFI stays. Phones are
   unmeasured.
4. **How large is the core per architecture?** On Apple, 1.61 MB added to a stripped app (SQLCipher's C is 1.09 MB
   of it); 3.7 MB with TLS (rustls, aws-lc) and OpenPGP key parsing; 5.0 MB with a full OpenPGP round trip. The
   WebAssembly is 1.61 MB raw, 0.51 MB Brotli. Android's per-ABI sizes and the Windows and Linux binaries come from
   CI's run summaries.
5. **How much memory does a system web view use for one HTML message?** On the Mac, WKWebView starts about 24 MB of
   WebContent, 5.6 MB of Networking and 16 MB of GPU process for one 50 KB message. iOS, Android's WebView,
   WebView2 and WebKitGTK are unmeasured.
6. **Does Stalwart let a browser in from one named origin, or only any origin?** Only any origin: its permissive
   CORS answers `*`. One named origin works only through static response headers, which cannot serve two origins.

CI runs a check that each list opens and scrolls: Chromium jumps nine tenths down, the desktop app scrolls itself
(`just desktop smoke`) on macOS, Windows and Linux, the Apple app does on the Mac and in an iPhone simulator
(`just apple smoke`), and Android's instrumented test jumps to row 90,000 and the last on an emulator. Each waits for
mail in the rows it lands on, not just for the scroll. Before its first rows the Apple app says each stage of its
mailbox's opening (`stage=starting`, `making_mailbox`, `open`, each with its time since launch), and quits saying why
when the mailbox fails or no rows come in four minutes (`OpeningWatch`), so a run cut short says how far it got. When
the iPhone app never shows that mail, the check keeps the simulator's log of the app and any crash report from the run
in `shells/apple/build/smoke`, and CI prints them.

## Commands

```bash
just core-verify          # the core: format, clippy as errors, every test
just budgets              # the core against budgets.toml
just gen-bindings         # Swift and Kotlin bindings from the core
just gen-api              # the page's API types, its limits, and the contract's TypeScript
just apple build|test|run|smoke|measure|icon|release|release-check
just android build|test|sizes
just web build|dev|test|check|measure
just desktop build|dev|check|smoke|measure
```

`just verify` runs `core-verify`. The workflow `.github/workflows/clients.yml` builds every shell and writes what
it measured into each run's summary.

The Mac app ships as a .dmg on a GitHub release and updates itself through Sparkle: [releasing.md](releasing.md).

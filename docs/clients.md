# Clients

MailMind's clients are one Rust library and a shell per platform. The design is the "MailMind client
architecture" document; this page says what is built, how the pieces talk, and what each step found.

| Where | What it is | Read |
| --- | --- | --- |
| `core/` | The Rust core: the encrypted store, the contract (`Session`, `ListView`), its carriers | [core/CLAUDE.md](../core/CLAUDE.md) |
| `shells/apple/` | SwiftUI for iPhone, iPad and Mac, over UniFFI's Swift | [shells/apple/CLAUDE.md](../shells/apple/CLAUDE.md) |
| `shells/android/` | Compose, over UniFFI's Kotlin | [shells/android/CLAUDE.md](../shells/android/CLAUDE.md) |
| `shells/web/` | React, over the core compiled to WebAssembly in a dedicated worker | [shells/web/CLAUDE.md](../shells/web/CLAUDE.md) |
| `shells/desktop/` | Tauri around the web shell's page, over the core running natively | [shells/desktop/CLAUDE.md](../shells/desktop/CLAUDE.md) |
| `budgets.toml` | The limits every client is held to, and what was measured | |

What runs today is the core's server, `mailmind-server` (`core/crates/mm-server`), with the page in `web/`, and the
Mac app, which runs the same app in its own process (`mm-host`). Both make and upgrade the same encrypted file (a raw
32-byte key, SQLCipher 4's defaults; [migrations.md](migrations.md)).

## One contract, three carriers

Everything two platforms would have to agree on lives in the core, and a shell only shows what the core sends.
The contract is `mm_app`'s, and it reaches a shell one of three ways:

- **UniFFI** (`core/crates/mm-ffi`) for Swift and Kotlin. `just gen-bindings` writes both; CI fails when the
  committed bindings differ from the core.
- **JSON lines** (`mm_app::wire`) for the browser's worker (`mm-wasm`), the desktop's Tauri channel and the daemon
  (`mm-daemon`). Their TypeScript comes from the core through ts-rs (`just web gen`).
- A contract change starts in `mm-app`, then reaches every carrier in the same change.

The page's lists held as views over HTTP (`/api/view/*`, [step 5](#step-5-the-page-on-the-cores-views)) carry the
contract's windowing (`ListView`) and its rows (`MessageRow`, typed in the page by the same ts-rs types,
`web/src/lib/core.ts`), so a field added to `MessageRow` reaches the page as it reaches the other shells. They are not
yet a carrier of their own: the page asks the routes, not `wire`'s requests, and the schema document says the same
row (`ViewRow`), which `web/src/lib/core.test.ts` holds to `MessageRow`.
The page's commands go the same way (`/api/command/*`): the contract's `Command`, typed in the page by the same ts-rs
types, which the server runs, over HTTP; `web/src/lib/core.test.ts` holds each command's body to the one its route's
schema says. A session over a store alone reaches no mail server, so neither `wire` nor `mm-ffi` carries a command yet.

The Mac, iPhone, iPad and Android apps run the mail engine in their own process. `mm-host` runs `mm-server`'s `App`, and
`mm-ffi`'s `CoreHost` hands Swift the response and event stream. The native mailbox and reader call the mail routes
through the same perimeter as the served app, with Swift types written from the routes' schemas
(`just apple gen-api`; `just verify` fails when they are stale). Android calls the same routes through Kotlin
bindings and supplies an Android Keystore-backed credential store. See [the Android shell](../shells/android/CLAUDE.md)
for its available workflows and test commands.

## How a list works

A shell opens a list with a query and says which rows are visible; the core answers with batches.

- `set_visible(first, count)` is all a shell sends. The core holds a range from one page (50 rows) before the
  visible rows to one page after, and sends only the rows newly inside it, so scrolling within a page sends nothing.
- Each `ViewBatch` names the held range. The shell keeps the rows inside it and drops the rest, so its memory does
  not grow with the mailbox.
- Calls coalesce: while a batch is being made, only the newest window is kept, and a jump never serves the windows
  it passed through.
- Rows carry the message key (`message_identity.key`), never a row number. Refusals are values whose words never
  hold a person's data.
- Native shells serve views on a thread of the core's own (`workers: 1`); a batch reaches the shell's UI thread
  through its observer. The browser's worker has one thread, and serves views on it (`workers: 0`).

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
  threads) and answers its value as JSON or its refusal as a problem document. A use case that meets a port
  the program hasn't bound (`mm_kernel::errors::NOT_YET`) answers `answer::not_yet`, a 501.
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
  the durable queues' passes, the sync (`sync_guarded`) and each account's flight and sync in it, a folder's sync as
  it opens, each folder's read of a first scan's older mail, IDLE's workers and its dispatcher run under
  `mm_kernel::errors::caught`, so a panic
  ends that round as a failure, is logged, comes down off its running flag, and the lane goes on. An account's flight
  is taken as a sync takes the account and lands however the sync ends, a round that panicked before it began too, so
  no account is left waiting on a sync that never ran. Within a queue's pass, each row's try is caught too, and one
  that panics is an attempt that failed: a change to the mail backs off with the class `Panic` and is given back at
  its last attempt; a send is judged by how far its row got (gone out: its bookkeeping is owed; its last bytes begun:
  it waits for a person; else it backs off as `send failed`), and its account's outbox lane is freed however the
  lane's thread ends. Neither keeps its row claimed until a restart, and the rest of the pass still goes.
- **A wake from sleep or a change of network** is the shell's to hear (the Mac app's `Waking`: NSWorkspace's wake,
  and an `NWPathMonitor` path whose interfaces or gateways changed, or that came back after none, a burst told once),
  and `CoreHost::woke` (`Host::woke`) what it tells the core: IDLE's workers let their connections go and open fresh
  ones at once (`Supervisor::renew`), the sync runs its round now, and so does the reading of a first scan's older
  mail, which the sleep may have cut short (in a host that only reads too, which reads that mail). Trouble that may
  pass starts afresh (`Syncing::woke`), so a sync that failed as the Mac went to sleep neither shows by its age on
  waking nor counts toward two in a row with the sync on waking. A connection waiting in IDLE is probed with TCP
  keepalive (after a minute quiet, every 15 seconds, lost after four unanswered), so one that died without a word fails
  in about two minutes rather than at IDLE's 24-minute renewal.

## Step 5: the page on the core's views

The page moves from asking routes to holding the core's views and sending its commands, screen by screen, starting
with the message list (#90).
What is built:

- **A view reads its rows from a source.** `mm_app::ListView` is generic over its rows and reads them through a
  `RowSource`: a session's own list from the store, in the order it took as it opened, or one a program binds itself,
  made with `ListView::serving`, which serves each window on the caller's thread before `set_visible` returns. The
  windows are the same everywhere: the rows shown and a page of 50 on each side held, only what the shell lacks sent.
- **A view hears its list change and sends only what moved.** `ListView::changed` gives a view its list as it stands
  now (its total and a new source); the view reads again the rows it holds, at the places of the window last shown,
  and its batch's `moved` names the runs of rows the shell holds that the list still holds as they were, each from its
  old place to its new one, with only the rows the shell lacks now in `ranges`. The shell keeps those runs at their
  new places and lets go of every other row it held. A list as it was sends nothing; one whose rows can't be read is
  a refusal, and the view stays as it was. A view keeps the rows the shell holds to compare them, and a session's lists
  are never told they changed, so `mm-ffi` carries no `moved`.
- **The server holds the page's lists as views** (`mm_server::views`): one account's real folder, or every account's
  Inbox as one, as one row a conversation when grouped. `POST /api/view/open` opens one (the rows it has, how its
  folder's sync went as it opened, and the first window's batch when the body names one), `/api/view/visible` answers a
  window with the rows the page lacks (null when it lacks none), and `/api/view/close` lets one go. The rows are the
  Mailbox's own (`Lists::open_held`, `Lists::held_rows`), the rows `/api/messages` and `/api/inboxes` list, each as
  the contract's row: `ListView<MessageRow>`, made by `MessageRow::listed` from the columns the Mailbox reads of a copy
  and its verdict, with how long ago it came in the person's zone (`when`). A session's own lists make their rows the
  same way, from the same columns (`mm_store::Store::rows`), with `when` left to the shell, which knows the clock. So
  a row says the same in every shell: the copy it is, its sender and whom it went to, its conversation's sums and
  what the AI's verdict asks. A view takes its list's order as it opens, as a session's own
  list does (`mm_mailbox::ports::Order`: each copy, or each conversation by its account and thread), and reads each
  window by those places, each row as it stands now: mail that lands while it is held moves none of its rows until the
  view hears of it, and a conversation new mail lands in keeps its place and shows what it holds now.
  `/api/view/changed` has a view hear that its list may have changed: it takes the list's order again
  (`Lists::held_order`) and answers what moved (`ListView::changed`), null where nothing did, and a tab's `counts` as
  they are now. That goes in the request's answer rather than on the event stream, whose events carry ids and counts
  only. A window holding a row the list no longer has (filed off, or its whole conversation, or a conversation new
  mail joined to another, which goes on under the other's thread), asked before the view heard the change, is not
  found, and the page opens the list again at that window.
  Each App (each webmail person's) holds the last 16 views opened,
  and a window shows at most 500 rows. A view's id is counted from a place each run draws at random, so an id a page
  kept from before the server started again is not found rather than naming another list's view.
- **Every other list the page shows is a view too** (`mm_server::views::Of`), its rows `MessageRow` as a folder's are.
  The views that aren't folders (`list` `snoozed`, `muted`, `waiting` or `replylater`, over `account` or every
  account) and the brief's lists (`list` `brief`: `needs_you`, `safe_to_file`, or a `topic` by its `label`, whose
  copies the server reads from the brief as it is kept, asking the AI nothing) are a person's few marked
  conversations, read whole as their routes read them (`Lists::marked`, `Digest::list`): their rows are held as the
  list stood when the view opened or last heard a change. A row of Snoozed says when it wakes in place of when it came
  (`when`), one of Waiting what it waits on and one of Reply later that it is to be replied to later, as their routes'
  rows say; one of Muted, Waiting or Reply later stands for its whole conversation, by its latest message, as a muted
  one reads as read. A search (`list` `search`, with `q`, `scope`, `account`, `thread` and `lane` as `/api/search`
  reads them) takes its order whole as a folder does (`Search::order`, each result's copy by its row number, which
  stays in the core) and reads each window by those places as the search still finds them (`Search::placed`), each
  result the row a folder would list of its copy (`MessageRow::found`): a window holding a result filed off, or no
  longer what it asks for, is not found until the view hears the change. A search the index won't read is refused in
  its own words, which the page shows where its results would be. A search's rows and the brief's are in an order of
  their own, so the page marks them by no day (`listView.byDate`), and a search counts every result its view holds.
- **An Inbox tab is a view of its own.** `/api/view/open` takes `only` (`everything`, `needs_you` or `unread`), and the
  view holds just the rows that tab shows, in the list's order, with `counts` of what each tab holds as it opens. `keep`
  names the copy open in the reader: a tab holds it where it stands in the list though it no longer fits (read, or
  answered), so reading a mail in Unread doesn't pull it out from under you. A search holds it too as it hears a change
  (`search::holding`), where it stood among the results the view last had, so `is:unread` doesn't either.
- **The page holds only what its view holds** (`features/mailbox/listView.ts`, `data.ts`), every list alike: no list
  is read a page at a time through its route any more. `MessageList`, and the Feed and
  the Paper Trail (`features/discovery/Lanes.tsx`), draw the rows the view holds, with spacers for the rest at the rows'
  measured height, and as they scroll say which rows are on screen (`useHeldScroll`, on `onScreen`, by each row's place
  in `data-at`), once a frame. The view answers with the rows the page lacks
  and how much it now holds; the page lets go of the rest, and keeps the row on screen where it stood as rows come
  and go above it. One window is asked at a time, and of those asked meanwhile only the last. A view the server let go,
  or a batch that would leave the page lacking rows the view thinks it has, opens the list again at the window shown.
  j and k walk the rows held (starting from the first on screen), the reader's "N of M" and the list's count are the
  view's, a mark outlives its row leaving the page (`actions.markedRow`), and the tabs' counts are the view's. The
  page keeps a view a list, eight at most.
- **The page hears a change through its view** (`data.ts`'s `listsChanged`). When the event stream says mail changed
  (`app/realtime.ts`), or the page changed mail itself (`actions.readAgain`), a held list on screen asks its view to
  hear it (`hearChange`), in turn with the windows it asks, and takes what moved (`listView.taken`): the row on screen,
  the reader's place and the marks stay with their rows as places shift. An Inbox tab tells its view the copy open in
  the reader now (`keep`), which it holds where it stands. A list whose view is gone, or whose change no longer lines
  up with what the page holds, opens again at the window shown; so does one still reading its folder (opened again, it
  says how that went), every list while nobody is looking at the tab, once the tab is back, and every list once an
  action of the page's went only in part (a request failed, read only refused it, some messages stayed), as the view
  hears only what the server moved and would leave the rows as the page took them off or marked them. A draft saved, a
  message sent and the Outbox's retry or discard are heard as any change is, since the server stores what it files
  before it says so ([docs/writes-and-undo.md](writes-and-undo.md)): the draft's new copy, the sent one and a move put
  back. A list whose folder couldn't be read opens again for a person's own change (`listsChanged`'s `asked`), which
  tries the read once more, and never for the stream's word.
- **The page changes mail through the contract's commands** (`mm_app::Command`, `features/mailbox/actions.ts`). A
  command names mail as a shell holds it: a copy by its key, folder and uid (`Copy`), a row as a copy and whether it
  stands for its conversation (`Marked`), a conversation by its account and thread, or by a copy of one of its messages
  where the shell shows the message alone (`Conversation`). `file` files rows by a verb as one (`Filing`: archive,
  trash or junk, which takes a row's own message alone), `move` takes them to a folder a person picked, `flag` sets a
  mark on a copy or takes it off (`Flag`: seen or flagged), and `snooze` and `unsnooze` hide mail until a preset or a
  time and wake it, about a conversation or copies (`Snoozed`, `When`). `mute` and `unmute` silence a conversation and
  let it speak, `reply_later` puts it in that stack or takes it off (`on`), and `dismiss_follow_up` waits on it no
  more. `undo` takes back what an undo group named, or with none the last thing done that can be undone: filing,
  moving, a snooze or a mute, whatever was done since that can't (a mark, waking, unmuting, Reply later, a follow-up
  dismissed). By the id the tray names a change by, `retry_change` asks again for one that was given up on (its `state`
  is `error`; one still waiting is asked again on its own, and is a 404 here), and `discard_change` drops any its
  server hasn't taken. The page sends each to `/api/command/<command>` (`actions.ts`'s `command`, which takes a
  `Command`), its body the command's other fields as the contract writes them, and the server runs it
  (`routes::commands::run`): filing, marks and the tray's changes through the Mailbox's filing, so through
  `MailCommands` and its gates, an Undo through its undo stack, and a snooze or what a conversation is to a person
  through Attention's, answering what the use case answers: filing, moving and a retry once the change is accepted, an
  Undo once it was carried out, with what went back and what didn't, and a discard once the change is withdrawn. One
  row, or the conversation it stands for, is a `file` or `move` of one row (`Filing::file_many`, `Filing::move_many`),
  so one message and marked rows go the same way. The contract's closed sets are the use cases' (`FILING_VERBS`,
  `FLAG_NAMES`, `PRESETS`), which a test holds them to. The routes the page asked before (`/api/archive`,
  `/api/thread/*`, `/api/bulk/*`, `/api/seen`, `/api/flag`, `/api/snooze`, `/api/mute`, `/api/replylater`, `/api/undo`,
  `/api/pending/retry` and the rest) stay, for the Mac and Android apps.
- **The conversation open is read again as mail changes**, whole, through `/api/thread`: it is a few dozen messages,
  not a list with a window, so it is no view. The page reads it on every event that says mail changed (`realtime.ts`'s
  `mail`), and so does the Mac app (`Mailbox.heard`, `ConversationModel.readAgain`). It opens on its latest message,
  which stays open where it is; what comes after goes under it, closed and unread until it is opened, though your own
  reply comes open on the page. A message a person has open stays when the server has it no more, filed or deleted on
  another device (`members.ts`'s `readOn`, `ConversationModel.readOn`), and so does all of it when the server has none
  left or can't be asked; a draft sent or thrown away goes (`draft`). Its row in the list is its latest message there,
  so mail that arrives in it makes that row another message's: the shell goes on by that message, in the folder it was
  opened in, and the reader keeps what it shows (`useMailbox`'s `follow`, `Mailbox.goOnWithConversation`). A tab holds
  the conversation's row in that folder whichever message it shows, as the shell names the conversation beside the copy
  open (`keep`'s `account` and `thread`; `Tab::applied`); a message open alone holds its own row only. Mail that joins
  it to another conversation takes its id: asked with a message of it (`key`), the route answers it under the id it has
  now, and the shell goes on under that. On the Mac a reply being written in the reader's box, or closed there with its
  words kept since the conversation was opened, keeps the message it answers whatever comes (`Composing.answering`).
- **The Mac app's window holds its lists as views too** (`shells/apple`'s `MailListModel`, over a `ListViewLink` that
  `Lists.held` and `Lists.view` make for a place). A folder, All inboxes, the views that aren't folders and a search
  each open a view (`Mailbox.held`), an Inbox tab one of its own (`InboxTab.only`), naming the copy open in the reader
  (`keep`), and the tabs' counts, the list's count and the reader's "N of M" are the view's (`ListFacts`). The table
  says which rows show (`setVisible`) and the model asks the view for them, one request at a time and of those wanted
  meanwhile only the last, holding the rows near the screen by their places. A change heard (`refresh`) takes what
  moved (`ViewBatch.moved`) with the rows the File verb took off at the click still left out until the answer read
  after the server's says how they stand (`leave`, `stay`); a view gone, or a batch that would leave rows missing,
  opens the list again at the window shown, as an account added or removed does (`reopen`), and so does Retry under a
  list or a sync that failed (`retry`), as the page's does, since only an open starts the folder's sync. A draft
  saved, by the person or a program, or a message sent is heard (`Mailbox.mailWritten`, and `reconcile`), as the
  page's is. Select All reads the rows it doesn't hold from the window's own view in its turn, at most 500 rows a
  request, so each is the row shown at its place, and then shows the view the screen again (`MailListModel.read`).
  The lanes and the brief's lists are still read whole (`Lists.hits`), and the window's verbs still ask the routes.

What is left is ROADMAP's: the page's rows are `MessageRow`, but they reach it over its routes rather than through a
carrier of the contract's (`wire`), its commands go over HTTP rather than through one either, and the other screens
still go through their routes.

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
just apple build|test|run|smoke|measure|icon|release|release-check
just android build|test|sizes
just web build|dev|test|check|measure|gen
just desktop build|dev|check|smoke|measure
```

`just verify` runs `core-verify`. The workflow `.github/workflows/clients.yml` builds every shell and writes what
it measured into each run's summary.

The Mac app ships as a .dmg on a GitHub release and updates itself through Sparkle: [releasing.md](releasing.md).

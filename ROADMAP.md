# MailMind — Roadmap

Only outstanding work is listed, re-verified against the tree on 2026-11-14: shipped behaviour is
described in the README and in the code itself, not here. The app is the React one in `web/src`, at `/`,
served by `mailmind-server` (`just run`), and the Mac app over the same core. Each item says what is still missing
there or on the server. The Rust core's items, the clients' and those on showing and sorting mail were added on
2026-11-13, from the tree; those the Python app's removal left were added on 2026-12-04.

Each item links its GitHub issue, which closes when the item leaves this list, and says which items it waits on; the
issues carry the same links. Items cite functions and symbols rather
than line numbers, which drift. Value and effort are relative to this codebase — S = an afternoon, M = a few days,
L = a week-plus.

## Search, rules and organization

- **PDF preview in the Document Hub** · low value · effort M · [#2](https://github.com/lanterno/mailmind/issues/2) — The Hub previews images in a frame whose sandbox allows nothing
  (`PREVIEW_POLICY` in `mm-server/src/routes/message.rs`). Chromium won't show a PDF in a sandboxed frame, and a same-origin one would break the
  security model, so a PDF needs a renderer of its own (pdf.js, say), as a new dependency, running with no origin.
- **Keep the sweep's stored preview true to marks changed elsewhere** · low value · effort S ·
  [#65](https://github.com/lanterno/mailmind/issues/65) — Once a first scan has read the Inbox whole, Sweep's preview
  and the Curate card count from the stored read and star marks (`ScannedInbox`, `StoredPlans`), which a sync reads
  again only for the newest 500 stored messages (`sync_plan::FLAG_REFRESH`) where the server has no CONDSTORE. Older
  mail read or starred in another client is counted on the wrong side; Confirm reads the server and moves only what is
  still read and unstarred there, so what it moves can differ from what the preview listed.

## Speed and the connection layer

- **Let the sync, the older-mail read, IDLE and the folder rail use the kept connection** · medium value · effort M ·
  [#54](https://github.com/lanterno/mailmind/issues/54) — Each account's kept connection (`mm_mailbox::kept`) serves
  only the jobs that hold its gate. The background sync, a folder's read of older mail, IDLE and the folder rail take
  no gate, so each still logs in for itself, and together they are most of an account's logins, which Proton Bridge's
  low cap feels most. Let them borrow the kept connection when it is free, or keep one of their own.
- **Read a smaller opening of older mail in a first scan** · medium value · effort S ·
  [#53](https://github.com/lanterno/mailmind/issues/53) — A first scan reads every message's first 64 KiB
  (`mm_mailbox::ingest::HEAD_BYTES`) for its preview, mail past 30 days too, which nothing summarizes unasked and whose
  preview needs far less. Read a smaller opening there, and leave the rest to the backfill or to opening it.
- **Set no backfill message aside when the login fails** · low value · effort S ·
  [#58](https://github.com/lanterno/mailmind/issues/58) — A backfill batch whose try ends unreachable sets each of its
  messages aside and sends each alone from then on (`body_backfill::connection_lost`), even when the login or the
  connection failed before any message was asked for. Rest the account then, and leave its messages as they were.
- **Enable CONDSTORE only for a job that needs it** · low value · effort S ·
  [#55](https://github.com/lanterno/mailmind/issues/55) — Every kept connection sends `ENABLE CONDSTORE` as it opens,
  where the server offers it (`mm_mailbox::kept`), whether or not a job lent it reads by MODSEQ.
- **Unselect a kept connection's folder between jobs** · low value · effort S ·
  [#57](https://github.com/lanterno/mailmind/issues/57) — A job lent the kept connection may not use the last job's
  folder, but nothing sends `UNSELECT`, so the server keeps it selected. Send it where offered (RFC 3691), never `CLOSE`.
- **Cut the round trips the IMAP counts found** · medium value · effort S ·
  [#69](https://github.com/lanterno/mailmind/issues/69) — `budgets.toml`'s `[counts]` show a move searching the target
  for the UID its `COPYUID` already gave, a reply listing every folder before its `APPEND` to Sent, and a kept
  connection selecting the Inbox it already has. Lower each limit as its count comes down.
- **Answer a move once it is accepted, not once the mail server has answered** · medium value · effort M ·
  [#80](https://github.com/lanterno/mailmind/issues/80) — a move's POST accepts the command, which hides the row, then
  tries it on the account's gate inside the request (`mm_mailbox::commands::submit`), so the words and the Undo offer
  wait for the mail server, and so does the next message's body when it is read over the same gate. Answer once
  accepted and tell the outcome through the events the clients read.
- **A new database's key refused once on CI's Linux** · low value · effort S ·
  [#70](https://github.com/lanterno/mailmind/issues/70) — `Store::open` on a new file failed with SQLCipher's catch-all
  keying error once, with four other tests keying databases beside it. Find what can fail when several connections are
  keyed at once, since the app opens several as it starts.
- **Log the kept connections out on Ctrl-C or SIGTERM** · low value · effort S ·
  [#56](https://github.com/lanterno/mailmind/issues/56) — `mailmind-server` logs them out as it stops serving, but has
  no signal handler, so a Ctrl-C or a SIGTERM ends it without the LOGOUTs. The Mac app's `Host::close` sends them.
- **Let the last jobs that wait for every account's gate take only their own** · medium value · effort S · [#3](https://github.com/lanterno/mailmind/issues/3) —
  A gate for each account is the Rust server's default (`environment::gate_per_account`), but two jobs still pass
  `EVERY_ACCOUNT`, which waits for every gate: a draft save whose old copy is in another account (`mm_compose::drafting`;
  it needs just the two accounts' gates, which the gates can't take yet), and an undo entry that names no account, as a
  snooze's does (`mm_mailbox::undo`), though undoing a snooze asks no server anything. #3 also asks that
  `MAILMIND_WORKERS` go, now that a gate for each account is the only server's default.

## The Rust core

The server is `core/crates/mm-server` ([docs/clients.md](docs/clients.md)); the Python app it replaced was removed on
2026-12-04, with its command line and the test suites that had it as their subject. What that left undone is here.

- **One adapter for each port** · low value · effort S · [#32](https://github.com/lanterno/mailmind/issues/32) — The areas ported side by side left doubles: three
  readers of the rule book (`Database::rules_document`, `RulesDocument`, the Curation store's `RuleBook`), three ways of
  reading a POST's fields (`body::Fields`, `posted`, `schema`), two adapters naming the accounts (`wiring::KnownAccounts`,
  `bound::Names`), two tallies of a sender (`StoredTally`, `ContactMail::card`), two writers of the undo stack
  (`blocks::push_undo`, `mailbox_commands`), and three integer readers beside `mm_kernel::parsed::as_int` (`query::as_int`,
  `body::as_int`, `schema::number`). Keep one of each.
- **Rough edges the port left** · low value · effort S · [#33](https://github.com/lanterno/mailmind/issues/33) — Discovery reads a folder's part
  from its name only (`bound::NamedRoles`), not from what LIST said; a domain that isn't ASCII is lowered and punycoded with
  no nameprep; a failed sync or reconcile's log line names no account, as a job's `last_error` does in `/api/debug/jobs`;
  a snooze commits twice, its undo entry in a block of its own;
  a login reads its password from the Keychain each time, not once for the process. Compose: an attached message/rfc822 is
  rewritten best-effort, encoded words a person typed
  are decoded only in UTF-8, ASCII or Latin-1, a few broken-MIME drafts reopen differently, and an original fetched to
  reply to isn't stored. Expiry: with no INTERNALDATE, a Date of `-0000` is read as UTC, not as local time. Two servers
  starting at once on a fresh machine can each make a database key, the second's replacing the first's in the Keychain
  (`database_version::made`). A password written in `mailmind.config.json` itself reads as no password, and nothing
  says the file holds a secret that should be moved out. A GentleMail account's connector keeps an unencrypted
  file of ids under `~/Library/Application Support/MailMind/GentleMail`, beside the rule that a person's data goes in the
  database. AI (#49): a batch's results, at a gateway whose URL has a path, are asked under the URL's path, not where
  `results_url` names them.
- **The rarer broken MIME parameters** · low value · effort M · [#48](https://github.com/lanterno/mailmind/issues/48) — A scan of the `name` and
  `filename` parameters found broken mail the core reads in ways worth a second look: a stray
  quote in an earlier parameter, a value or name starting with a tspecial, `*` or `\`, an apostrophe in an unquoted value,
  an unclosed comment in the type, and three two-byte boundary cases. Decide each by the RFCs and mail clients, and mend
  the core where its reading isn't the sound one.
- **Browser tests that fail now and then** · low value · effort S · [#50](https://github.com/lanterno/mailmind/issues/50) — Under
  `just test-browser`'s four browsers, archiving that opens the next message sometimes logs a 404, `g` then a letter
  sometimes hasn't changed the folder within 5 s, and `test_floats.py`'s send countdown once ran ahead of its test; each
  passes alone. Find the request that 404s and what each waits on, and have the page or the test wait on what it means,
  not on the clock.
- **The sanitizer's output in real browsers** · medium value · effort M · [#82](https://github.com/lanterno/mailmind/issues/82) — `mm-content/tests/sanitize.rs`
  holds the sanitizer's own cases, but nothing parses its output in Chromium or Firefox and parses it again (the
  mutation-XSS check), checks that sanitizing twice changes nothing, runs the 4,000 seeded inputs, or covers eight
  mutation cases that had no Rust sibling. The frame's sandbox stays the boundary; this is the defence behind it.
- **Hold `mm-imap` to a real IMAP server** · medium value · effort M · [#83](https://github.com/lanterno/mailmind/issues/83) — Nothing in `core/` runs `mm-imap`
  against Dovecot, and the fake IMAP server every suite uses (`tests/fakes/imap_server.py`) is held to no real server
  and to no tests of its own. Run both against Dovecot in Docker, on the same cases.
- **Security tests that went with the Python suites** · medium value · effort M · [#84](https://github.com/lanterno/mailmind/issues/84) — No CR, LF or NUL in
  what goes to IMAP, and a LOGIN whose password holds a line break; no LOGIN or AUTH past a pin that doesn't match, and
  SMTP's own pin; every route walked with secrets planted in what fails; the cases on `/api/message/body.html` and the
  attachment preview's refusals; Bcc on every path; a plan token under two confirms at once and across a restart. An
  audit listed them: check each against `core/crates/*/tests` before writing it.
- **Reliability tests that went with the Python suites** · low value · effort M · [#85](https://github.com/lanterno/mailmind/issues/85) — The generative state
  machine over the change queue and Undo, an account whose server never answers not delaying another, and
  `mailmind-server` stopping cleanly on Ctrl-C.
- **Set an expiry rule from the page** · medium value · effort S · [#86](https://github.com/lanterno/mailmind/issues/86) — The hourly job applies each rule's
  shelf life and `GET /api/rules` lists them, but only the command line set one or previewed a round. No route writes
  `expire_hours` (`mm_curation::rulebook`): add the change to `POST /api/rules`, a preview, and the control in the
  rules drawer and the Mac app.
- **Maintenance the command line did** · low value · effort M · [#87](https://github.com/lanterno/mailmind/issues/87) — Nothing compacts the database file
  (`db compact`), regroups stored copies into conversations (`Threader::regroup` has no caller), moves every account's
  password into the Keychain at once, says whether each credential resolves without a sync, or shows AI spending by
  day as a table. Decide which are wanted, as subcommands of `mailmind-server` or in Settings.
- **What nothing holds the schema document to** · low value · effort M · [#88](https://github.com/lanterno/mailmind/issues/88) — `api/openapi.json` is kept by
  hand. The served suites hold each JSON answer they get to it (`tests/support/schema_document.py`), but not a request
  (the fields a POST's schema declares against those `mm-server/src/schema.rs` reads, a closed set beyond
  `test_http_closed_sets.py`), nor that the document's paths are the router's.
- **Comments and test names that still describe the Python app** · low value · effort M · [#89](https://github.com/lanterno/mailmind/issues/89) — About 900
  comment lines in `core/crates` name a Python module or say what Python did, and helpers are named for it
  (`python_str`, `python_float`). Reword them to say what the code does, a crate at a time.
- **Step 5: the page on the core's views** · high value · effort L · [#90](https://github.com/lanterno/mailmind/issues/90) — The page moves from routes to the core's views and
  commands (`mm-app`), screen by screen, starting with the message list.

## The clients

- **The clients workflow fails in two jobs** · medium value · effort S · [#91](https://github.com/lanterno/mailmind/issues/91) — `core` fails `cargo deny` on a
  yanked crate (`pin-project-lite` in `core/Cargo.lock`), and `apple` ends in a crash of the Swift compiler on the runner
  that the same build doesn't meet on a Mac here or in lane-b. Bump the crate, and find the closure or build setting the
  compiler trips on.
- **Measure the desktop app on Windows and Linux** · high value · effort S · [#12](https://github.com/lanterno/mailmind/issues/12) — CI shows only that their lists open and
  scroll (`just desktop smoke`). Measure launch, idle memory and frame times on the runners, add budgets for each to
  `budgets.toml`, and decide each platform's shell from them (see The desktop app).
- **“Always for this sender” in the page and on iPhone and iPad** · medium value · effort S · [#75](https://github.com/lanterno/mailmind/issues/75) — the server keeps the
  senders whose remote images always show (`POST /api/sender/images`) and says so of each message it opens
  (`MessageOpened.images_allowed`), and only the Mac reader offers it (`ImageSenders`, `TrustLine`). The page's reader
  (`Reader.tsx`, **Load images**) and the iPhone and iPad reader load one message's images at a time.
- **Snooze, mute and Done leave at the click on the Mac, and filing on iPhone and iPad** · medium value · effort S · [#79](https://github.com/lanterno/mailmind/issues/79) — the
  Mac's Archive, Delete, Junk and Move take their rows off and move the reader on at the click (`Mailbox.depart`,
  `MailListModel.leave`). Snooze, Mute and Reply Later's Done still wait for the server first (`Mailbox.leaving`), and
  so does `file` in the iPhone and iPad app (`MobileMail.swift`).
- **The kept image senders, in Settings** · low value · effort S · [#76](https://github.com/lanterno/mailmind/issues/76) — a sender is kept or let go from one of their
  messages alone: no route lists the `image_senders` document and Settings shows none.
- **A laid-out mail's own look in the page and on iPhone and iPad** · medium value · effort M · [#77](https://github.com/lanterno/mailmind/issues/77) — the Mac reader shows a
  mail its sender laid out on a white sheet in its own colours and type, wider, and drawn smaller when wider than the
  pane (`MailLook.isDesigned`, `FrameFit`). The page (`mailDoc.ts`) and the mobile reader keep one look and one measure.
- **Run the iPhone smoke check once** · medium value · effort S · [#14](https://github.com/lanterno/mailmind/issues/14) — `just apple smoke` scrolls the list in an iPhone
  simulator on CI's Mac, and has yet to complete there.
- **Real app identifiers** · medium value · effort S · [#15](https://github.com/lanterno/mailmind/issues/15) — `app.mailmind` is a placeholder on Android
  (`shells/android/app/build.gradle.kts`, the Kotlin package in `core/crates/mm-ffi/uniffi.toml`); the Apple app is
  `io.github.lanterno.mailmind`. Android's needs the domain and the entity the store listings will name (#27).
- **Sign in with Google and Microsoft** · high value · effort L · [#47](https://github.com/lanterno/mailmind/issues/47) — Sign in in the browser, as Spark
  does, in place of an App Password: OAuth for an installed app, the token in the Keychain, XOAUTH2 in `mm-imap` and
  `mm-smtp`. Microsoft can come first; Google waits on the owner: a Cloud project, restricted-scope verification for
  `https://mail.google.com/` (and perhaps the Gmail API in place of IMAP), and possibly a yearly security assessment.
- **A removed account's mail stays in the backups** · medium value · effort S ·
  [#60](https://github.com/lanterno/mailmind/issues/60) — Removing an account can delete its mail from the database,
  but `backups/` keeps it: the copy before each upgrade until newer ones replace it (the newest three are kept), and a
  copy Start Fresh moved aside until it is deleted, since nothing prunes those. Take it out of them too, or say in
  Settings that they keep it, and until when.
- **Warn of every draft not yet on its server when an account is removed** · low value · effort S ·
  [#62](https://github.com/lanterno/mailmind/issues/62) — The Mac app's Remove dialog counts unsent mail from the outbox
  tray (`Unsent.read`), which lists a draft only once its push is overdue (`WAITING_AFTER`), so a draft saved in the
  last minute or so, an autosave's push not yet due (`PUSH_EVERY`), goes with the account's mail unwarned.
- **Say what a partial Undo leaves for a full run** · low value · effort S ·
  [#61](https://github.com/lanterno/mailmind/issues/61) — In read only, an Undo of a group that only partly goes back
  answers 200 with `reversed` and `failed` (`mm_mailbox::undo`'s `reverse_entry`, `mailmind.platform.undo`), not the
  read-only 409, and the clients then suggest pressing z again, which read only refuses every time. Say how many wait
  for a full run, and have the page and the Mac app say so.
- **Let Start Fresh get past a Keychain item that isn't a key** · low value · effort S ·
  [#63](https://github.com/lanterno/mailmind/issues/63) — A start whose Keychain item for the database's key isn't one
  offers Start Fresh (`database_version`'s `NOT_A_KEY`), which moves the database aside but leaves the item, so the next
  start reads the same item and refuses the same way.
- **Tell launch failures apart by a kind, not by words** · low value · effort S ·
  [#64](https://github.com/lanterno/mailmind/issues/64) — The Mac app's `LaunchFailure` offers Start Fresh and Try Again
  by looking for phrases in the core's English sentence (`startsFresh`, `triesAgain`), so a change of wording changes
  its buttons. Have the host's start failure carry a kind through `mm-ffi`.
- **Tauri's accepted advisories** · medium value · effort S · [#16](https://github.com/lanterno/mailmind/issues/16) — `shells/desktop/src-tauri/osv-scanner.toml` ignores seven
  until 2027-02-12. Upgrade past them, or look at each again, before then.

## Showing and sorting mail

- **Where the reader still differs from a browser** · low value · effort M · [#37](https://github.com/lanterno/mailmind/issues/37) — `mm_content::sanitize`
  shows what a browser shows of the elements it drops, but stays short of it where that was safer: an `<object>` of an
  image type or with file: or ftp: data, HTML inside an svg or math integration point (`foreignObject`, `desc`, `title`,
  `annotation-xml`), `<applet>`'s content, a closed `<xml>`'s text, and a nested form a browser leaves open
  (`<form>a<div>b<form>c</form>d</div>e</form>f` shows `f`, Chromium `ef`). It shows more than a browser of `<video>` and
  `<audio>` content and of `<noembed>` and `<noframes>` text; an ancestor's end tag never ends a dropped element
  (`<div><svg></div>after` loses `after`); `</br>` isn't a line break; and an unwrapped element loses its `class` and
  `id`. A snippet still leaves out `<noscript>` text the reader now shows (`mime/fields.rs`).
- **Reclassify mail sorted under the old patterns** · medium value · effort S · [#20](https://github.com/lanterno/mailmind/issues/20) — the core's classifier
  (`mm_curation::classifier`) no longer matches its patterns inside longer words, but mail sorted before keeps its bucket:
  only rows a rule covers are sorted again.
- **A lone surrogate in a sender's name** · low value · effort S · [#21](https://github.com/lanterno/mailmind/issues/21) — the core reads one as U+FFFD,
  so two addresses that differ only there match one rule. No Rust string holds one: the question is whether the core
  should compare such addresses as the bytes the server sent.
- **Say when each snooze preset wakes** · low value · effort S · [#45](https://github.com/lanterno/mailmind/issues/45) — Meadow's snooze menu shows
  each preset's time beneath it. Only the server and the core work those times out (`wake_time`), and no route returns
  them, so the Mac app's chooser and the page's `SnoozeMenu` only name the presets: a route, or a field on one, that
  says each preset's time from the same function.
- **Simplify the search grammar** · low value · effort S · [#22](https://github.com/lanterno/mailmind/issues/22) — `mm_discovery` copies Python's quirks (its
  `fromisoformat`, a Unicode 16 case table) from when the two had to answer alike. Keep strict `before:` and
  `after:` dates and Rust's own Unicode.

## The desktop app

- **Proton Mail is the Mac app's, through Bridge** — decided on 2026-11-08. Proton offers IMAP only through its Bridge,
  which has to run on the same computer as the app, so only a desktop app can count on it: the Mac app reaches Proton
  through Bridge, with the `proton` account type, the `proton_bridge` credential and the loopback handling.
- **A native Mac app now; the web shell on Windows and Linux** — decided on 2026-11-14 ([#26](https://github.com/lanterno/mailmind/issues/26)),
  and that day the owner chose to build the native Mac app now, in place of shipping the Tauri build first. On the Mac
  the native list opens in 218 ms and idles at 28 MB, against 724 ms and 83.9 MB for the same page in Tauri. It runs
  the core in its own process and reaches it through the routes the page calls, answered in-process, so every use case
  is the one the served suites hold; step 5's views and commands can replace them screen by screen later. Its
  identifier is `io.github.lanterno.mailmind`; it is signed ad hoc until there is a Developer ID (#42), and updates
  through Sparkle from the repo's GitHub Releases. Windows and Linux keep the web shell unless their measurements (#12)
  miss a budget, with a GTK4 shell in Rust as Linux's fallback.
- **Developer ID signing and notarization** · medium value · effort S · [#42](https://github.com/lanterno/mailmind/issues/42) — Waits on the
  owner's paid Apple Developer account.
- **Leave the core's test world out of the Release build** · low value · effort S · [#72](https://github.com/lanterno/mailmind/issues/72) —
  `mm-host` depends on `mm-testworld` always, so every release carries its paused clock and `test_*` controls, which a
  person's run can't reach (no keychain stand-in, so no controls). Put it behind a cargo feature the Debug build,
  `mm-served` and the tests turn on, then add `TestClock` back to the words `Release/check.sh` refuses.
- **Enter App Password on the Sync card for a provider on its own domain** · low value · effort S · [#67](https://github.com/lanterno/mailmind/issues/67) —
  The card finds the provider by the address's domain, the core's test words by the IMAP host first: an iCloud or
  Yahoo account on a domain of its own gets Change Password… while its test asks for an app password.

## Open decisions

These are carried forward from the original phase plan because they need a call, not an
implementation.

- **How aggressively to prefetch folders** · [#23](https://github.com/lanterno/mailmind/issues/23) — on-demand sync bounds disk and first-sync cost, but
  unified-inbox-across-accounts and global search both want broader coverage.
- **Where the data directory lives by default** · [#24](https://github.com/lanterno/mailmind/issues/24) — `MAILMIND_HOME` names one, and unset it is the repo
  folder, where it has always been. Left for later on 2026-11-03.
- **Default remote-image policy** · [#25](https://github.com/lanterno/mailmind/issues/25) — block-by-default with per-message "Load images" and a sender a person names
  kept for always (`POST /api/sender/images`; current, and the privacy-preserving choice) vs. allowing images unasked
  for known/personal senders.
- **Which secret scanner, in CI and before a commit** · [#71](https://github.com/lanterno/mailmind/issues/71) — gitleaks,
  trufflehog, or GitHub's own secret scanning and push protection (free for a public repository, nothing added to the
  repo); each needs the fakes' made-up keys allowed first.
- **The client's licence, a legal entity, and who runs the push relay** · [#27](https://github.com/lanterno/mailmind/issues/27) — the architecture document's risks section
  recommends an answer for each. The push relay waits on the iPhone app; the other two on the first store listing.

## Next up

1. **What the Python app's removal left untested** (medium) — the sanitizer's output in real browsers
   ([#82](https://github.com/lanterno/mailmind/issues/82)), `mm-imap` against a real server ([#83](https://github.com/lanterno/mailmind/issues/83)) and the security cases ([#84](https://github.com/lanterno/mailmind/issues/84)), then a way to
   set an expiry rule ([#86](https://github.com/lanterno/mailmind/issues/86)).
2. **Developer ID signing** (medium) — the Mac app signed and notarized
   ([#42](https://github.com/lanterno/mailmind/issues/42)), which waits on the owner's Apple account.
3. **`just audit` fails on two new npm advisories** (small) — cross-spawn 7.0.6 and minimatch 10.2.6 in
   `web/package-lock.json`, both dev-only ([#78](https://github.com/lanterno/mailmind/issues/78)): bump cross-spawn, and
   bump or filter minimatch with its reason (`web/osv-scanner.toml`), so `just verify` runs to its end again.

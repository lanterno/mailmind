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
- **A move's try that yields to the next message's body, and the Mac and iPhone apps' words for a later refusal** ·
  low value · effort S · [#80](https://github.com/lanterno/mailmind/issues/80) — a move is answered once it is
  accepted and tried after (`Filing::try_accepted`), behind a body read already waiting for the account's gate
  (`Priority::AfterUser`). A body asked a moment after the answer, once the try has taken the free gate, still waits
  for the try's whole exchange with the server (`MailCommands::submit_after_answer`), which the page's prefetch of the
  next two bodies (`prefetchNext`) mostly hides: have the try yield to a person's read that comes just after it, and
  test that the body comes back first with the move's try held. A refusal then comes as `commands-changed` with
  `given_back: {op, why}`, which the page says in a toast (`givenBackWords`). The Mac app (`Verbs`' `comeBack`,
  `Composing`'s event loop) and the iPhone app (`MobileMail`) read their lists and the outbox panel again, which says
  why, but say nothing at the moment: have them say it as the page does.
- **A new database's key refused once on CI's Linux** · low value · effort S ·
  [#70](https://github.com/lanterno/mailmind/issues/70) — `Store::open` on a new file failed with SQLCipher's catch-all
  keying error once, with four other tests keying databases beside it. Find what can fail when several connections are
  keyed at once, since the app opens several as it starts.

## The Rust core

The server is `core/crates/mm-server` ([docs/clients.md](docs/clients.md)); the Python app it replaced was removed on
2026-12-04, with its command line and the test suites that had it as their subject. What that left undone is here.

- **One adapter for each port** · low value · effort S · [#32](https://github.com/lanterno/mailmind/issues/32) — The areas ported side by side left doubles: three
  readers of the rule book (`Database::rules_document`, `RulesDocument`, the Curation store's `RuleBook`), three ways of
  reading a POST's fields (`body::Fields`, `posted`, `schema`), two adapters naming the accounts (`wiring::KnownAccounts`,
  `bound::Names`), two tallies of a sender (`StoredTally`, `ContactMail::card`), two writers of the undo stack
  (`blocks::push_undo`, `mailbox_commands`), and three integer readers beside `mm_kernel::parsed::as_int` (`query::as_int`,
  `body::as_int`, `schema::number`). Keep one of each.
- **The rarer broken MIME parameters** · low value · effort M · [#48](https://github.com/lanterno/mailmind/issues/48) — A scan of the `name` and
  `filename` parameters found broken mail the core reads in ways worth a second look: a stray
  quote in an earlier parameter, a value or name starting with a tspecial, `*` or `\`, an apostrophe in an unquoted value,
  an unclosed comment in the type, and three two-byte boundary cases. Decide each by the RFCs and mail clients, and mend
  the core where its reading isn't the sound one. Then save and reopen a draft built over each (no draft is known to
  reopen differently yet).
- **Maintenance the command line did** · low value · effort S · [#87](https://github.com/lanterno/mailmind/issues/87) — Nothing moves every account's
  password into the Keychain at once, says whether each credential resolves without a sync, or shows AI spending by
  day as a table. Decide which are wanted, as subcommands of `mailmind-server` (as `db compact` and `db rethread`
  are) or in Settings.
- **What nothing holds the schema document to** · low value · effort M · [#88](https://github.com/lanterno/mailmind/issues/88) — `api/openapi.json` is kept by
  hand, and held to the router's paths, to each field's kind, to the names a route reads of a body or a query
  (`test_http_asked_names.py`) and to each JSON answer the served suites get. Not held yet: the fields of a list's items
  read raw (`Posted::list`, as `copies` in `routes/attention.rs`), and a nested field the walk gives no value.
- **Step 5: the page on the core's views** · high value · effort L · [#90](https://github.com/lanterno/mailmind/issues/90) — The page moves from routes to the core's views and
  commands (`mm-app`), screen by screen, starting with the message list.

## The clients

- **A keyboard-layout test fails now and then on CI's Mac** · low value · effort S · [#91](https://github.com/lanterno/mailmind/issues/91) —
  `ListKeysTests.testUnderANonLatinLayoutEachKeyIsTheOneItStandsOn` fails in some runs of the clients workflow's apple
  job (first on 29 November, two of three runs on 4 December) and passes on a Mac here. The job's "What each failing
  test found" step prints what the test found: read it off the next red run, then fix the test or the key handling.
- **Measure the desktop app on Windows and Linux** · high value · effort S · [#12](https://github.com/lanterno/mailmind/issues/12) — CI shows only that their lists open and
  scroll (`just desktop smoke`). Measure launch, idle memory and frame times on the runners, add budgets for each to
  `budgets.toml`, and decide each platform's shell from them (see The desktop app).
- **A laid-out mail's own look in the page and on iPhone and iPad** · medium value · effort M · [#77](https://github.com/lanterno/mailmind/issues/77) — the Mac reader shows a
  mail its sender laid out on a white sheet in its own colours and type, wider, and drawn smaller when wider than the
  pane (`MailLook.isDesigned`, `FrameFit`). The page (`mailDoc.ts`) and the mobile reader keep one look and one measure.
- **Run the iPhone smoke check once** · medium value · effort S · [#14](https://github.com/lanterno/mailmind/issues/14) — `just apple smoke` scrolls the list in an iPhone
  simulator on CI's Mac, and has yet to complete there.
- **Real app identifiers** · medium value · effort S · [#15](https://github.com/lanterno/mailmind/issues/15) — `app.mailmind` is a placeholder on Android
  (`shells/android/app/build.gradle.kts`, the Kotlin package in `core/crates/mm-ffi/uniffi.toml`); the Apple app is
  `io.github.lanterno.mailmind`. Android's needs the domain and the entity the store listings will name (#27).
- **Sign in with Google and Microsoft** · high value · effort L · [#47](https://github.com/lanterno/mailmind/issues/47) — Sign in in the browser, as Spark
  does, in place of an App Password: OAuth for an installed app and the token in the Keychain. `mm-imap` and `mm-smtp`
  already log in with a token, by OAUTHBEARER or XOAUTH2, as the webmail does. Microsoft can come first; Google waits
  on the owner: a Cloud project, restricted-scope verification for `https://mail.google.com/` (and perhaps the Gmail API
  in place of IMAP), and possibly a yearly security assessment.
- **A removed account's mail stays in the backups** · medium value · effort S ·
  [#60](https://github.com/lanterno/mailmind/issues/60) — Removing an account can delete its mail from the database,
  but `backups/` keeps it: the copy before each upgrade until newer ones replace it (the newest three are kept), and a
  copy Start Fresh moved aside until it is deleted, since nothing prunes those. Take it out of them too, or say in
  Settings that they keep it, and until when.
- **Tauri's accepted advisories** · medium value · effort S · [#16](https://github.com/lanterno/mailmind/issues/16) — `shells/desktop/src-tauri/osv-scanner.toml` ignores eight
  until 2027-02-12 (chrono's until 2027-02-24). Tauri 2.11.6 is the newest 2.x and settles none of them; they go with
  webkit2gtk 2.0 and GTK 3. Look at each again before then, or move to Tauri 3 once it leaves alpha.

## Showing and sorting mail

- **Where the reader still differs from a browser** · low value · effort M · [#37](https://github.com/lanterno/mailmind/issues/37) — `mm_content::sanitize`
  shows what a browser shows of the elements it drops, but stays short of it where that was safer: an `<object>` of an
  image type or with file: or ftp: data, HTML inside an svg or math integration point (`foreignObject`, `desc`, `title`,
  `annotation-xml`), `<applet>`'s content, a closed `<xml>`'s text, and a nested form a browser leaves open
  (`<form>a<div>b<form>c</form>d</div>e</form>f` shows `f`, Chromium `ef`). It shows more than a browser of `<video>` and
  `<audio>` content and of `<noembed>` and `<noframes>` text; an ancestor's end tag never ends a dropped element
  (`<div><svg></div>after` loses `after`); `</br>` isn't a line break; and an unwrapped element loses its `class` and
  `id`. A snippet still leaves out `<noscript>` text the reader now shows (`mime/fields.rs`).
- **A lone surrogate in a sender's name** · low value · effort S · [#21](https://github.com/lanterno/mailmind/issues/21) — the core reads one as U+FFFD,
  so two addresses that differ only there match one rule. No Rust string holds one: the question is whether the core
  should compare such addresses as the bytes the server sent.

## The webmail

Decided on 2026-12-06: one MailMind program on each customer's own server, beside its Stalwart mail server, serving
all of that customer's people, each with their own encrypted database. It is sold as a service, and our team installs
it (docs/installing.md): on the customer's server for most, on one we run for a customer we host, never shared between
customers. People sign in through Stalwart, and the customer's admin adds and removes people in Stalwart's own admin
page, with no step by us. The first customer pilots it. The phases run in order, each with a gate it must pass.

- **Run on Linux** · high value · effort S · [#96](https://github.com/lanterno/mailmind/issues/96) — the install key
  sealing its secrets, the image (`deploy/Dockerfile`), the compose file with Stalwart and `deploy/install.sh` are done,
  and CI builds and runs the image. Left: the gate, one person's MailMind on a Linux server against a test Stalwart,
  reached over an SSH tunnel.
- **A week's pilot at the first customer** · high value · effort S ·
  [#100](https://github.com/lanterno/mailmind/issues/100) — two people use the webmail beside the Mac app for a week,
  the customer's admin adds the next person alone, and `deploy/measure.sh` records memory and threads on the
  customer's server, to set how many people one install holds. Its gate: a week of daily use with no lost or misfiled
  mail; then everyone at the first customer is invited. Waits on #96 and the customer's mail server.
- **The webmail's backups can be deleted from the install** · medium value · effort S ·
  [#102](https://github.com/lanterno/mailmind/issues/102) — the token on the server can delete every backup in the
  install's R2 bucket, as restic's prune needs, and so can whoever holds root there. An R2 retention lock with pruning
  that respects it, or a second copy our team holds, which the install's token can't reach.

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
- **Developer ID signing and notarization** · medium value · effort S · [#42](https://github.com/lanterno/mailmind/issues/42) — A developer
  with an Apple Developer account is on it. The `mac-release` environment and the update key's secret are set up;
  the Apple certificate, the notary key and the release workflow are left.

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

1. **The webmail, phase 1** (high) — keys and secrets without a Keychain, and a container image
   ([#96](https://github.com/lanterno/mailmind/issues/96)); then the phases after it in order.
2. **Developer ID signing** (medium) — the Mac app signed and notarized
   ([#42](https://github.com/lanterno/mailmind/issues/42)), which a developer with an Apple account is doing.
3. **The rest of answering a move once accepted** (low) — its try still holds up a body asked just after it, and the
   Mac and iPhone apps show a later refusal only in the outbox panel, where the page says so in a toast
   ([#80](https://github.com/lanterno/mailmind/issues/80)).

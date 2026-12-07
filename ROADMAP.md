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

## The Rust core

The server is `core/crates/mm-server` ([docs/clients.md](docs/clients.md)); the Python app it replaced was removed on
2026-12-04, with its command line and the test suites that had it as their subject. What that left undone is here.

- **Maintenance the command line did** · low value · effort S · [#87](https://github.com/lanterno/mailmind/issues/87) — Nothing moves every account's
  password into the Keychain at once, says whether each credential resolves without a sync, or shows AI spending by
  day as a table. Decide which are wanted, as subcommands of `mailmind-server` (as `db compact` and `db rethread`
  are) or in Settings.
- **What nothing holds the schema document to** · low value · effort S · [#88](https://github.com/lanterno/mailmind/issues/88) — `api/openapi.json` is kept by
  hand, and held to the router's paths, to each name a route reads and each kind it reads it as, the front's own
  routes (`x-front`) among them, and to each JSON answer the served suites get. Two values are still handed on whole,
  so a name their use case reads that the document doesn't declare would go unseen. `/api/preferences/import`'s
  `held`, which the document declares as any object, while `preferences::importable` keeps each of its names that is a
  preference (`DEFAULTS`): pick those in the route (`Fields::picked`, as a composer's `attachments` and `resume` are)
  and declare them in `HeldPreferences`, each of any kind, since a value no preference can be is left out, not
  refused. And an account's `credential` (`credential::credential_from`, the test's `READ_BY_A_USE_CASE`), whose
  declared names are held only by their kinds: picking them would let a webmail person's edit through with one that
  names only what no style reads (`{"env": …}`), which `Directory::update_account` refuses as a credential that says
  anything at all, so that refusal would first have to say which names count.
- **Confine the child that draws a PDF** · medium value · effort M · (issue to open) — A PDF's preview is drawn by
  `mailmind-server pdf-pages` (`mm_server::pdf_pages`), held only to its memory (`Capped`), its time (`TIME`), an empty
  environment and `/` as its folder. It runs as the server's user and could still read the data folder and
  `MAILMIND_INSTALL_KEY_FILE`'s file, and hayro's libraries decode a stranger's bytes with unsafe code (zune-jpeg's SIMD,
  zlib-rs, hayro-syntax). Once it has read its PDF, deny it the filesystem and the network: Landlock and seccomp with
  `setrlimit` on Linux, a deny-all sandbox profile on macOS.
- **Step 5: the page on the core's views** · high value · effort L · [#90](https://github.com/lanterno/mailmind/issues/90) — A real
  folder's list and All inboxes are the core's views now (`mm_app::ListView` over a `RowSource`, held by the server's
  `views` behind `/api/view/open`, `visible` and `close`, read by the page's `features/mailbox/listView.ts`;
  [docs/clients.md](docs/clients.md#step-5-the-page-on-the-cores-views)). Only the windowing is the contract's so far:
  the rows are the routes' JSON (`ListView<serde_json::Value>` over `Lists::held_rows`, which `listing::listed_item`
  writes), not `mm_app`'s `MessageRow`, and they reach the page over HTTP (`/api/view/*`), not through one of the
  contract's carriers (`mm_app::wire`). A view takes its list's order as it opens (`Lists::open_held`'s
  `mm_mailbox::ports::Order`), so mail that lands while it is held moves none of its rows. Left, in order: the page still
  keeps every row it has scrolled through (`useMessages`' pages), since its keys, marks, tabs and day sections read them
  all: make `MessageList` keep only what its view holds and say what is visible as it scrolls; a change is heard by
  opening the list again (`app/realtime.ts`), and a window holding a row the list no longer has is not found, which
  opens it again too: have a view hear the change and send the rows that moved; make the page's rows `MessageRow`,
  carried as the contract is, so a field added to it reaches the page and the shells alike; then the other lists (the views that
  aren't folders, a search, the brief's lists, a conversation), the commands (filing, flags, snooze: `mm-app` has none
  yet), the other screens, and the Mac app's lists (`Lists.swift`), which still ask the routes.

## The clients

- **Measure the desktop app on Windows and Linux** · high value · effort S · [#12](https://github.com/lanterno/mailmind/issues/12) — `just desktop measure`
  now measures launch to first rows, idle memory (the app's and its web view's own pages) and the 95th percentile of
  frame times while scrolling a screen a frame, and the clients workflow's desktop job runs it on the Windows and Linux
  runners, writing `windows_*` and `linux_*` numbers into its summary. Left: read them off the first run, add them to
  `budgets.toml`'s `[desktop]` with a limit each (the owner's call: the Mac's are 800 ms and 200 MB; the frame figure
  is the gap between `requestAnimationFrame` callbacks, so the display's refresh is its floor, about 16.7 ms a frame on
  time and 33 ms one dropped, and its limit is counted in frames, not comparable to `apple.mac_frame_p95_ms`'s 8 ms of
  main-thread time), and confirm on that run that Windows reports frames at all (`MAILMIND_MEASURE=frames` leans on
  `requestAnimationFrame`, which a WebView2 window it takes for hidden may throttle), and decide each
  platform's shell from them (see The desktop app). In Docker on an Apple silicon Mac, Linux under Xvfb idled at
  202 MB (the app 53, WebKitWebProcess 129, WebKitNetworkProcess 21); its times there were taken under heavy load
  and say nothing.
- **A laid-out mail's own look on iPhone and iPad, seen on a device** · medium value · effort S · [#77](https://github.com/lanterno/mailmind/issues/77) — the core
  says a mail is `designed`, and the Mac, the page (`mailDoc.lookOf`, `MailFrame`'s `fitWidth`) and the iPhone and iPad
  reader (`MailSheet.phoneDocument`, `FrameFit.fit` from `MobileWebDocument`) show one on a white sheet, wider, drawn
  smaller when wider than its frame. The mobile reader's is checked only by its pure parts on the Mac: open a receipt
  laid out 600 wide on an iPhone simulator, and on an iPad turned both ways, and see that `pageZoom` draws it whole
  (`FrameFit.measured` sets it to 1 for a moment to read a mail that follows its frame's width again) and that a letter
  keeps its measure; then say so in the README's iPhone and iPad section, which says nothing of it yet.
- **Why the iPhone smoke check once ended before its first rows** · medium value · effort S ·
  [#14](https://github.com/lanterno/mailmind/issues/14) — `just apple smoke` passes on CI's iPhone simulator, but in one
  run of six (47452095120) the app launched, printed nothing for 72 seconds, well inside its limit, and the check
  failed with neither `first_rows_ms` nor `Measure.scrollFar`'s `stuck:` line. The check now keeps the simulator's log
  of the app and any crash report (`shells/apple/Measure/smoke.sh`), and CI prints them: find the cause from those the
  next time it fails.
- **Real app identifiers** · medium value · effort S · [#15](https://github.com/lanterno/mailmind/issues/15) — `app.mailmind` is a placeholder on Android
  (`shells/android/app/build.gradle.kts`, the Kotlin package in `core/crates/mm-ffi/uniffi.toml`); the Apple app is
  `io.github.lanterno.mailmind`. Android's needs the domain and the entity the store listings will name (#27).
- **Sign in with Google and Microsoft** · high value · effort L · [#47](https://github.com/lanterno/mailmind/issues/47) — Sign in in the browser, as Spark
  does, in place of an App Password: OAuth for an installed app and the token in the Keychain. `mm-imap` and `mm-smtp`
  already log in with a token, by OAUTHBEARER or XOAUTH2, as the webmail does. Microsoft can come first; Google waits
  on the owner: a Cloud project, restricted-scope verification for `https://mail.google.com/` (and perhaps the Gmail API
  in place of IMAP), and possibly a yearly security assessment.
- **Tauri's accepted advisories** · medium value · effort S · [#16](https://github.com/lanterno/mailmind/issues/16) — `shells/desktop/src-tauri/osv-scanner.toml` ignores one,
  chrono's unmaintained advisory (RUSTSEC-2026-0543), until 2027-02-24. Tauri 2.13 took the other seven out of the
  lockfile. chrono is locked but never built: serde_with, under tauri-utils, names it in a weak feature of its `std`,
  and Cargo locks what a weak feature names. Look at it again before then; it goes once serde_with or tauri-utils stops
  naming chrono.

## Showing and sorting mail

- **HTML in an svg's or math's integration point, in the reader** · low value · effort M ·
  [#37](https://github.com/lanterno/mailmind/issues/37) — `mm_content::sanitize` follows a browser's tree builder for
  what it drops (`dropped`, `outside`), but HTML inside an `<svg>`'s or `<math>`'s `foreignObject`, `desc`, `title`,
  `mi`/`mtext` or HTML-encoded `annotation-xml` keeps to the end tag's count (`Foreign::start`'s `Next::Counted`). Where
  that HTML's end tag closes an `<svg>` or `<math>` opened in it, the count never comes back down and the rest of the
  message is lost: `<svg><foreignObject><div><svg></div></foreignObject></svg>after` shows nothing, Chromium `after`.
  Follow the HTML there, as `dropped` follows it in a form.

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

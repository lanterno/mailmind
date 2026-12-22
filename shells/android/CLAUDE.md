# shells/android: the Android app over the Rust core

A Compose and Material 3 app that uses the shared Rust host in process. Open Gmail or a custom IMAP/SMTP account,
search and read mail, file messages with Undo, compose and save drafts, and manage delivery in Outbox.
Mailboxes also opens attention views, Documents, Tasks, Brief, Weekly review, Rules and filters, and Screener.
AI settings are under Accounts. The 100,000-message scrolling fixture is available from **Try demo**, in a
separate database.

Two Gradle modules:

| Module | What it is |
| --- | --- |
| `core` | The core as an Android library: UniFFI's generated Kotlin (`app.mailmind.core`), JNA, and `libmailmind_core.so` per ABI in `src/main/jniLibs`. |
| `app` | The app. `MailClient` is the core in this process, `MailEngine` the one of them that every activity shares, `MailModel` holds the screen's state and `MailScreens` draws it. `MailListModel` holds the list on the screen as the core's view and `MailList` draws it, for the mailbox and for the scrolling demo (`DemoMailbox`) alike. `MailRows` names rows to the core and words what came of a command. |

## Commands

Run from the repo root. They need the Android SDK and NDK (`ANDROID_HOME`, or `ANDROID_NDK_HOME` for the NDK),
JDK 17, `cargo install cargo-ndk --locked`, and Gradle until the wrapper is committed.

```bash
just android build     # the core per ABI (arm64-v8a, x86_64), then the debug app
just android test      # the core per ABI, then the instrumented test on the emulator or device adb sees
just android libs      # only the core per ABI, into core/src/main/jniLibs (ignored by git)
just android sizes     # the core's stripped size per ABI, as a Markdown table
just gen-bindings      # rewrite core/src/main/kotlin from the core (with the Swift bindings)
```

Versions are in `gradle/libs.versions.toml`, Gradle's in `gradle/wrapper/gradle-wrapper.properties`; CI reads
both. There is no wrapper jar yet, since none can be made without a JDK: CI runs the Gradle that the properties name
through `gradle/actions/setup-gradle`. To add the wrapper, run `gradle wrapper` once here with that Gradle and
commit `gradlew`, `gradlew.bat` and `gradle/wrapper/gradle-wrapper.jar` on their own; `just android build` then
uses it.

The instrumented tests are in `app/src/androidTest`. `MailListScrollTest` launches the app on the demo mailbox and jumps
its list, which is the mailbox's own over a store alone, to row 90,000 and to the last row, waiting each time for the
row the core sends. A row the core sent carries a test tag naming its position (`messageRowTag`); a placeholder carries
none. `MailListModelTest` scripts what a list's view answers and refuses, in the core's place. `MailEngineTest` joins
and leaves the engine as activities do. CI runs them on an x86_64 emulator at `minSdk`, the oldest Android the core is
compiled for.

## Rules

- **The Rust host decides what happens to mail.** Do not repeat filing, search, sending or policy in the shell.
  A list of mail (`MailList`), one row of it (`findRow`) and every change to mail (`Command`) go through the
  contract's typed calls, with its own `MessageRow`, `MessageCopy` and `RowName`. Everything else goes through the
  routes in `api/openapi.json`. `MailClient` turns a refusal of either into the same `MailProblem`.
- **One engine a process.** Two activities can be alive at once, as another app opens one for an address or as one is
  left while it still sends. Each `MailModel` joins `MailEngine` with the first thing it asks, and leaves it once what
  it asked last was answered. The last to leave closes the engine and waits for that, and whoever joins meanwhile
  waits too: the core refuses a second engine over the same mail. What an activity asked for it lets go of as it ends,
  its list's view among it, as the engine may go on for another. New mail is told in a notification by the engine,
  once, and only while no activity is on the screen (`MailNotifications`).
- **A list is held as a view, never read by offset.** `MailListModel` keeps the rows each `ViewBatch` says to hold,
  by place, and drops the others, so memory does not grow with the mailbox. It asks one call at a time, and opens
  the list again where its view is gone. The screen draws a placeholder at every place without a row.
- **An event makes the list hear.** `MailModel.heard` has the list on the screen hear each topic that may have
  changed it. An event opens only a list that has no view, because its opening was refused, or one whose folder is
  still being read, as only an opening says how that goes. One that says a folder could not be read opens none: opening
  reads the folder again, and that would go on for as long as its server refuses. A person has it read again.
- **A verb is one command, however many rows it names.** `MessageRow.named` names a row with its conversation where
  the core says that it stands for one whole and the person groups by them. The rows leave the screen as the
  command is asked, but for a snooze or a mute in a list that goes on holding such mail (`leavesOut`), and show again
  where the list still holds them once it was answered. Undo is offered in words for what it takes back, kept with the
  group that the core answered with (`Undoable`).
- **The last message a person opened is the one shown.** `MailModel.fetch` drops one that another was opened after,
  that was filed on its way, alone or with its conversation (`CommandDone.filed`), or that the person left: every
  change of section goes through `go`, which closes the reader. The reader's row reads as the list's does, but for a
  mark still in flight, and an answer about the message open (`withOpen`) shows only while that one is.
- **Secrets use Android Keystore.** `AndroidCredentials` seals each credential with the app's non-exportable
  AES key, under the same credential seam used on Apple. The encrypted mailbox and sealed items use the
  app's no-backup directories.
- **Formatted mail is isolated.** The WebView displays the core's sanitized document with scripts, network,
  file access and navigation disabled.
- **The core is never called on the main thread, and state changes only there.** Every call blocks. What a person asks
  one at a time runs on `MailModel`'s worker in the order it was asked, and `busy` says that some of it is still to be
  answered: what must not be asked twice is disabled meanwhile, and nothing asked is dropped. Lists, messages opened and
  changes to mail have threads of their own, so none waits for `busy`, but the tray's Retry and Discard and Tidy's Undo,
  after which the worker reads the tray or Tidy's last run again. Changes go in the order they were asked, apart from an
  Undo, which may wait on its mail server. Events arrive on the core's thread, and `MailModel.heard` posts each to the
  main one.
- **Generated files are never edited by hand.** `core/src/main/kotlin` is written by `just gen-bindings`; change the
  core and regenerate, and commit the generated diff on its own. CI fails when they differ.
- **Fictional data only.** The demo mailbox is the core's fixture, every address at example.test.
- **Package names are placeholders** (`app.mailmind.core`, `app.mailmind.android`) until the domain is settled;
  change them with `core/crates/mm-ffi/uniffi.toml`.

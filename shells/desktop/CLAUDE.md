# shells/desktop: MailMind for macOS, Windows and Linux

Tauri 2 around the web shell's page (`shells/web`): its dev server in `just desktop dev`, its `dist-desktop/` in a
build. The core runs natively in the app's process (`mm-app`), not in the page: the page's desktop build carries no
worker and no WebAssembly.

The page reaches the core through one command and nothing else (`src-tauri/src/main.rs`): `core_answer(line)` takes one
JSON line of `mm_app::wire` and answers with the line the core says to it, off the window's thread.

Step 0 opens only the demo mailbox: 100,000 fictional messages, made in the app's data folder on first launch
and opened with the fixture key, which guards only fictional mail.

`src-tauri` is not in the core's workspace (it has its own `[workspace]` and `Cargo.lock`) but builds into
`core/target` (`src-tauri/.cargo/config.toml`), with the core's compiler and formatting.

## Commands

Run from the repo root. They need Node and Rust; on Linux, WebKitGTK's development packages.

```bash
just desktop build      # the page, then the app in release, unbundled (core/target/release/mailmind-desktop)
just desktop bundle     # the installers for this system, under core/target/release/bundle
just desktop dev        # the app in debug, on the web shell's dev server
just desktop check      # rustfmt and clippy on the app's Rust
just desktop smoke      # the release app opens its list, scrolls nine tenths down and exits 0 once rows came
just desktop measure    # launch to first rows and idle memory; on Windows and Linux frame times too, judged
```

## Rules

- **Grant only `core_answer`.** No plugin (shell, fs, http, dialog, opener, ...), no `core:` permission. `build.rs`
  names the command, so it needs a permission, and `capabilities/core.json` grants exactly that one to the one window.
- **The page decides nothing about mail.** The same rules as `shells/web/CLAUDE.md`: the page only draws what
  the core sends.
- **The content security policy stays script files only.** `app.security.csp` in `tauri.conf.json` matches the
  desktop policy in `shells/web/vite.config.ts`; change both together.
- **Keys never cross the page.** The core opens the database in this process; a real profile's key will come
  from the platform's key store here, never from the page.
- **The page's title is a signal.** It changes once the first rows are in the DOM; `src-tauri/src/measure.rs`
  reports that with `MAILMIND_MEASURE` set, for `just desktop measure`. With `MAILMIND_MEASURE=scroll` it then
  scrolls the list from the webview itself and exits with what came (`just desktop smoke`, which CI runs on every
  system). With `MAILMIND_MEASURE=frames` it scrolls a screen a frame, times 300 frames and exits with their 95th
  percentile (`just desktop measure` on Windows and Linux, which CI runs and judges against `budgets.toml`'s
  `[desktop]`). Each report also goes onto the end of the file `MAILMIND_MEASURE_LOG` names, as a Windows release
  build has no standard error. A window nobody sees, as on a locked Mac, may never scroll: run it with the screen on.

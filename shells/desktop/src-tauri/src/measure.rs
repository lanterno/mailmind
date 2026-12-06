//! What `just desktop measure` and `just desktop smoke` read. The page changes its title once its first rows are
//! in the DOM (the web shell's `useFirstRowsMark`). The window takes that title, and with MAILMIND_MEASURE set the
//! first such change is reported, with the time since `main` began.
//!
//! With `MAILMIND_MEASURE=scroll` the app then scrolls its list nine tenths of the way down, waits for real rows
//! there, and exits: 0 once they are in the page, 3 if a minute passes without them. That is the smoke test CI runs
//! on each system, whose exit code says what standard error cannot (a Windows release build has none).
//!
//! With `MAILMIND_MEASURE=frames` it instead scrolls the list a screen a frame for `FRAMES` frames, times each frame,
//! reports the 95th percentile and the median, and exits 0 (3 if the frames never came, as in a window nobody sees).
//!
//! Each report goes to standard error and, when `MAILMIND_MEASURE_LOG` names a file, onto the end of that file: the
//! only way a Windows release build's are read.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use tauri::{Manager, Runtime, WebviewWindow};

static REPORTED: AtomicBool = AtomicBool::new(false);
static FINISHED: AtomicBool = AtomicBool::new(false);

/// Scroll to nine tenths of the list, then name the window after what came: rows there, or none in a minute.
/// Run by the webview itself, so the page's content security policy, which allows no inline script, is not asked.
const SCROLL: &str = r#"(() => {
  const list = document.querySelector(".list");
  const total = Number(document.querySelector(".row")?.getAttribute("aria-setsize") ?? 0);
  if (!list || total === 0) { document.title = "Stuck · MailMind"; return; }
  list.scrollTop = list.scrollHeight * 0.9;
  // A window nobody sees may run no rendering steps, and so send no scroll event of its own.
  list.dispatchEvent(new Event("scroll"));
  const started = performance.now();
  const check = setInterval(() => {
    const far = [...document.querySelectorAll(".row:not(.placeholder)")]
      .some((row) => Number(row.getAttribute("aria-posinset")) > total * 0.85);
    if (far) { clearInterval(check); document.title = "Scrolled · MailMind"; }
    else if (performance.now() - started > 60000) { clearInterval(check); document.title = "Stuck · MailMind"; }
  }, 50);
})();"#;

/// Frames timed while scrolling: about five seconds at 60 Hz.
const FRAMES: usize = 300;

/// Let the first rows' frames settle for a second, then scroll the list down one screen each frame, as a fast flick
/// does, so every frame brings in a screen of rows the page has not drawn yet. Each frame's time is the time from
/// one animation frame to the next: what the page took to lay out, paint and answer the core in between, never less
/// than the display's refresh. The window is then named `Frames <p95> <median> <count>`, in milliseconds.
fn frames_script() -> String {
    format!(
        r#"(() => {{
  const list = document.querySelector(".list");
  const total = Number(document.querySelector(".row")?.getAttribute("aria-setsize") ?? 0);
  if (!list || total === 0) {{ document.title = "Stuck · MailMind"; return; }}
  const stamps = [];
  const timeout = setTimeout(() => {{ document.title = "Stuck · MailMind"; }}, 60000);
  const frame = (now) => {{
    stamps.push(now);
    if (stamps.length > {FRAMES}) {{
      clearTimeout(timeout);
      const times = stamps.slice(1).map((t, i) => t - stamps[i]).sort((a, b) => a - b);
      const at = (share) => times[Math.min(times.length - 1, Math.floor(times.length * share))];
      document.title = `Frames ${{at(0.95).toFixed(2)}} ${{at(0.5).toFixed(2)}} ${{times.length}} · MailMind`;
      return;
    }}
    list.scrollTop += list.clientHeight;
    requestAnimationFrame(frame);
  }};
  setTimeout(() => requestAnimationFrame(frame), 1000);
}})();"#
    )
}

/// The page's title became `title`.
pub fn title_changed<R: Runtime>(window: &WebviewWindow<R>, title: &str, launched: Instant) {
    let _ = window.set_title(title);
    let Some(mode) = std::env::var_os("MAILMIND_MEASURE") else {
        return;
    };
    if title.starts_with("Inbox") && !REPORTED.swap(true, Ordering::Relaxed) {
        report(&format!("mailmind-measure rows-committed {} ms after main", launched.elapsed().as_millis()));
        let script = match mode.to_str() {
            Some("scroll") => SCROLL.to_owned(),
            Some("frames") => frames_script(),
            _ => return,
        };
        if window.eval(script).is_err() {
            window.app_handle().exit(3);
        }
    } else if (mode == "scroll" || mode == "frames") && !FINISHED.load(Ordering::Relaxed) {
        if title.starts_with("Scrolled") {
            FINISHED.store(true, Ordering::Relaxed);
            report(&format!("mailmind-measure scrolled {} ms after main", launched.elapsed().as_millis()));
            window.app_handle().exit(0);
        } else if let Some(frames) = frames(title) {
            FINISHED.store(true, Ordering::Relaxed);
            report(&format!("mailmind-measure {frames}"));
            window.app_handle().exit(0);
        } else if title.starts_with("Stuck") {
            FINISHED.store(true, Ordering::Relaxed);
            report("mailmind-measure no rows came after scrolling");
            window.app_handle().exit(3);
        }
    }
}

/// The frame times a title of `frames_script` holds, as the line the measure script reads:
/// `frames p95 <ms> median <ms> of <count>`.
fn frames(title: &str) -> Option<String> {
    let mut words = title.strip_prefix("Frames ")?.split_whitespace();
    let p95: f64 = words.next()?.parse().ok()?;
    let median: f64 = words.next()?.parse().ok()?;
    let count: usize = words.next()?.parse().ok()?;
    Some(format!("frames p95 {p95:.2} ms median {median:.2} ms of {count}"))
}

/// One line for the measure script: on standard error, and onto the end of `MAILMIND_MEASURE_LOG`'s file if set.
fn report(line: &str) {
    eprintln!("{line}");
    if let Some(path) = std::env::var_os("MAILMIND_MEASURE_LOG") {
        // Nothing would read a report this file refused, so it is not worth stopping the app for.
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frames_title_is_reported_with_its_numbers() {
        assert_eq!(
            frames("Frames 18.30 16.70 300 · MailMind").as_deref(),
            Some("frames p95 18.30 ms median 16.70 ms of 300")
        );
    }

    #[test]
    fn any_other_title_is_not_a_frames_report() {
        for title in ["Inbox · MailMind", "Frames · MailMind", "Frames x 16.70 300 · MailMind", "Stuck · MailMind"]
        {
            assert_eq!(frames(title), None, "{title}");
        }
    }
}

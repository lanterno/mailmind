//! What the process holds: its resident memory, its threads and the files it has open, as Linux says in `/proc/self`,
//! read through `Outside` like any other file. Elsewhere (a Mac) none of it is known, and it is None.
//!
//! An install's health check (`routes::health`) says the memory and threads, and every `EVERY` the log says them in a
//! `process` line, with how many people's mail is open: counts, never anything of a person's.

use std::sync::Arc;
use std::time::Duration;

use mm_kernel::log::{self, Field};
use mm_kernel::seams::Outside;

const TAG: &str = "process";
/// How often the log says what the process holds.
pub const EVERY: Duration = Duration::from_secs(600);

/// What the process holds now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessStats {
    /// Its resident memory, in KiB (`VmRSS`).
    pub rss_kib: Option<u64>,
    /// How many threads it runs.
    pub threads: Option<u64>,
    /// How many files (and sockets) it has open.
    pub files: Option<u64>,
}

/// What the process holds now, as `/proc/self` says it: None where there is no `/proc` (anywhere but Linux), or
/// `outside` refuses it.
pub fn read(outside: &dyn Outside) -> Option<ProcessStats> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let status = std::path::Path::new("/proc/self/status");
    outside.open(status).ok()?;
    let mut stats = from_status(&std::fs::read_to_string(status).ok()?);
    let fd = std::path::Path::new("/proc/self/fd");
    if outside.open(fd).is_ok()
        && let Ok(entries) = std::fs::read_dir(fd)
    {
        // The listing holds the descriptor it reads the folder through: not one the process keeps.
        stats.files = u64::try_from(entries.count()).ok().map(|count| count.saturating_sub(1));
    }
    Some(stats)
}

/// The memory and threads `/proc/self/status`'s `text` says, and no count of files.
pub fn from_status(text: &str) -> ProcessStats {
    let number = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|value| value.split_whitespace().next()?.parse::<u64>().ok())
    };
    ProcessStats { rss_kib: number("VmRSS"), threads: number("Threads"), files: None }
}

/// One `process` line: what the process holds, and how many people's mail is open. Nothing where nothing is known.
pub fn log_now(outside: &dyn Outside, people: usize) {
    let Some(stats) = read(outside) else { return };
    let said = |value: Option<u64>| value.map_or_else(|| "unknown".to_owned(), |value| value.to_string());
    let (rss_kib, threads, files, people) =
        (said(stats.rss_kib), said(stats.threads), said(stats.files), people.to_string());
    log::info(
        TAG,
        "the process holds %(rss_kib)s KiB in %(threads)s threads, with %(files)s files open, for %(people)s people",
        &[(Field::RssKib, &rss_kib), (Field::Threads, &threads), (Field::Files, &files), (Field::People, &people)],
    );
}

/// A `process` line every `every`, counting the people `people` says are open, until the task is aborted.
pub fn keep_logging(
    outside: Arc<dyn Outside>,
    every: Duration,
    people: impl Fn() -> usize + Send + Sync + 'static,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticks.tick().await;
        loop {
            ticks.tick().await;
            let (outside, count) = (outside.clone(), people());
            let _ = tokio::task::spawn_blocking(move || log_now(&*outside, count)).await;
        }
    })
}

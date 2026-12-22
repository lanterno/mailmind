//! `mm-budgets`: build the 100,000-message fixture, measure the core on it, and hold each number to its limit in
//! the repository's `budgets.toml`. It exits non-zero when one is over by more than its tolerance (a wall time's,
//! 0.10 unless its entry says otherwise; nothing else has one). Run it in release: `just budgets`.
//!
//! Memory is counted by wrapping the allocator, so it is the core's own heap plus what SQLite holds, not the
//! process's: code pages and the platform's own libraries are measured by each shell.

#![allow(unsafe_code)] // the counting allocator
#![allow(clippy::print_stdout)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use mm_app::{DbKey, MailList, OpenList, PAGE, RowsShown, Session, ShowRows, ViewBatch};
use mm_fixtures::{BUDGET_MESSAGES, FIXTURE_KEY_HEX, SEED};
use mm_store::Store;

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the layout is passed through unchanged to the system allocator.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as above.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller hands back a pointer this allocator gave, with its layout.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as for dealloc; the system allocator keeps the old block when it fails.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            LIVE.fetch_add(new_size, Ordering::Relaxed);
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        }
        p
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Rows a phone shows at once, roughly; a desktop shows about twice as many.
const VISIBLE: u32 = 20;

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(problem) => {
            eprintln!("mm-budgets: {problem}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<bool, String> {
    let limits = limits()?;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = dir.path().join("budgets.db");
    let started = Instant::now();
    mm_fixtures::build(&path, &key()?, BUDGET_MESSAGES, SEED).map_err(|r| r.to_string())?;
    println!("fixture: {BUDGET_MESSAGES} fictional messages in {:.1} s\n", started.elapsed().as_secs_f64());

    let mut opens = Vec::new();
    for _ in 0..7 {
        let started = Instant::now();
        let opened = Shell::open(&path)?;
        opens.push(ms(started));
        check(&opened.first)?;
    }

    let before = LIVE.load(Ordering::Relaxed);
    let shell = Shell::open(&path)?;
    let heap = LIVE.load(Ordering::Relaxed).saturating_sub(before);
    let idle_mb = (heap as f64 + Store::sqlite_memory_used() as f64) / (1024.0 * 1024.0);

    let mut scroll = Vec::new();
    for step in 1..=1000 {
        let started = Instant::now();
        let next = shell.scroll(step * PAGE)?;
        scroll.push(ms(started));
        check(&next.ok_or("a new page was shown, and the view sent nothing")?)?;
    }

    let mut random = 0x5eed_u64;
    let mut jumps = Vec::new();
    for _ in 0..1000 {
        random = random.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let first = u32::try_from((random >> 33) % u64::from(shell.first.total)).unwrap_or(0);
        let started = Instant::now();
        shell.scroll(first)?;
        jumps.push(ms(started));
    }
    drop(shell);

    let measured = [
        ("open_to_first_rows_ms", median(&mut opens)),
        ("idle_memory_mb", idle_mb),
        ("scroll_page_p95_ms", p95(&mut scroll)),
        ("jump_p95_ms", p95(&mut jumps)),
    ];
    println!("{:<26} {:>8} {:>10}", "core budget", "limit", "measured");
    let mut within = true;
    for (name, value) in measured {
        let entry = limits.get(name);
        let limit = entry.and_then(|b| b.get("limit")).and_then(toml::Value::as_float);
        let verdict = match limit {
            Some(limit) if value <= limit => format!("{limit:>8} {value:>10.2}"),
            Some(limit) if value <= limit * (1.0 + tolerance(name, entry)) => {
                format!("{limit:>8} {value:>10.2}  over, within its tolerance: open an issue for this budget")
            }
            Some(limit) => {
                within = false;
                format!("{limit:>8} {value:>10.2}  OVER")
            }
            None => {
                within = false;
                format!("{:>8} {value:>10.2}  no limit in budgets.toml", "-")
            }
        };
        println!("{name:<26} {verdict}");
    }
    Ok(within)
}

/// A shell with every account's Inbox open, and the rows it opened with.
struct Shell {
    session: Session,
    view: u32,
    first: ViewBatch,
}

impl Shell {
    /// Opened at the top: the database, the list's order and its first rows.
    fn open(path: &Path) -> Result<Shell, String> {
        let session = Session::open(path, &key()?).map_err(|r| r.to_string())?;
        let list = MailList::Inboxes { grouped: false, only: None };
        let asked = OpenList { list, keep: None, shown: RowsShown { first: 0, count: VISIBLE } };
        let opened = session.open_list(asked).map_err(|r| r.to_string())?;
        Ok(Shell { session, view: opened.view, first: opened.batch })
    }

    /// Scrolled to `first`: what it was sent.
    fn scroll(&self, first: u32) -> Result<Option<ViewBatch>, String> {
        let shown = RowsShown { first, count: VISIBLE };
        Ok(self.session.show_rows(ShowRows { view: self.view, shown }).map_err(|r| r.to_string())?.batch)
    }
}

/// A window that brought no rows measured nothing.
fn check(batch: &ViewBatch) -> Result<(), String> {
    if batch.ranges.iter().all(|r| r.rows.is_empty()) {
        return Err("the view sent no rows".into());
    }
    Ok(())
}

fn key() -> Result<DbKey, String> {
    DbKey::from_hex(FIXTURE_KEY_HEX).map_err(|r| r.to_string())
}

fn limits() -> Result<toml::Table, String> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../budgets.toml");
    let text = std::fs::read_to_string(path).map_err(|e| format!("budgets.toml: {e}"))?;
    let all: toml::Table = text.parse().map_err(|e| format!("budgets.toml: {e}"))?;
    match all.get("core") {
        Some(toml::Value::Table(core)) => Ok(core.clone()),
        _ => Err("budgets.toml has no [core] budgets".into()),
    }
}

/// The share of its limit a number may run over, as tests/support/budgets.py has it: a wall time (a name ending in
/// `_ms`) varies from run to run, so 0.10 unless its entry gives a `tolerance`; anything else none.
fn tolerance(name: &str, entry: Option<&toml::Value>) -> f64 {
    if !name.ends_with("_ms") {
        return 0.0;
    }
    entry.and_then(|b| b.get("tolerance")).and_then(toml::Value::as_float).unwrap_or(0.10)
}

fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn p95(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let at = (values.len() * 95).div_ceil(100).saturating_sub(1);
    values[at]
}

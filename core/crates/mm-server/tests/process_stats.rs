//! What the process holds, as `/proc/self` says it on Linux, and nothing elsewhere.

use std::path::Path;
use std::sync::{Arc, Mutex};

use mm_kernel::log::{self, Line, Sink};
use mm_kernel::seams::{Outside, Tripped};
use mm_server::process_stats::{self, ProcessStats};

#[derive(Debug)]
struct Open;

impl Outside for Open {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }
    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }
    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

#[derive(Debug)]
struct Shut;

impl Outside for Shut {
    fn open(&self, path: &Path) -> Result<(), Tripped> {
        Err(Tripped(format!("open {}", path.display())))
    }
    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }
    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

const STATUS: &str = "Name:\tmailmind-server\nUmask:\t0022\nState:\tS (sleeping)\nVmPeak:\t  912340 kB\n\
                      VmRSS:\t   48212 kB\nRssAnon:\t   30100 kB\nThreads:\t23\nSigQ:\t0/63371\n";

#[test]
fn the_status_file_gives_the_resident_memory_and_the_threads() {
    let stats = process_stats::from_status(STATUS);
    assert_eq!(stats, ProcessStats { rss_kib: Some(48212), threads: Some(23), files: None });
}

#[test]
fn a_status_file_without_them_gives_none() {
    assert_eq!(process_stats::from_status("Name:\tx\nVmRSSx:\t1 kB\n"), ProcessStats::default());
}

#[test]
fn only_linux_says_what_the_process_holds_and_only_through_outside() {
    assert_eq!(process_stats::read(&Shut), None);
    let read = process_stats::read(&Open);
    if cfg!(target_os = "linux") {
        let stats = read.expect("Linux has /proc/self");
        assert!(stats.rss_kib.is_some_and(|kib| kib > 0));
        assert!(stats.threads.is_some_and(|threads| threads >= 1));
        assert!(stats.files.is_some_and(|files| files >= 3));
    } else {
        assert_eq!(read, None);
    }
}

/// A line the log is given: its tag, its message and its named fields.
type Said = (&'static str, &'static str, Vec<(String, String)>);

/// Each line the log is given.
#[derive(Debug, Default)]
struct Kept(Mutex<Vec<Said>>);

#[derive(Debug)]
struct Keeping(Arc<Kept>);

impl Sink for Keeping {
    fn write(&self, line: &Line<'_>) {
        let fields = line.fields.iter().map(|(f, v)| (f.name().to_owned(), (*v).to_owned())).collect();
        self.0.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((line.tag, line.message, fields));
    }
}

#[test]
fn the_process_line_says_counts_alone_and_only_where_they_are_known() {
    let kept = Arc::new(Kept::default());
    log::install(Box::new(Keeping(kept.clone())));
    process_stats::log_now(&Shut, 3);
    process_stats::log_now(&Open, 3);
    let lines = kept.0.lock().unwrap().clone();
    if !cfg!(target_os = "linux") {
        assert!(lines.is_empty(), "{lines:?}");
        return;
    }
    // What /proc refuses says nothing; what it gives says one line.
    assert_eq!(lines.len(), 1, "{lines:?}");
    let (tag, message, fields) = &lines[0];
    assert_eq!(*tag, "process");
    let names: Vec<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["rss_kib", "threads", "files", "people"]);
    for (name, value) in fields {
        assert!(message.contains(&format!("%({name})s")), "{message} names no {name}");
        assert!(value.parse::<u64>().is_ok(), "{name}={value}");
    }
    assert_eq!(fields[3].1, "3");
}

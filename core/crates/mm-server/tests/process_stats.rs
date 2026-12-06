//! What the process holds, as `/proc/self` says it on Linux, and nothing elsewhere.

use std::path::Path;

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

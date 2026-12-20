//! What a confined child may and may not do, each tried in a process of its own: this test binary started again on the
//! one test, `probe`, told what to try by an argument, as a filter matching no other test.

#![allow(clippy::unwrap_used)]

use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus, Stdio};

use super::*;

/// The argument that makes `probe` try something, and the name of what it tries after it.
const PROBING: &str = "confined-probe";

/// This binary on `probe`, trying `what`.
fn probed(what: &str) -> ExitStatus {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "pdf_pages::confined::tests::probe", "--test-threads=1", PROBING, what])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
}

/// Ended by the kernel for a system call its filter doesn't allow.
fn stopped(status: ExitStatus) -> bool {
    status.signal() == Some(libc::SIGSYS)
}

#[test]
fn probe() {
    let args: Vec<String> = std::env::args().collect();
    let Some(what) = args.iter().position(|a| a == PROBING).and_then(|at| args.get(at + 1)) else { return };
    let ended = match what.as_str() {
        // Only standard input, output and error are left open.
        "descriptors" => {
            close_the_rest().unwrap();
            let open = std::fs::read_dir("/proc/self/fd").unwrap().count();
            // Reading the folder holds one descriptor of its own.
            i32::from(open == 4)
        }
        "draw" => {
            confine().unwrap();
            let held: Vec<u8> = vec![7; 64 << 20];
            let mut out = std::io::stdout().lock();
            std::io::Write::write_all(&mut out, &held[..4096]).unwrap();
            std::io::Write::flush(&mut out).unwrap();
            eprintln!("drawn");
            1
        }
        "open" => {
            confine().unwrap();
            let _ = std::fs::File::open("/");
            0
        }
        "network" => {
            confine().unwrap();
            let _ = std::net::TcpListener::bind("127.0.0.1:0");
            0
        }
        "program" => {
            confine().unwrap();
            let _ = Command::new("/bin/true").status();
            0
        }
        "write elsewhere" => {
            confine().unwrap();
            // Standard input, the one descriptor left open but output and error.
            // SAFETY: write reads one byte of a static array, and fd 0 is this process's own.
            #[allow(unsafe_code)]
            let _ = unsafe { libc::write(0, b"x".as_ptr().cast(), 1) };
            0
        }
        _ => 0,
    };
    std::process::exit(ended);
}

#[test]
fn a_confined_child_still_draws_and_answers() {
    assert_eq!(probed("draw").code(), Some(1), "it holds memory and writes its answer, then ends as it says");
}

#[test]
fn only_standard_input_output_and_error_stay_open() {
    assert_eq!(probed("descriptors").code(), Some(1));
}

#[test]
fn a_confined_child_that_opens_a_file_is_ended() {
    assert!(stopped(probed("open")));
}

#[test]
fn a_confined_child_that_reaches_for_the_network_is_ended() {
    assert!(stopped(probed("network")));
}

#[test]
fn a_confined_child_that_starts_a_program_is_ended() {
    assert!(stopped(probed("program")));
}

#[test]
fn a_confined_child_that_writes_but_to_its_output_or_error_is_ended() {
    assert!(stopped(probed("write elsewhere")));
}

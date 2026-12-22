//! What a confined child may and may not do, each tried in a process of its own: this test binary started again on the
//! one test, `probe`, told what to try by an argument, as a filter matching no other test.

#![allow(clippy::unwrap_used)]

use std::io;
use std::process::{Command, ExitStatus, Stdio};

use super::*;

/// The argument that makes `probe` try something, and the name of what it tries after it.
const PROBING: &str = "confined-probe";
/// The exit of a probe that did what it tried, and of one the system refused it.
const DONE: i32 = 10;
const REFUSED: i32 = 11;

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

/// Held back by what confines a child here, whatever its limits: ended by the kernel, on Linux, for a system call its
/// filter doesn't allow; refused by the sandbox on macOS.
fn held_back(status: ExitStatus) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal() == Some(libc::SIGSYS)
    }
    #[cfg(target_os = "macos")]
    {
        status.code() == Some(REFUSED)
    }
}

/// Confine this process with no limit set, where a limit would refuse what is tried before the sandbox is asked. On
/// Linux the filter ends a process before its limits are.
fn confined() {
    #[cfg(target_os = "linux")]
    confine().unwrap();
    #[cfg(target_os = "macos")]
    macos::sandbox().unwrap();
}

/// How `tried` ended: refused for want of permission, as the sandbox refuses, or not.
fn ended<T>(tried: io::Result<T>) -> i32 {
    match tried {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => REFUSED,
        _ => DONE,
    }
}

#[test]
fn probe() {
    let args: Vec<String> = std::env::args().collect();
    let Some(what) = args.iter().position(|a| a == PROBING).and_then(|at| args.get(at + 1)) else { return };
    let ended = match what.as_str() {
        // Only standard input, output and error are left open.
        "descriptors" => {
            let _held = std::fs::File::open("/").unwrap();
            system::close_the_rest().unwrap();
            let open = std::fs::read_dir("/dev/fd").unwrap().count();
            // Nothing is let go of on the way out: what `_held` named is closed.
            std::mem::forget(_held);
            // Reading the folder holds one descriptor of its own.
            if open == 4 { DONE } else { 0 }
        }
        "draw" => {
            confine().unwrap();
            let held: Vec<u8> = vec![7; 64 << 20];
            let mut out = io::stdout().lock();
            io::Write::write_all(&mut out, &held[..4096]).unwrap();
            io::Write::flush(&mut out).unwrap();
            eprintln!("drawn");
            DONE
        }
        "open" => {
            confined();
            ended(std::fs::File::open("/"))
        }
        "file" => {
            let file = std::env::temp_dir().join(format!("mailmind-{PROBING}-{}", std::process::id()));
            confined();
            ended(std::fs::write(file, b"x"))
        }
        "network" => {
            confined();
            ended(std::net::TcpListener::bind("127.0.0.1:0"))
        }
        "elsewhere" => {
            confined();
            ended(std::net::TcpStream::connect("127.0.0.1:9"))
        }
        "program" => {
            confined();
            ended(Command::new("/bin/echo").status())
        }
        "another process" => {
            let parent = i32::try_from(std::os::unix::process::parent_id()).unwrap();
            confined();
            // SAFETY: kill takes two plain integers; a signal of 0 asks only whether one could be sent.
            #[allow(unsafe_code)]
            let sent = unsafe { libc::kill(parent, 0) };
            ended(if sent == 0 { Ok(()) } else { Err(io::Error::last_os_error()) })
        }
        // Everything a confined child has, its limits with it: nothing it tries comes to anything.
        "limits" => {
            confine().unwrap();
            let none = std::fs::File::open("/").is_err() && Command::new("/bin/echo").status().is_err();
            if none { REFUSED } else { DONE }
        }
        #[cfg(target_os = "linux")]
        "write elsewhere" => {
            confined();
            // Standard input, the one descriptor left open but output and error.
            // SAFETY: write reads one byte of a static array, and fd 0 is this process's own.
            #[allow(unsafe_code)]
            let _ = unsafe { libc::write(0, b"x".as_ptr().cast(), 1) };
            DONE
        }
        _ => 0,
    };
    std::process::exit(ended);
}

#[test]
fn a_confined_child_still_draws_and_answers() {
    assert_eq!(probed("draw").code(), Some(DONE), "it holds memory and writes its answer, then ends as it says");
}

#[test]
fn only_standard_input_output_and_error_stay_open() {
    assert_eq!(probed("descriptors").code(), Some(DONE));
}

#[test]
fn a_confined_child_opens_and_writes_no_file() {
    assert!(held_back(probed("open")));
    assert!(held_back(probed("file")));
}

#[test]
fn a_confined_child_reaches_no_network() {
    assert!(held_back(probed("network")));
    assert!(held_back(probed("elsewhere")));
}

#[test]
fn a_confined_child_starts_no_program_and_signals_no_other() {
    assert!(held_back(probed("program")));
    assert!(held_back(probed("another process")));
}

#[test]
fn a_confined_child_under_its_limits_too_gets_nowhere() {
    assert!(held_back(probed("limits")));
}

#[cfg(target_os = "linux")]
#[test]
fn a_confined_child_that_writes_but_to_its_output_or_error_is_ended() {
    assert!(held_back(probed("write elsewhere")));
}

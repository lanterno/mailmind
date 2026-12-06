//! Keying connections at once, the moment a process first opens a database (#70).
//!
//! SQLite counts itself started before SQLCipher's activation (`sqlcipher_extra_init`) is done, so a thread that
//! opened a connection meanwhile keyed it against a SQLCipher not yet active, and the key was refused with
//! SQLCipher's catch-all words. That happens once in a process, at its start, so each round here is a process of its
//! own: this test binary run again, with only the child test, which keys several new databases at once. The window
//! is short (on Linux, where it was seen, a round without the fix fails about one time in a hundred, more under
//! load), so there are many rounds, several running at once.

#![allow(clippy::unwrap_used)]

use std::process::{Command, Stdio};
use std::sync::{Arc, Barrier};
use std::thread;

use mm_store::{DbKey, Store};

/// Set in a child process: the child test runs only there.
const CHILD: &str = "MM_STORE_KEYING_CHILD";

const THREADS: usize = 16;
const ROUNDS: usize = 200;
const AT_ONCE: usize = 8;

#[test]
fn connections_keyed_at_once_as_a_process_starts_are_each_keyed() {
    if std::env::var_os(CHILD).is_some() {
        return;
    }
    let exe = std::env::current_exe().unwrap();
    for batch in 0..ROUNDS / AT_ONCE {
        let children: Vec<_> = (0..AT_ONCE)
            .map(|_| {
                Command::new(&exe)
                    .args(["--exact", "keyed_at_once_in_a_new_process", "--nocapture", "--test-threads=1"])
                    .env(CHILD, "1")
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for child in children {
            let out = child.wait_with_output().unwrap();
            assert!(
                out.status.success(),
                "batch {batch}: {}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

/// The child: no connection is open in this process yet, and several are opened and keyed at once, a new file for
/// some, a database in memory (which opens sooner, so meets the window more often) for the rest.
#[test]
fn keyed_at_once_in_a_new_process() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let start = Arc::new(Barrier::new(THREADS));
    let keyed: Vec<_> = (0..THREADS)
        .map(|n| {
            let path = (n % 4 == 0).then(|| dir.path().join(format!("mailmind-{n}.db")));
            let start = Arc::clone(&start);
            thread::spawn(move || {
                let key = DbKey::from_bytes([0x5e; 32]);
                start.wait();
                let store = match path {
                    Some(path) => Store::open(&path, &key),
                    None => Store::open_in_memory(&key),
                };
                store.map(|_| ())
            })
        })
        .collect();
    for (n, each) in keyed.into_iter().enumerate() {
        let opened = each.join().unwrap();
        assert!(opened.is_ok(), "thread {n}: {opened:?}");
    }
}

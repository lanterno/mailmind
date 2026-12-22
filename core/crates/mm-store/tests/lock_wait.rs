//! A block of work waits for a lock another connection holds as long as `busy_timeout` says, from its first read of
//! the file on: a connection keyed and readied waits there too, not only once its pragmas are set, where the driver's
//! own wait is five seconds. A connection that closes last checkpoints the log under an exclusive lock, so on a busy
//! machine a block that opens then meets one. Blocks that write go in the order they were asked for.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_store::{Database, DbKey};
use rusqlite::Connection;

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_620_800_000_000)
    }
}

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

const KEY: [u8; 32] = [0x5e; 32];
/// Longer than the driver's own five seconds.
const HELD: Duration = Duration::from_secs(6);

#[test]
fn a_block_opened_while_another_connection_holds_the_file_waits_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailmind.db");
    let database = Database::new(path.clone(), DbKey::from_bytes(KEY), Arc::new(Open));
    database.ready(&Frozen).unwrap();
    let (held, holding) = mpsc::channel();
    let holder = std::thread::spawn(move || {
        let c = Connection::open(&path).unwrap();
        c.execute_batch(&format!("PRAGMA key = \"x'{}'\";", "5e".repeat(32))).unwrap();
        // The whole file, as a connection that closes last holds it while it checkpoints the log.
        c.execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; SELECT count(*) FROM sqlite_master; COMMIT;")
            .unwrap();
        held.send(()).unwrap();
        std::thread::sleep(HELD);
        drop(c);
    });
    holding.recv().unwrap();
    let began = Instant::now();
    let tables: i64 = database.read(|c| c.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))).unwrap();
    assert!(tables > 0);
    assert!(began.elapsed() >= HELD - Duration::from_secs(1), "it waited for the lock");
    holder.join().unwrap();
}

#[test]
fn blocks_that_write_go_in_the_order_they_were_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailmind.db");
    let database = Arc::new(Database::new(path, DbKey::from_bytes(KEY), Arc::new(Open)));
    database.ready(&Frozen).unwrap();
    let (writes, writing) = mpsc::channel();
    let holder = {
        let database = database.clone();
        std::thread::spawn(move || {
            let held = |_: &Connection| {
                writes.send(()).unwrap();
                // Long enough that the first to wait looks for the lock seldom, and the last often.
                std::thread::sleep(Duration::from_secs(1));
                Ok(())
            };
            database.write(held).unwrap();
        })
    };
    writing.recv().unwrap();
    let (wrote, order) = mpsc::channel();
    let asked = (0..5).map(|n| {
        let (database, wrote) = (database.clone(), wrote.clone());
        let writes = move |_: &Connection| {
            wrote.send(n).unwrap();
            Ok(())
        };
        let writer = std::thread::spawn(move || database.write(writes).unwrap());
        std::thread::sleep(Duration::from_millis(150));
        writer
    });
    let asked: Vec<_> = asked.collect();
    for writer in asked {
        writer.join().unwrap();
    }
    holder.join().unwrap();
    drop(wrote);
    assert_eq!(order.iter().collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
}

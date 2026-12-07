use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use mm_kernel::Refusal;
use mm_kernel::seams::Secret;
use rusqlite::Connection;
use zeroize::Zeroizing;

/// The key that opens a database: 32 bytes, which the platform's key store hands over. It never prints, and its
/// bytes are wiped when it is dropped.
pub struct DbKey(Zeroizing<[u8; 32]>);

impl DbKey {
    pub const SIZE: usize = 32;

    pub fn from_bytes(bytes: [u8; 32]) -> DbKey {
        DbKey(Zeroizing::new(bytes))
    }

    /// A key written as 64 hex digits, as `MAILMIND_DB_KEY` holds it.
    pub fn from_hex(text: &str) -> Result<DbKey, Refusal> {
        let text = text.trim().as_bytes();
        if text.len() != DbKey::SIZE * 2 {
            return Err(Refusal::invalid("a database key is 64 hex digits"));
        }
        let mut key = DbKey(Zeroizing::new([0u8; 32]));
        let (pairs, _) = text.as_chunks::<2>();
        for (byte, [high, low]) in key.0.iter_mut().zip(pairs) {
            *byte = (digit(*high)? << 4) | digit(*low)?;
        }
        Ok(key)
    }

    /// A new key, its bytes written in place by `fill` (the system's random source), so no copy of them is left
    /// behind.
    pub fn filled<E>(fill: impl FnOnce(&mut [u8]) -> Result<(), E>) -> Result<DbKey, E> {
        let mut key = DbKey(Zeroizing::new([0u8; 32]));
        fill(&mut key.0[..])?;
        Ok(key)
    }

    /// The key as 64 hex digits, as `MAILMIND_DB_KEY` and the Keychain hold it.
    pub fn hex(&self) -> Secret {
        let mut text = String::with_capacity(DbKey::SIZE * 2);
        for byte in self.0.iter() {
            text.push(hex(byte >> 4));
            text.push(hex(byte & 0x0f));
        }
        Secret::new(text)
    }

    /// Key `conn` with this key, once SQLCipher is active in this process (`active`). Every connection the store
    /// opens is keyed here.
    pub(crate) fn apply(&self, conn: &Connection) -> rusqlite::Result<()> {
        active()?;
        conn.execute_batch(&self.pragma())
    }

    /// The statement that keys a connection: the raw key, so SQLCipher derives nothing from it.
    fn pragma(&self) -> Zeroizing<String> {
        let mut text = Zeroizing::new(String::with_capacity(80));
        text.push_str("PRAGMA key = \"x'");
        for byte in self.0.iter() {
            text.push(hex(byte >> 4));
            text.push(hex(byte & 0x0f));
        }
        text.push_str("'\";");
        text
    }
}

impl fmt::Debug for DbKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DbKey(..)")
    }
}

/// What is known of SQLCipher's activation in this process: once it is active it stays so, and once it has failed it
/// never runs again (SQLite counts itself started before it runs, so no later open runs it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Activation {
    Unknown,
    Active,
    Failed,
}

static ACTIVATION: Mutex<Activation> = Mutex::new(Activation::Unknown);

/// How many times to look for SQLCipher active, a millisecond apart: it takes milliseconds to activate.
const TRIES: u32 = 5000;

/// Wait until SQLCipher is active in this process, so that a key given to a connection is taken (#70).
///
/// SQLCipher activates itself as SQLite starts, the first time a process opens a connection: it sets up its crypto
/// provider and seeds its random source (`sqlcipher_extra_init`). But SQLite counts itself started before that is
/// done, and runs it outside its own lock, so a second thread that opens a connection meanwhile goes straight on, and
/// keying that connection fails with SQLCipher's catch-all words about `PRAGMA key`: SQLCipher refuses a key until
/// it is active. It was seen on Linux, where OpenSSL's first random bytes take long enough, with several databases
/// keyed at once as a process started.
///
/// So until a key has been taken, keying waits here, one thread at a time, and keys a connection in memory first.
/// The thread that opened the process's first connection ran the activation as it opened it, so for that thread the
/// key is taken at once; another thread that came here while the activation was still running tries again each
/// millisecond until it is done. An activation that never finishes (its crypto provider refused) is a storage error
/// in words of its own, and since SQLCipher never runs it again in the process, every keying after says so at once
/// rather than wait again. The browser's build has one thread, which ran the activation as it opened its first
/// connection, so there nothing is waited for.
fn active() -> rusqlite::Result<()> {
    activated(&ACTIVATION, probe, TRIES)
}

/// `active`, with what it knows, how it looks and how many times.
fn activated(known: &Mutex<Activation>, probe: impl Fn() -> rusqlite::Result<()>, tries: u32) -> rusqlite::Result<()> {
    let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
    match *known {
        Activation::Active => return Ok(()),
        Activation::Failed => return Err(not_started()),
        Activation::Unknown => {}
    }
    for tried in 1..=tries {
        if probe().is_ok() {
            *known = Activation::Active;
            return Ok(());
        }
        if tried == tries || cfg!(target_arch = "wasm32") {
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
    *known = Activation::Failed;
    Err(not_started())
}

fn not_started() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
        Some("the database's encryption did not start".into()),
    )
}

/// A connection in memory keyed and read, which only an active SQLCipher does. Its key is never written anywhere.
fn probe() -> rusqlite::Result<()> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch(&DbKey::from_bytes([0; 32]).pragma())?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))?;
    Ok(())
}

fn digit(c: u8) -> Result<u8, Refusal> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(Refusal::invalid("a database key is 64 hex digits")),
    }
}

fn hex(n: u8) -> char {
    char::from(b"0123456789abcdef"[usize::from(n)])
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn failing() -> rusqlite::Result<()> {
        Err(rusqlite::Error::InvalidQuery)
    }

    #[test]
    fn an_activation_that_failed_is_not_waited_for_again() {
        let known = Mutex::new(Activation::Unknown);
        let looked = Cell::new(0);
        let probe = || {
            looked.set(looked.get() + 1);
            failing()
        };
        assert!(activated(&known, probe, 3).is_err());
        assert_eq!(looked.get(), 3);
        let refused = activated(&known, probe, 3).unwrap_err();
        assert_eq!(looked.get(), 3, "said at once, with nothing looked at");
        assert!(refused.to_string().contains("the database's encryption did not start"), "{refused}");
    }

    #[test]
    fn an_activation_seen_once_is_never_looked_for_again() {
        let known = Mutex::new(Activation::Unknown);
        let looked = Cell::new(0);
        let probe = || {
            looked.set(looked.get() + 1);
            if looked.get() < 2 { failing() } else { Ok(()) }
        };
        assert!(activated(&known, probe, 3).is_ok());
        assert!(activated(&known, probe, 3).is_ok());
        assert_eq!(looked.get(), 2);
    }
}

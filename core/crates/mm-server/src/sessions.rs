//! Webmail sign-in sessions, kept in memory, and the rate limits on what a session or the sign-in asks.
//!
//! A session is what the browser's cookie names once a person has signed in through the provider: whose it is, the
//! CSRF token every change in it must carry, when it began and when it was last used, and the live event streams it
//! holds open. Its id is 32 bytes from the operating system's random source, in URL-safe base64; only the id's SHA-256
//! is kept, so the table names no cookie a browser could present.
//!
//! Sessions are never written anywhere: no session secret is ever at rest, and a restart or an update signs everyone
//! out, which the page turns into a sign-in as it does any other 401. A session ends after `IDLE` unused, `LIFETIME`
//! after it began whatever its use, when the person signs out, or when a person's `PER_PERSON + 1`th begins (the
//! oldest of theirs ends). Each sign-in rotates the id: a new session, and the one the browser came with ended. Every
//! time is read from the `Clock` seam, so a test moves it.
//!
//! `RateLimit` is a token bucket for each key and one for everyone. MailMind reads no X-Forwarded-For, so it never
//! knows who asks from where: its limits are global or per session, and the provider limits its own sign-in by the
//! real address its proxy passes it.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::http::HeaderMap;
use mm_kernel::seams::{Clock, Moment};
use sha2::{Digest, Sha256};
use tokio::task::AbortHandle;
use zeroize::Zeroizing;

/// The session cookie's name in an install: `__Host-` makes a browser keep it only when it is Secure, has Path=/
/// and names no Domain, so no other host, and no plain-HTTP page, can set or read it.
pub const COOKIE: &str = "__Host-mm_session";
/// A session unused this long has ended.
pub const IDLE: Duration = Duration::from_secs(12 * 60 * 60);
/// A session this old has ended, however recently it was used.
pub const LIFETIME: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// The sessions a person holds at once: another one ends the oldest.
pub const PER_PERSON: usize = 10;
/// The characters of an id as it is drawn: 32 bytes in URL-safe base64 without padding.
const ID_LENGTH: usize = 43;

/// A session's id as the cookie carries it: shown only by `expose`, never by Debug, and wiped once dropped.
pub struct SessionId(Zeroizing<String>);

impl SessionId {
    /// The id, for the cookie that carries it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionId(..)")
    }
}

/// A live session, as `find` answers it.
#[derive(Clone, PartialEq, Eq)]
pub struct Session {
    /// The id's SHA-256 in hex: names the session in this process (a rate limit's key) and tells nobody its id.
    pub key: String,
    /// Whose session it is.
    pub person: String,
    /// The CSRF token every change in this session carries.
    pub csrf: String,
    pub created: Moment,
    pub last_seen: Moment,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("person", &self.person)
            .field("created", &self.created)
            .field("last_seen", &self.last_seen)
            .finish_non_exhaustive()
    }
}

/// A session just begun: its id, for the cookie, and the session.
#[derive(Debug)]
pub struct Begun {
    pub id: SessionId,
    pub session: Session,
}

/// A session as it is kept: everything `find` answers, and the event streams it holds open.
struct Kept {
    session: Session,
    streams: Vec<AbortHandle>,
}

impl Kept {
    /// Unused for `IDLE` or begun `LIFETIME` ago, at `now`. A clock that went back counts as no time passed.
    fn ended(&self, now: Moment) -> bool {
        elapsed(self.session.last_seen, now) >= IDLE || elapsed(self.session.created, now) >= LIFETIME
    }

    /// End its streams: each one's task stops at its next await.
    fn hang_up(self) {
        for stream in self.streams {
            stream.abort();
        }
    }
}

fn elapsed(since: Moment, now: Moment) -> Duration {
    Duration::from_micros(u64::try_from(now.micros().saturating_sub(since.micros())).unwrap_or(0))
}

/// What the table keys a session by: its id's SHA-256.
type Key = [u8; 32];

fn key_of(id: &str) -> Key {
    Sha256::digest(id.as_bytes()).into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Every live session of this process.
pub struct Sessions {
    clock: Arc<dyn Clock>,
    cookie: String,
    kept: Mutex<HashMap<Key, Kept>>,
}

impl fmt::Debug for Sessions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sessions").field("cookie", &self.cookie).finish_non_exhaustive()
    }
}

impl Sessions {
    /// No sessions yet, timed by `clock`, carried by the cookie named `cookie`: `COOKIE` in an install. Only a test
    /// launcher names another, for a browser that would keep no `__Host-` cookie on its loopback address.
    pub fn new(clock: Arc<dyn Clock>, cookie: &str) -> Sessions {
        Sessions { clock, cookie: cookie.to_owned(), kept: Mutex::default() }
    }

    fn kept(&self) -> MutexGuard<'_, HashMap<Key, Kept>> {
        // A thread that panicked holding it left the table whole: each change is one insert or remove.
        self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A new session for `person`, with an id and a CSRF token of its own. When the person already holds
    /// `PER_PERSON` live sessions, the oldest of them ends.
    pub fn begin(&self, person: &str) -> Result<Begun, getrandom::Error> {
        let id = SessionId(Zeroizing::new(crate::perimeter::new_token()?));
        let csrf = crate::perimeter::new_token()?;
        let now = self.clock.now();
        let key = key_of(id.expose());
        let session = Session { key: hex(&key), person: person.to_owned(), csrf, created: now, last_seen: now };
        let mut kept = self.kept();
        let mut theirs: Vec<(Moment, Key)> = Vec::new();
        let mut gone: Vec<Key> = Vec::new();
        for (k, held) in kept.iter() {
            if held.ended(now) {
                gone.push(*k);
            } else if held.session.person == person {
                theirs.push((held.session.created, *k));
            }
        }
        theirs.sort();
        let over = (theirs.len() + 1).saturating_sub(PER_PERSON);
        gone.extend(theirs.iter().take(over).map(|(_, k)| *k));
        for k in gone {
            if let Some(held) = kept.remove(&k) {
                held.hang_up();
            }
        }
        kept.insert(key, Kept { session: session.clone(), streams: Vec::new() });
        Ok(Begun { id, session })
    }

    /// A new session for `person` in place of the one `old` names, if any: every sign-in gets a new id, so an id
    /// someone planted before it never becomes a signed-in one.
    pub fn rotate(&self, old: Option<&str>, person: &str) -> Result<Begun, getrandom::Error> {
        if let Some(old) = old {
            self.end(old);
        }
        self.begin(person)
    }

    /// The live session `id` names, now marked used. One that has ended is forgotten, and its streams end.
    pub fn find(&self, id: &str) -> Option<Session> {
        let key = key_of(id);
        let now = self.clock.now();
        let mut kept = self.kept();
        if kept.get(&key)?.ended(now) {
            if let Some(held) = kept.remove(&key) {
                held.hang_up();
            }
            return None;
        }
        let held = kept.get_mut(&key)?;
        held.session.last_seen = now;
        Some(held.session.clone())
    }

    /// End the session `id` names, and its streams. False when there was none.
    pub fn end(&self, id: &str) -> bool {
        let held = self.kept().remove(&key_of(id));
        held.map(Kept::hang_up).is_some()
    }

    /// End every session of `person`, and their streams: how many there were.
    pub fn end_person(&self, person: &str) -> usize {
        self.remove_where(|held| held.session.person == person)
    }

    /// Forget every session that has ended, and end their streams: how many.
    pub fn sweep(&self) -> usize {
        let now = self.clock.now();
        self.remove_where(|held| held.ended(now))
    }

    fn remove_where(&self, doomed: impl Fn(&Kept) -> bool) -> usize {
        let mut kept = self.kept();
        let keys: Vec<Key> = kept.iter().filter(|(_, held)| doomed(held)).map(|(k, _)| *k).collect();
        for k in &keys {
            if let Some(held) = kept.remove(k) {
                held.hang_up();
            }
        }
        keys.len()
    }

    /// Tie an event stream's task to the live session `id` names, so it ends with the session. False, with the
    /// stream aborted, when there is no such session.
    pub fn hold_stream(&self, id: &str, stream: AbortHandle) -> bool {
        let now = self.clock.now();
        let mut kept = self.kept();
        match kept.get_mut(&key_of(id)).filter(|held| !held.ended(now)) {
            Some(held) => {
                held.streams.retain(|s| !s.is_finished());
                held.streams.push(stream);
                true
            }
            None => {
                stream.abort();
                false
            }
        }
    }

    /// The people with a live session, each once, in order.
    pub fn people(&self) -> Vec<String> {
        let now = self.clock.now();
        let mut people: Vec<String> =
            self.kept().values().filter(|held| !held.ended(now)).map(|held| held.session.person.clone()).collect();
        people.sort();
        people.dedup();
        people
    }

    /// How many sessions are kept, live or not yet swept.
    pub fn count(&self) -> usize {
        self.kept().len()
    }

    /// The Set-Cookie value that hands a browser the session `id`. It lasts as long as the browser's session: the
    /// server ends it sooner.
    pub fn cookie(&self, id: &SessionId) -> String {
        format!("{}={}; Path=/; Secure; HttpOnly; SameSite=Lax", self.cookie, id.expose())
    }

    /// The Set-Cookie value that makes a browser drop the session cookie.
    pub fn clearing_cookie(&self) -> String {
        format!("{}=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0", self.cookie)
    }

    /// The session id a request's Cookie headers carry, if one is shaped as this server draws them.
    pub fn id_in<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        headers
            .get_all("cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(name, _)| *name == self.cookie)
            .map(|(_, value)| value)
            .filter(|value| {
                value.len() == ID_LENGTH && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
    }
}

/// How long to wait before a rate limit lets another request through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wait(pub Duration);

impl Wait {
    /// In whole seconds, rounded up, for a Retry-After header.
    pub fn seconds(self) -> u64 {
        self.0.as_secs() + u64::from(self.0.subsec_nanos() > 0)
    }
}

/// Token buckets of `burst` tokens, each refilling one token every `every`: one for everyone (`take`) and one for
/// each key (`take_for`), a session's key for instance.
///
/// Each bucket is kept as the moment it will be full again (the generic cell rate algorithm), so a full one is none
/// at all and is forgotten.
pub struct RateLimit {
    clock: Arc<dyn Clock>,
    burst: i64,
    every: i64,
    global: Mutex<i64>,
    keyed: Mutex<HashMap<String, i64>>,
}

impl fmt::Debug for RateLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RateLimit")
            .field("burst", &self.burst)
            .field("every_micros", &self.every)
            .finish_non_exhaustive()
    }
}

/// Keyed buckets kept before the full ones are forgotten.
const KEYS_BEFORE_PRUNING: usize = 1024;

impl RateLimit {
    /// Buckets of `burst` tokens (at least one), each refilled one token every `every` (at least a microsecond).
    pub fn new(clock: Arc<dyn Clock>, burst: u32, every: Duration) -> RateLimit {
        RateLimit {
            clock,
            burst: i64::from(burst.max(1)),
            every: i64::try_from(every.as_micros()).unwrap_or(i64::MAX).max(1),
            global: Mutex::new(i64::MIN),
            keyed: Mutex::default(),
        }
    }

    /// Take a token from the bucket everyone shares, or say how long until one is there.
    pub fn take(&self) -> Result<(), Wait> {
        let now = self.clock.now().micros();
        let mut full_at = self.global.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.take_from(&mut full_at, now)
    }

    /// Take a token from `key`'s bucket, or say how long until one is there.
    pub fn take_for(&self, key: &str) -> Result<(), Wait> {
        let now = self.clock.now().micros();
        let mut keyed = self.keyed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if keyed.len() >= KEYS_BEFORE_PRUNING {
            keyed.retain(|_, full_at| *full_at > now);
        }
        let full_at = keyed.entry(key.to_owned()).or_insert(i64::MIN);
        self.take_from(full_at, now)
    }

    /// Forget `key`'s bucket: its session has ended.
    pub fn forget(&self, key: &str) {
        self.keyed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(key);
    }

    /// A bucket that will be full at `full_at` holds `burst - (full_at - now) / every` tokens; taking one moves
    /// `full_at` on by `every`. Refused when that would leave fewer than none.
    fn take_from(&self, full_at: &mut i64, now: i64) -> Result<(), Wait> {
        let from = (*full_at).max(now);
        let then = from.saturating_add(self.every);
        let allowed = now.saturating_add(self.burst.saturating_mul(self.every));
        if then > allowed {
            let micros = u64::try_from(then - allowed).unwrap_or(0);
            return Err(Wait(Duration::from_micros(micros)));
        }
        *full_at = then;
        Ok(())
    }
}

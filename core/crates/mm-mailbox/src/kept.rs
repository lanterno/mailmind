//! Each account's connections kept between the jobs that use them (#5, #54): a person's reads and changes, Undo, the
//! body backfill, reconcile, a sweep and the outbox's copies reuse one login, and the background sync, a first scan's
//! older mail and the folder rail another, rather than each making its own.
//!
//! - Each account has two places (`Lane`). The jobs' connection is lent only to a job holding the account's gate
//!   (`Gates::holds`); the background's to any session opened without it (the sync, a first scan's older mail, the
//!   folder rail), so a long sync never keeps a person's next job waiting for its connection, nor a job the sync. Each
//!   is lent once at a time, so no two sessions use one at once. A session that finds its own lent takes the
//!   background's where a job holding the gate asks and that one is free; else it gets a connection of its own,
//!   logged out after, as before. IDLE keeps one of its own, outside these (`realtime`).
//! - It is checked before each lending. One that has served long enough for its provider (`Keeping`: ten minutes or
//!   200 lendings; on Proton Bridge, which allows few connections and drops them sooner, 90 seconds or 40), or that
//!   doesn't answer a NOOP within `CHECK_SECONDS`, is closed and a new one opened: a server's idle timeout, which
//!   RFC 3501 puts at 30 minutes at least, never meets a borrower. One kept that has served long enough is also logged
//!   out within `SWEEP_SECONDS` of it (`retire_spent`), so none is left logged in until its next lending.
//! - A lending starts with no folder selected: a command that needs one before the borrower selects one is refused,
//!   as a new connection's would be, so no job acts on the folder the one before it left selected. A lending that
//!   selected one ends with UNSELECT where the server offers it (RFC 3691; never CLOSE, which expunges), so the server
//!   holds no folder open between jobs.
//! - CONDSTORE is enabled for the first job that asks for it (one that reads by MODSEQ), not as the connection opens,
//!   so a connection no such job borrows never has the server add MODSEQ to its answers. ENABLE can't follow a SELECT,
//!   so a server that offers no UNSELECT, where a job's folder stays selected after it, is asked as the connection
//!   opens, as before.
//! - A folder a person makes, renames or deletes goes on it too. One renamed or deleted that the connection has
//!   selected on the server, whichever lending selected it, or a folder inside that one, leaves a session servers treat
//!   differently (some end it): nothing more is asked of that folder in the lending, and the connection is logged out
//!   as it comes back rather than kept.
//! - One lost, or failing otherwise, while lent is closed and not kept.
//! - A wake or a change of network (`woke`) closes them all at once, saying nothing to servers that may be gone; a
//!   change to an account, or its removal (`forget`), closes both of its own; and a quit (`close`) logs them all out
//!   together, waiting `QUIT_SECONDS` at most.
//!
//! What it counts, and how each connection stands, is `stats`: counts, ages and lanes, never an account.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use mm_kernel::errors::Fault;
use mm_kernel::seams::Clock;

use crate::gates::Gates;
use crate::ports::{MailSession, SessionError};
use crate::roles::Folder;
use crate::session::{Headers, Landed, MailServer, MailServers, Opening, Search, Selected, ServerError};

/// What a kept connection waits for its NOOP before it is given up for a new one.
pub const CHECK_SECONDS: u64 = 10;
/// What a LOGOUT waits for its answer as a kept connection closes: a quit, or an account changed, waits no longer on a
/// server that has gone quiet.
pub const LOGOUT_SECONDS: u64 = 3;
/// What a quit waits, at most, for the LOGOUTs it sends together: a Mac whose network went away quits this soon, however
/// many accounts it has.
pub const QUIT_SECONDS: u64 = LOGOUT_SECONDS + 1;
/// How often a worker logs out the kept connections that have served long enough (`KeptServers::retire_spent`).
pub const SWEEP_SECONDS: i64 = 30;

/// What a server says to a command that needs a folder selected before one is: a refusal, which mm-imap names
/// `error`, as it names every NO and BAD.
const NO_FOLDER: ServerError = ServerError::Refused("error");

/// How long a kept connection may serve before it is replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keeping {
    /// Seconds since it was opened.
    pub seconds: i64,
    /// Lendings.
    pub lendings: u32,
}

impl Keeping {
    /// Well inside a server's idle timeout.
    pub const USUAL: Keeping = Keeping { seconds: 600, lendings: 200 };
    /// Proton Bridge, or a server like it on this machine: it allows few connections and drops them sooner.
    pub const BRIDGE: Keeping = Keeping { seconds: 90, lendings: 40 };

    /// Whether a connection `age` microseconds old, lent `lendings` times, has served long enough.
    pub fn spent(self, age: i64, lendings: u32) -> bool {
        age > self.seconds.saturating_mul(1_000_000) || lendings >= self.lendings
    }
}

/// What the keeper needs to know of the accounts.
pub trait KeptAccounts: Send + Sync + fmt::Debug {
    /// How long `account`'s connection may serve; None where the configuration holds no such account, whose
    /// connection is never kept.
    fn keeping(&self, account: &str) -> Result<Option<Keeping>, Fault>;
}

/// Which of an account's two connections kept: the jobs', or the background's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Lane {
    /// Lent only to a job holding the account's gate.
    Jobs,
    /// Lent to a session opened without the gate, or to a job's second one.
    Background,
}

impl Lane {
    /// Its name, as `/api/debug/pool` says it.
    pub fn name(self) -> &'static str {
        match self {
            Lane::Jobs => "jobs",
            Lane::Background => "background",
        }
    }
}

/// Where a connection is kept: an account's lane.
type Place = (String, Lane);

/// A connection kept, and what is known of it.
struct Kept {
    server: Box<dyn MailServer>,
    /// When it was opened, in the clock's microseconds.
    born: i64,
    lendings: u32,
    /// What ENABLE CONDSTORE answered; None until a job asks for it.
    condstore: Option<bool>,
    /// The wake it was opened after: one opened before the latest is closed.
    generation: u64,
    /// The folder selected on it, by whichever lending, as the server holds it until the next SELECT; None for none.
    folder: Option<String>,
}

impl Kept {
    /// Close it: a LOGOUT, waited for briefly, where the server is likely there to answer; else at once.
    fn close(mut self, politely: bool) {
        if politely {
            self.server.set_timeout(LOGOUT_SECONDS);
            self.server.logout();
        } else {
            self.server.shutdown();
        }
    }
}

/// An account's place for one of its kept connections.
#[derive(Default)]
struct Slot {
    /// A job has it now, or holds the place to open it.
    lent: AtomicBool,
    kept: Mutex<Option<Kept>>,
}

fn locked<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each change under these locks is whole by the time it is let go.
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a lending's return needs to know: whether the connection may be kept.
#[derive(Default)]
struct Shared {
    slots: Mutex<HashMap<Place, Arc<Slot>>>,
    generation: AtomicU64,
    closed: AtomicBool,
    counts: Mutex<Counts>,
}

/// What the keeper has done, counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Connections opened to keep.
    pub created: u64,
    /// Lendings of one kept.
    pub reused: u64,
    /// Kept ones that didn't answer their NOOP.
    pub validate_fail: u64,
    /// Ones lost or failing while lent, closed rather than kept.
    pub discard_dirty: u64,
}

/// How one account's place stands, with no account named.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotStats {
    pub lane: Lane,
    /// A connection is kept there, or lent.
    pub open: bool,
    pub lendings: u32,
    /// Seconds since it was opened, when one is.
    pub age: Option<f64>,
}

/// What `stats` says.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptStats {
    pub counts: Counts,
    pub slots: Vec<SlotStats>,
}

impl Shared {
    fn count(&self, what: impl FnOnce(&mut Counts)) {
        what(&mut locked(&self.counts));
    }
}

/// Sessions on each account's server, as `opener` opens them, with two connections kept for each account: one
/// between the jobs that hold its gate, one between the sessions opened without it (`Lane`).
pub struct KeptServers {
    opener: Arc<dyn MailServers>,
    gates: Arc<dyn Gates>,
    accounts: Arc<dyn KeptAccounts>,
    clock: Arc<dyn Clock>,
    shared: Arc<Shared>,
}

impl fmt::Debug for KeptServers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeptServers").finish_non_exhaustive()
    }
}

/// What wires KeptServers.
#[derive(Debug)]
pub struct KeptParts {
    /// Where a new connection comes from: logged in, read-only in a process that only reads.
    pub opener: Arc<dyn MailServers>,
    pub gates: Arc<dyn Gates>,
    pub accounts: Arc<dyn KeptAccounts>,
    pub clock: Arc<dyn Clock>,
}

impl KeptServers {
    pub fn new(parts: KeptParts) -> KeptServers {
        let KeptParts { opener, gates, accounts, clock } = parts;
        KeptServers { opener, gates, accounts, clock, shared: Arc::default() }
    }

    fn slot(&self, place: &Place) -> Arc<Slot> {
        locked(&self.shared.slots).entry(place.clone()).or_default().clone()
    }

    /// `slot`, made for a lending that keeps nothing, goes again, unless it keeps or lends a connection now.
    fn let_go(&self, place: &Place, slot: &Arc<Slot>) {
        let mut slots = locked(&self.shared.slots);
        let idle = !slot.lent.load(Ordering::SeqCst) && locked(&slot.kept).is_none();
        if idle && slots.get(place).is_some_and(|now| Arc::ptr_eq(now, slot)) {
            slots.remove(place);
        }
    }

    /// The kept connection, checked, or a new one: the caller holds the slot.
    fn take(&self, slot: &Slot, account: &str, keeping: Keeping, timeout: u64) -> Result<Kept, ServerError> {
        let now = self.clock.now().micros();
        let generation = self.shared.generation.load(Ordering::SeqCst);
        let held = locked(&slot.kept).take();
        if let Some(mut kept) = held {
            if kept.generation != generation {
                kept.close(false);
            } else if keeping.spent(now.saturating_sub(kept.born), kept.lendings) {
                kept.close(true);
            } else {
                kept.server.set_timeout(CHECK_SECONDS);
                if kept.server.noop().is_ok() {
                    kept.server.set_timeout(timeout);
                    kept.lendings += 1;
                    self.shared.count(|c| c.reused += 1);
                    return Ok(kept);
                }
                self.shared.count(|c| c.validate_fail += 1);
                kept.close(false);
            }
        }
        let mut server = self.opener.open(account, timeout)?;
        // ENABLE goes only before any folder is selected. Where UNSELECT gives each job a connection with none, it waits
        // for a job that asks; where it doesn't, it goes now, so a job that asks for CONDSTORE later finds it already.
        let condstore = if offers_unselect(&server.capabilities()) {
            None
        } else {
            match server.enable_condstore() {
                Ok(on) => Some(on),
                Err(e) => {
                    server.shutdown();
                    return Err(e);
                }
            }
        };
        self.shared.count(|c| c.created += 1);
        Ok(Kept { server, born: now, lendings: 1, condstore, generation, folder: None })
    }

    /// A wake or a change of network: every connection kept is closed now, without a LOGOUT, since its server may be
    /// gone; one lent is closed as it comes back. The next job opens a new one.
    pub fn woke(&self) {
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        let slots: Vec<Arc<Slot>> = locked(&self.shared.slots).values().cloned().collect();
        for slot in slots {
            let held = locked(&slot.kept).take();
            if let Some(kept) = held {
                kept.close(false);
            }
        }
    }

    /// `account` changed, or was removed: its connections, logged in as it was, are logged out now, or as each comes
    /// back if it is lent or a job is opening it now. None is kept for it until a job opens one after.
    pub fn forget(&self, account: &str) {
        let slots: Vec<Arc<Slot>> = {
            let mut slots = locked(&self.shared.slots);
            [Lane::Jobs, Lane::Background]
                .iter()
                .filter_map(|&lane| slots.remove(&(account.to_owned(), lane)))
                .collect()
        };
        for slot in slots {
            let held = locked(&slot.kept).take();
            if let Some(kept) = held {
                kept.close(true);
            }
        }
    }

    /// The app is closing: the connections kept are logged out all at once, each on a thread of its own, and the quit
    /// waits `QUIT_SECONDS` at most for them; one whose server doesn't answer by then is left to whoever ends it. One
    /// lent is logged out as it comes back. None is kept after.
    pub fn close(&self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        let slots: Vec<Arc<Slot>> = locked(&self.shared.slots).drain().map(|(_, slot)| slot).collect();
        let held: Vec<Kept> = slots.iter().filter_map(|slot| locked(&slot.kept).take()).collect();
        let deadline = Instant::now() + Duration::from_secs(QUIT_SECONDS);
        let (done, all_done) = mpsc::channel();
        let mut going = 0;
        for kept in held {
            let done = done.clone();
            let logout = move || {
                kept.close(true);
                let _ = done.send(());
            };
            // Where no thread can be had, the connection closes as it drops, without a LOGOUT.
            if std::thread::Builder::new().name("kept-logout".to_owned()).spawn(logout).is_ok() {
                going += 1;
            }
        }
        for _ in 0..going {
            if all_done.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_err() {
                break;
            }
        }
    }

    /// Log out each connection kept, and not lent now, that has served long enough for its provider (`Keeping`),
    /// rather than leave it logged in until the next lending finds it so: on Proton Bridge, whose connections serve 90
    /// seconds while the periodic sync comes every five minutes, the background's would otherwise hold one of the few
    /// connections Bridge allows for most of each wait, only to be replaced. A worker asks this every
    /// `SWEEP_SECONDS`. Says how many it logged out.
    pub fn retire_spent(&self) -> usize {
        let now = self.clock.now().micros();
        let slots: Vec<(Place, Arc<Slot>)> =
            locked(&self.shared.slots).iter().map(|(place, slot)| (place.clone(), slot.clone())).collect();
        let mut closed = 0;
        for ((account, _), slot) in slots {
            // An account no longer configured, or one that can't be read now, is left to its next lending.
            let Ok(Some(keeping)) = self.accounts.keeping(&account) else { continue };
            let spent = {
                let mut kept = locked(&slot.kept);
                let spent =
                    kept.as_ref().is_some_and(|kept| keeping.spent(now.saturating_sub(kept.born), kept.lendings));
                if spent { kept.take() } else { None }
            };
            if let Some(kept) = spent {
                kept.close(true);
                closed += 1;
            }
        }
        closed
    }

    /// What it has done, and how each account's connections stand, in the accounts' order of address, the jobs'
    /// before the background's.
    pub fn stats(&self) -> KeptStats {
        let now = self.clock.now().micros();
        let slots: BTreeMap<Place, Arc<Slot>> =
            locked(&self.shared.slots).iter().map(|(place, slot)| (place.clone(), slot.clone())).collect();
        let slots = slots
            .iter()
            .map(|((_, lane), slot)| {
                let lent = slot.lent.load(Ordering::SeqCst);
                let kept = locked(&slot.kept);
                match kept.as_ref() {
                    Some(kept) => SlotStats {
                        lane: *lane,
                        open: true,
                        lendings: kept.lendings,
                        age: Some(now.saturating_sub(kept.born) as f64 / 1e6),
                    },
                    None => SlotStats { lane: *lane, open: lent, lendings: 0, age: None },
                }
            })
            .collect();
        KeptStats { counts: *locked(&self.shared.counts), slots }
    }
}

impl MailServers for KeptServers {
    fn open(&self, account: &str, timeout_seconds: u64) -> Result<Box<dyn MailServer>, ServerError> {
        if self.shared.closed.load(Ordering::SeqCst) {
            return self.opener.open(account, timeout_seconds);
        }
        // A job holding the gate has the jobs' connection, or the background's where its own is out; any other session
        // the background's alone, so it never holds the one a person's next job waits for.
        let lanes: &[Lane] =
            if self.gates.holds(account) { &[Lane::Jobs, Lane::Background] } else { &[Lane::Background] };
        for &lane in lanes {
            // The slot before the account's keeping: a removal (`forget`) from now on takes this slot away, and what
            // this lending opens is logged out as it comes back; one before it took the account out of the
            // configuration first, so there is nothing to keep.
            let place = (account.to_owned(), lane);
            let slot = self.slot(&place);
            let keeping = match self.accounts.keeping(account) {
                Ok(Some(keeping)) => keeping,
                Ok(None) => {
                    self.let_go(&place, &slot);
                    return self.opener.open(account, timeout_seconds);
                }
                Err(fault) => {
                    self.let_go(&place, &slot);
                    return Err(ServerError::Failed(fault));
                }
            };
            if slot.lent.swap(true, Ordering::SeqCst) {
                // Out already: the next lane, if any.
                continue;
            }
            return match self.take(&slot, account, keeping, timeout_seconds) {
                Ok(kept) => Ok(Box::new(Lent {
                    kept: Some(kept),
                    place,
                    slot,
                    shared: self.shared.clone(),
                    selected: false,
                    dirty: false,
                    retire: false,
                })),
                Err(e) => {
                    slot.lent.store(false, Ordering::SeqCst);
                    Err(e)
                }
            };
        }
        // Each is out: a session of its own beside them.
        self.opener.open(account, timeout_seconds)
    }
}

/// A kept connection, lent to one session until it logs out or drops it.
struct Lent {
    /// None once it has gone back.
    kept: Option<Kept>,
    place: Place,
    slot: Arc<Slot>,
    shared: Arc<Shared>,
    /// A folder is selected in this lending.
    selected: bool,
    /// It was lost, or failed otherwise: it is closed, not kept.
    dirty: bool,
    /// A folder it had selected was renamed or deleted: it is logged out, not kept.
    retire: bool,
}

/// Whether a server's capabilities offer UNSELECT (RFC 3691).
fn offers_unselect(capabilities: &[String]) -> bool {
    capabilities.iter().any(|c| c.eq_ignore_ascii_case("UNSELECT"))
}

/// What a lending's end does when nothing is left to lend.
const GONE: ServerError = ServerError::Unreachable("ConnectionLost");

impl Lent {
    fn server(&mut self) -> Result<&mut Box<dyn MailServer>, ServerError> {
        self.kept.as_mut().map(|kept| &mut kept.server).ok_or(GONE)
    }

    /// A command's answer, watched: one that lost the connection, or failed otherwise, means it isn't kept.
    fn watch<T>(&mut self, answer: Result<T, ServerError>) -> Result<T, ServerError> {
        if matches!(answer, Err(ServerError::Unreachable(_) | ServerError::Failed(_))) {
            self.dirty = true;
        }
        answer
    }

    /// The same, for a command on the selected folder: refused as a new connection would refuse it, before a folder
    /// is selected in this lending.
    fn in_folder<T>(
        &mut self,
        command: impl FnOnce(&mut dyn MailServer) -> Result<T, ServerError>,
    ) -> Result<T, ServerError> {
        if !self.selected {
            return Err(NO_FOLDER);
        }
        let answer = command(&mut **self.server()?);
        self.watch(answer)
    }

    /// After `name` was renamed or deleted on the server: where that is the folder the connection has selected, or
    /// one whose name begins with it (a folder inside it), nothing more is asked of it in this lending, and the
    /// connection isn't kept.
    fn folder_went(&mut self, name: &str) {
        let held = self.kept.as_ref().and_then(|kept| kept.folder.as_deref());
        if held.is_some_and(|held| held.starts_with(name)) {
            self.selected = false;
            self.retire = true;
        }
    }

    /// Give it back: kept for the next job if it may be, else closed. One kept with a folder selected is first given
    /// UNSELECT, where the server offers it, so the server holds none open until the next job selects its own.
    fn give_back(&mut self) {
        if !(self.dirty || self.retire || std::thread::panicking()) {
            self.unselect();
        }
        let Some(kept) = self.kept.take() else { return };
        if self.dirty || std::thread::panicking() {
            self.shared.count(|c| c.discard_dirty += 1);
            kept.close(false);
        } else if let Err((kept, politely)) = self.keep(kept) {
            kept.close(politely);
        }
        self.slot.lent.store(false, Ordering::SeqCst);
    }

    /// Leave the folder the connection holds selected, where the server offers UNSELECT: a connection lost meanwhile
    /// is closed rather than kept, and one refused still holds its folder.
    fn unselect(&mut self) {
        let Some(kept) = self.kept.as_mut() else { return };
        // Not on one about to close: a quit's or a removal's is logged out, and one from before a wake may have no
        // server left to answer.
        let shared = &self.shared;
        let closing = shared.closed.load(Ordering::SeqCst)
            || kept.generation != shared.generation.load(Ordering::SeqCst)
            || !locked(&shared.slots).get(&self.place).is_some_and(|now| Arc::ptr_eq(now, &self.slot));
        if kept.folder.is_none() || closing {
            return;
        }
        let answer = kept.server.unselect();
        if answer == Ok(true) {
            kept.folder = None;
        }
        self.selected = false;
        let _ = self.watch(answer);
    }

    /// Keep `kept` for the next job where it may be kept; else hand it back, with whether to log it out (one opened
    /// before a wake is closed without a word). It is asked with the slots held, as `forget`, `close` and `woke` change
    /// them, so each of those either comes first and it isn't kept, or after and finds it kept.
    fn keep(&self, kept: Kept) -> Result<(), (Kept, bool)> {
        let slots = locked(&self.shared.slots);
        if kept.generation != self.shared.generation.load(Ordering::SeqCst) {
            return Err((kept, false));
        }
        let still = slots.get(&self.place).is_some_and(|now| Arc::ptr_eq(now, &self.slot));
        if self.retire || self.shared.closed.load(Ordering::SeqCst) || !still {
            return Err((kept, true));
        }
        *locked(&self.slot.kept) = Some(kept);
        Ok(())
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        self.give_back();
    }
}

impl MailSession for Lent {
    fn folders(&mut self) -> Result<Vec<Folder>, SessionError> {
        let answer = self.server()?.folders();
        if matches!(answer, Err(SessionError::Unreachable(_))) {
            self.dirty = true;
        }
        answer
    }

    fn status(&mut self, folder: &str) -> Result<(i64, i64), SessionError> {
        let answer = self.server()?.status(folder);
        if matches!(answer, Err(SessionError::Unreachable(_))) {
            self.dirty = true;
        }
        answer
    }

    /// No LOGOUT: the connection goes back to be kept.
    fn logout(&mut self) {
        self.give_back();
    }
}

impl MailServer for Lent {
    fn capabilities(&self) -> Vec<String> {
        self.kept.as_ref().map(|kept| kept.server.capabilities()).unwrap_or_default()
    }

    fn lets_go(&self) -> bool {
        self.kept.as_ref().is_some_and(|kept| kept.server.lets_go())
    }

    fn select(&mut self, folder: &str, readonly: bool) -> Result<Selected, ServerError> {
        let answer = self.server()?.select(folder, readonly);
        // A SELECT that fails leaves no folder selected (RFC 3501, 6.3.1).
        self.selected = answer.is_ok();
        if let Some(kept) = self.kept.as_mut() {
            kept.folder = answer.is_ok().then(|| folder.to_owned());
        }
        self.watch(answer)
    }

    fn search(&mut self, criteria: Search<'_>) -> Result<Vec<u32>, ServerError> {
        self.in_folder(|s| s.search(criteria))
    }

    fn under_message_ids(
        &mut self,
        message_ids: &[&str],
        undeleted: bool,
    ) -> Result<BTreeMap<String, Vec<u32>>, ServerError> {
        self.in_folder(|s| s.under_message_ids(message_ids, undeleted))
    }

    fn flags(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, Vec<String>>, ServerError> {
        self.in_folder(|s| s.flags(uids))
    }

    /// Asked of the server once, by the first job that wants it, while no folder is selected on the connection; told
    /// to each job after.
    fn enable_condstore(&mut self) -> Result<bool, ServerError> {
        let kept = self.kept.as_mut().ok_or(GONE)?;
        if let Some(on) = kept.condstore {
            return Ok(on);
        }
        let answer = kept.server.enable_condstore();
        // After a SELECT the server refuses ENABLE: that says nothing of what it offers, so it isn't kept.
        if kept.folder.is_none()
            && let Ok(on) = answer
        {
            kept.condstore = Some(on);
        }
        self.watch(answer)
    }

    fn headers(&mut self, uids: &[u32], fields: &[&str], gmail: bool) -> Result<Vec<Headers>, ServerError> {
        self.in_folder(|s| s.headers(uids, fields, gmail))
    }

    fn body(&mut self, uid: u32) -> Result<Option<Vec<u8>>, ServerError> {
        self.in_folder(|s| s.body(uid))
    }

    fn heads(&mut self, uids: &[u32], bytes: u32) -> Result<BTreeMap<u32, Vec<u8>>, ServerError> {
        self.in_folder(|s| s.heads(uids, bytes))
    }

    fn openings(&mut self, uids: &[u32], bytes: u32) -> Result<BTreeMap<u32, Opening>, ServerError> {
        self.in_folder(|s| s.openings(uids, bytes))
    }

    fn bodies(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, Vec<u8>>, ServerError> {
        self.in_folder(|s| s.bodies(uids))
    }

    fn arrivals(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, i64>, ServerError> {
        self.in_folder(|s| s.arrivals(uids))
    }

    fn store_flags(&mut self, uids: &[u32], add: bool, flags: &[&str]) -> Result<(), ServerError> {
        self.in_folder(|s| s.store_flags(uids, add, flags))
    }

    fn store_labels(&mut self, uids: &[u32], add: bool, labels: &[&str]) -> Result<(), ServerError> {
        self.in_folder(|s| s.store_labels(uids, add, labels))
    }

    fn copy(&mut self, uids: &[u32], dest: &str) -> Result<Landed, ServerError> {
        self.in_folder(|s| s.copy(uids, dest))
    }

    fn uid_move(&mut self, uids: &[u32], dest: &str) -> Result<Landed, ServerError> {
        self.in_folder(|s| s.uid_move(uids, dest))
    }

    fn expunge(&mut self, uids: &[u32]) -> Result<(), ServerError> {
        self.in_folder(|s| s.expunge(uids))
    }

    fn append(
        &mut self,
        folder: &str,
        raw: &[u8],
        flags: &[&str],
        when: Option<&str>,
    ) -> Result<Option<u32>, ServerError> {
        let answer = self.server()?.append(folder, raw, flags, when);
        self.watch(answer)
    }

    /// The borrower gave up on the server: it is closed, not kept.
    fn shutdown(&mut self) {
        self.dirty = true;
        self.give_back();
    }

    fn noop(&mut self) -> Result<(), ServerError> {
        let answer = self.server()?.noop();
        self.watch(answer)
    }

    fn set_timeout(&mut self, seconds: u64) {
        if let Ok(server) = self.server() {
            server.set_timeout(seconds);
        }
    }

    fn create_folder(&mut self, name: &str) -> Result<(), ServerError> {
        let answer = self.server()?.create_folder(name);
        self.watch(answer)
    }

    fn rename_folder(&mut self, name: &str, to: &str) -> Result<(), ServerError> {
        let answer = self.server()?.rename_folder(name, to);
        if answer.is_ok() {
            self.folder_went(name);
        }
        self.watch(answer)
    }

    fn delete_folder(&mut self, name: &str) -> Result<(), ServerError> {
        let answer = self.server()?.delete_folder(name);
        if answer.is_ok() {
            self.folder_went(name);
        }
        self.watch(answer)
    }
}

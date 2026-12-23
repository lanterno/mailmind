//! A sender's cleanup, its unsubscribe, a sweep and expiry bound to their adapters: the filing the Screener files
//! through, the Mailbox's servers, each account's gate, the confirm tokens under this run's secret, Curation's store,
//! and Compose's outbox, which a mailto: unsubscribe is queued in.
//!
//! The one-click POST is mm-oneclick's, behind its guards, and never made from a read-only process.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use mm_accounts::Directory;
use mm_compose::delivery::Delivery;
use mm_compose::sending::{Mint, Outgoing};
use mm_compose::spec::Built;
use mm_curation::cleaning::{Cleaning, CleaningParts};
use mm_curation::cleanup_ports::{
    ConfirmTokens, Ids, ListHeaders, LiveError, LiveHeaders, LiveInboxes, LiveSession, SafeHttp, SweptAccount,
    SystemSend, UnsubRow,
};
use mm_curation::expiry::{Expiry, ExpiryParts};
use mm_curation::sweeping::{Sweeps, SweepsParts};
use mm_curation::unsubscribe::{Unsubscribing, UnsubscribingParts};
use mm_kernel::errors::Fault;
use mm_kernel::log::{self, Field};
use mm_kernel::seams::{Clock, Outside};
use mm_mailbox::command_ports::Tokens;
use mm_mailbox::gates::{Gates, Priority, Refused, Wait, on_gate};
use mm_mailbox::ports::StoredBodies;
use mm_mailbox::session::{self, MailServer, MailServers, Search, ServerError};
use mm_oneclick::OneClick;
use mm_store::Database;
use mm_store::curation::CurationStore;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::command_wiring::RandomTokens;
use crate::compose_wiring::RandomDraws;

const TAG: &str = "cleanup";
/// How long a preview waits its turn on the account's gate to read one message's headers (`UNSUB_READ_WAIT`).
const UNSUB_READ_WAIT: Duration = Duration::from_secs(5);
/// How long a sweep's session waits on each answer from a server.
const SESSION_TIMEOUT: u64 = 60;

/// One stored message's unsubscribe headers, asked of its server on its account's gate, waiting a moment at most.
#[derive(Debug)]
pub(crate) struct ServerListHeaders {
    pub(crate) stored: Arc<Database>,
    pub(crate) servers: Arc<dyn MailServers>,
    pub(crate) gates: Arc<dyn Gates>,
    pub(crate) directory: Arc<Directory>,
}

impl ServerListHeaders {
    fn read_one(&self, row: &UnsubRow, uid: u32) -> Result<Option<Vec<u8>>, ServerError> {
        let known = self.stored.numbering(&row.account, &row.folder).map_err(ServerError::Failed)?;
        let mut server = self.servers.open(&row.account, SESSION_TIMEOUT)?;
        let read = server.select(&row.folder, true).and_then(|selected| {
            // Another list's message may have its UID, in a folder numbered afresh since a sync read it.
            if session::renumbered(known, selected.uidvalidity) {
                return Ok(Vec::new());
            }
            server.headers(&[uid], &["LIST-UNSUBSCRIBE", "LIST-UNSUBSCRIBE-POST"], false)
        });
        server.logout();
        Ok(read?.into_iter().next().map(|h| h.raw))
    }
}

impl ListHeaders for ServerListHeaders {
    fn read(&self, row: &UnsubRow) -> Option<Vec<u8>> {
        let known = self.directory.get(&row.account).ok().flatten().is_some();
        let uid = row.uid.and_then(|uid| u32::try_from(uid).ok())?;
        if !known {
            return None;
        }
        let read = on_gate(&*self.gates, &row.account, Priority::Interactive, Wait::For(UNSUB_READ_WAIT), || {
            self.read_one(row, uid)
        });
        match read {
            Ok(Ok(raw)) => raw,
            // A preview still works: it offers no unsubscribe.
            Ok(Err(e)) => {
                log::warning(TAG, "header read failed", &[(Field::Why, e.class())], None);
                None
            }
            Err(_) => {
                log::warning(TAG, "header read failed", &[(Field::Why, "Busy")], None);
                None
            }
        }
    }
}

/// RFC 8058's one-click POST: the status the host answered, 0 where none came back. A read-only process posts
/// nothing, and is refused before anything is looked up.
#[derive(Debug)]
pub(crate) struct OneClickHttp {
    pub(crate) post: OneClick,
    pub(crate) read_only: bool,
}

impl SafeHttp for OneClickHttp {
    fn one_click_post(&self, url: &str) -> (bool, Option<i64>) {
        if self.read_only {
            return (false, Some(0));
        }
        let posted = self.post.post(url);
        (posted.ok, Some(i64::from(posted.status)))
    }
}

/// An unsubscribe by mail, queued in Compose's outbox: built already, to its one address, from an account that is
/// still there.
#[derive(Debug)]
pub(crate) struct OutboxSend {
    pub(crate) outgoing: Outgoing,
    pub(crate) directory: Arc<Directory>,
}

impl SystemSend for OutboxSend {
    fn send(
        &self,
        account: &str,
        raw: &[u8],
        message_id: &str,
        to: &str,
        subject: &str,
        key: &str,
    ) -> Result<(), Fault> {
        if self.directory.get(account)?.is_none() {
            // A removed or stale account.
            return Err(Fault::new("KeyError"));
        }
        let built = Built {
            raw: raw.to_vec(),
            message_id: message_id.to_owned(),
            envelope: vec![to.to_owned()],
            to_disp: vec![to.to_owned()],
            ..Built::default()
        };
        self.outgoing.send(&built, key, subject, None, account).map(|_| ())
    }
}

/// HMAC-SHA256 (RFC 2104).
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |with: u8| block.map(|b| b ^ with);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(message).finalize();
    Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize().into()
}

/// Confirm tokens under this run's secret, the page's CSRF token: a restart ends every one.
#[derive(Debug)]
pub(crate) struct RunTokens {
    pub(crate) secret: String,
}

impl RunTokens {
    /// The first 16 hex digits of the HMAC over the JSON array of the purpose, the subject's parts and `ts`
    /// (`json::dumps`).
    fn mac(&self, purpose: &str, subject: &[Option<String>], ts: i64) -> String {
        let mut said = vec![Value::from(purpose)];
        said.extend(subject.iter().map(|s| s.clone().map_or(Value::Null, Value::from)));
        said.push(Value::from(ts));
        let mac = hmac_sha256(self.secret.as_bytes(), crate::json::dumps(&Value::Array(said)).as_bytes());
        mac.iter().take(8).fold(String::with_capacity(16), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
    }
}

impl ConfirmTokens for RunTokens {
    fn mint(&self, purpose: &str, subject: &[Option<String>], now: i64) -> String {
        format!("{now}.{}", self.mac(purpose, subject, now))
    }

    fn names(&self, token: &str, purpose: &str, subject: &[Option<String>]) -> bool {
        let (ts, mac) = token.split_once('.').unwrap_or((token, ""));
        let Ok(ts) = ts.parse::<i64>() else { return false };
        let want = self.mac(purpose, subject, ts);
        // Compared whole, whatever differs first.
        want.len() == mac.len() && want.bytes().zip(mac.bytes()).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0
    }
}

/// Names no one can guess, from the operating system's random source.
#[derive(Debug, Default)]
pub(crate) struct RandomIds(RandomTokens);

impl Ids for RandomIds {
    fn hex(&self, n: usize) -> String {
        self.0.hex(n)
    }
}

fn live(error: ServerError) -> LiveError {
    match error {
        ServerError::Refused(class) => LiveError::Refused(class),
        ServerError::Unreachable(class) => LiveError::Lost(class),
        ServerError::Failed(fault) => LiveError::Lost(fault.class),
    }
}

/// A session on a server, as a sweep reads and moves an INBOX through it.
struct ServerSession(Box<dyn MailServer>);

impl LiveSession for ServerSession {
    fn select(&mut self, folder: &str, readonly: bool) -> Result<(), LiveError> {
        self.0.select(folder, readonly).map(|_| ()).map_err(live)
    }

    fn uids(&mut self) -> Result<Vec<u32>, LiveError> {
        self.0.search(Search::Undeleted).map_err(live)
    }

    fn uids_from(&mut self, text: &str) -> Result<Vec<u32>, LiveError> {
        self.0.search(Search::UndeletedFrom(text)).map_err(live)
    }

    fn headers(&mut self, uids: &[u32], fields: &[&str]) -> Result<Vec<LiveHeaders>, LiveError> {
        let fetched = self.0.headers(uids, fields, false).map_err(live)?;
        Ok(fetched.into_iter().map(|h| LiveHeaders { uid: h.uid, raw: h.raw, flags: h.flags }).collect())
    }

    fn arrivals(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, i64>, LiveError> {
        self.0.arrivals(uids).map_err(live)
    }

    fn move_to(&mut self, uids: &[u32], dest: &str) -> Result<(), LiveError> {
        session::move_to(&mut *self.0, uids, dest).map(drop).map_err(live)
    }

    fn trash(&mut self, named: &str) -> Result<String, LiveError> {
        session::find_trash(&mut *self.0, named).map_err(live)
    }

    fn close(&mut self, failed: bool) {
        if failed { self.0.shutdown() } else { self.0.logout() }
    }
}

/// The accounts a sweep goes over, each one's server, and its gate.
#[derive(Debug)]
pub(crate) struct AccountInboxes {
    pub(crate) directory: Arc<Directory>,
    pub(crate) servers: Arc<dyn MailServers>,
    pub(crate) gates: Arc<dyn Gates>,
}

impl LiveInboxes for AccountInboxes {
    fn accounts(&self) -> Result<Vec<SweptAccount>, Fault> {
        Ok(self
            .directory
            .accounts()?
            .into_iter()
            .map(|a| SweptAccount { email: a.email, kind: a.kind, trash: a.trash })
            .collect())
    }

    fn on_gate(&self, account: &str, job: &mut dyn FnMut() -> Result<Value, Fault>) -> Result<Value, Fault> {
        match on_gate(&*self.gates, account, Priority::Interactive, Wait::Ever, job) {
            Ok(done) => done,
            Err(Refused::Busy) => Err(Fault::new("Busy")),
            Err(Refused::Nested) => Err(Fault::new("Nested")),
        }
    }

    fn on_gate_unless_held(
        &self,
        account: &str,
        job: &mut dyn FnMut() -> Result<Value, Fault>,
    ) -> Result<Option<Value>, Fault> {
        match on_gate(&*self.gates, account, Priority::Maintenance, Wait::Not, job) {
            Ok(done) => done.map(Some),
            Err(Refused::Busy) => Ok(None),
            Err(Refused::Nested) => Err(Fault::new("Nested")),
        }
    }

    fn open(&self, account: &str) -> Result<Box<dyn LiveSession>, &'static str> {
        let server = self.servers.open(account, SESSION_TIMEOUT).map_err(ServerError::class)?;
        Ok(Box::new(ServerSession(server)))
    }
}

/// A sender's cleanup, a sweep and expiry, bound.
#[derive(Debug)]
pub struct Cleanups {
    pub cleaning: Cleaning,
    pub sweeps: Sweeps,
    pub expiry: Expiry,
}

/// What `Cleanups` is made of.
pub(crate) struct CleanupsParts {
    pub(crate) database: Arc<Database>,
    pub(crate) directory: Arc<Directory>,
    pub(crate) servers: Arc<dyn MailServers>,
    pub(crate) gates: Arc<dyn Gates>,
    /// What Curation asks of the Mailbox's filing, as the Screener asks it.
    pub(crate) filing: Arc<dyn mm_curation::ports::Filing>,
    pub(crate) clock: Arc<dyn Clock>,
    /// The person's own zone, which expiry reads a Date with none in.
    pub(crate) zone: Arc<dyn mm_kernel::zone::Zone>,
    /// This run's secret, which the confirm tokens are keyed with.
    pub(crate) secret: String,
    pub(crate) read_only: bool,
    /// Compose's outbox, which a mailto: unsubscribe is queued in.
    pub(crate) delivery: Arc<Delivery>,
    /// What the one-click POST asks before it looks a host up.
    pub(crate) outside: Arc<dyn Outside>,
}

impl Cleanups {
    pub(crate) fn assemble(parts: CleanupsParts) -> Cleanups {
        let CleanupsParts {
            database,
            directory,
            servers,
            gates,
            filing,
            clock,
            zone,
            secret,
            read_only,
            delivery,
            outside,
        } = parts;
        // Minted as Compose mints a send.
        let mint = Mint { clock: clock.clone(), draws: Arc::new(RandomDraws), pid: std::process::id() };
        let store = Arc::new(CurationStore::new(database.clone(), clock.clone()));
        let ids: Arc<dyn Ids> = Arc::new(RandomIds::default());
        let unsubscribing = Unsubscribing::new(UnsubscribingParts {
            mail: store.clone(),
            headers: Arc::new(ServerListHeaders {
                stored: database.clone(),
                servers: servers.clone(),
                gates: gates.clone(),
                directory: directory.clone(),
            }),
            http: Arc::new(OneClickHttp { post: OneClick::system(outside), read_only }),
            send: Arc::new(OutboxSend {
                outgoing: Outgoing::new(database.clone(), delivery, mint),
                directory: directory.clone(),
            }),
            ids: ids.clone(),
            clock: clock.clone(),
            writes_allowed: !read_only,
        });
        let boxes = Arc::new(AccountInboxes { directory, servers, gates });
        Cleanups {
            expiry: Expiry::new(ExpiryParts {
                rules: store.clone(),
                boxes: boxes.clone(),
                audit: store.clone(),
                rows: store.clone(),
                filing: filing.clone(),
                clock: clock.clone(),
                zone,
            }),
            cleaning: Cleaning::new(CleaningParts {
                rules: store.clone(),
                classified: store.clone(),
                mail: store.clone(),
                unsubscribing,
                filing: filing.clone(),
                audit: store.clone(),
                tokens: Arc::new(RunTokens { secret }),
                ids: ids.clone(),
                clock: clock.clone(),
            }),
            sweeps: Sweeps::new(SweepsParts {
                rules: store.clone(),
                boxes,
                stored: database,
                audit: store.clone(),
                rows: store,
                filing,
                ids,
                clock,
                writes_allowed: !read_only,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_is_rfc_4231s() {
        // Test case 2 of RFC 4231.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    /// The hosts a POST asked to reach, each refused, so nothing is looked up.
    #[derive(Debug, Default)]
    struct Shut {
        reached: std::sync::Mutex<Vec<String>>,
    }

    impl Outside for Shut {
        fn open(&self, _path: &std::path::Path) -> Result<(), mm_kernel::seams::Tripped> {
            Ok(())
        }

        fn reach(&self, host: &str) -> Result<(), mm_kernel::seams::Tripped> {
            self.reached.lock().unwrap().push(host.to_owned());
            Err(mm_kernel::seams::Tripped(host.to_owned()))
        }

        fn run(&self, _program: &str) -> Result<(), mm_kernel::seams::Tripped> {
            Ok(())
        }
    }

    fn http(read_only: bool) -> (Arc<Shut>, OneClickHttp) {
        let shut = Arc::new(Shut::default());
        (shut.clone(), OneClickHttp { post: OneClick::system(shut), read_only })
    }

    #[test]
    fn the_one_click_post_is_ready_and_asks_before_it_looks_a_host_up() {
        let (shut, http) = http(false);
        // Refused before its lookup: no answer came, so its status is 0.
        assert_eq!(http.one_click_post("https://loom.example.test/u/ada-218"), (false, Some(0)));
        assert_eq!(*shut.reached.lock().unwrap(), ["loom.example.test"]);
    }

    #[test]
    fn a_read_only_process_posts_nothing() {
        let (shut, http) = http(true);
        assert_eq!(http.one_click_post("https://loom.example.test/u/ada-218"), (false, Some(0)));
        assert_eq!(*shut.reached.lock().unwrap(), Vec::<String>::new());
    }
}

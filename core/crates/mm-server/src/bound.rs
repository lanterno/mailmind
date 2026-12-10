//! Discovery's, Curation's and Attention's use cases bound to their adapters, with the glue they need from the other
//! contexts: which folder plays which part (the Mailbox's), the accounts' names (the Directory's), whom the rule book
//! keeps (Curation's) and whether a search can be a filter (Discovery's). A context never names another, so it is
//! answered here.

use std::collections::HashSet;
use std::sync::Arc;

use mm_accounts::Directory;
use mm_attention::followups::FollowUps;
use mm_attention::muting::{Muting, MutingParts};
use mm_attention::ports::{Accounts, Events as AttentionEvents, Flags};
use mm_attention::snoozing::{Snoozing, SnoozingParts};
use mm_attention::tasks::Tasks;
use mm_curation::cleanup::Cleanup;
use mm_curation::filters::Filters;
use mm_curation::ports::{Conditions, Filing, FilterIds, Mailboxes, RuleBook as _};
use mm_curation::screener::{Audit, Screener};
use mm_discovery::contacts::Contacts;
use mm_discovery::known::KnownContacts;
use mm_discovery::ports::{FolderRoles, KeptSenders};
use mm_discovery::search::Search;
use mm_discovery::suggest::Suggesting;
use mm_discovery::views::{Ids, SavedViews};
use mm_kernel::errors::Fault;
use mm_kernel::seams::Clock;
use mm_kernel::zone::Zone;
use mm_store::Database;
use mm_store::attention::{AttentionStore, UndoStack};
use mm_store::curation::CurationStore;
use mm_store::discovery::DiscoveryStore;

use crate::wiring::KnownAccounts;

/// Which folder plays which part on an account: what the account's last LIST that worked said of it, its SPECIAL-USE
/// attribute first (`Folders::role_as_listed`), so a Trash, a Junk or a Sent folder of any name, in any language, is
/// one to a search and to whom you have written. A folder no LIST has named since the start, and one asked after
/// with no account, has only its name to go by.
#[derive(Debug)]
pub(crate) struct ListedRoles(pub(crate) Arc<mm_mailbox::folders::Folders>);

impl FolderRoles for ListedRoles {
    fn role(&self, account: &str, folder: &str) -> String {
        let by_name = |_| mm_mailbox::roles::role_by_name(folder, None);
        self.0.role_as_listed(account, folder).unwrap_or_else(by_name).to_owned()
    }

    fn role_by_name(&self, folder: &str) -> String {
        mm_mailbox::roles::role_by_name(folder, None).to_owned()
    }
}

/// Whom the rule book keeps.
#[derive(Debug)]
pub(crate) struct Kept(pub(crate) Arc<CurationStore>);

impl KeptSenders for Kept {
    fn kept(&self) -> Result<HashSet<String>, Fault> {
        Ok(self.0.load()?.list("keep_senders").iter().cloned().collect())
    }
}

/// Ids drawn from the operating system's random source.
#[derive(Debug)]
pub(crate) struct Drawn;

/// `n` random bytes.
pub(crate) fn drawn(n: usize) -> Result<Vec<u8>, Fault> {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).map_err(|_| Fault::new("RandomSourceFailed"))?;
    Ok(bytes)
}

impl Ids for Drawn {
    fn view_id(&self) -> Result<String, Fault> {
        Ok(format!("v{}", drawn(4)?.iter().map(|b| format!("{b:02x}")).collect::<String>()))
    }
}

/// Discovery's use cases.
#[derive(Debug)]
pub struct Discovery {
    pub search: Search,
    pub views: SavedViews,
    pub contacts: Contacts,
    pub suggesting: Suggesting,
    pub known: KnownContacts,
}

impl Discovery {
    pub(crate) fn assemble(
        database: &Arc<Database>,
        directory: &Arc<Directory>,
        folders: &Arc<mm_mailbox::folders::Folders>,
        clock: &Arc<dyn Clock>,
        zone: &Arc<dyn Zone>,
    ) -> Discovery {
        let store = Arc::new(DiscoveryStore::new(database.clone(), clock.clone()));
        let names = Arc::new(KnownAccounts(directory.clone()));
        let roles = Arc::new(ListedRoles(folders.clone()));
        Discovery {
            search: Search::new(store.clone(), names.clone(), roles.clone(), clock.clone(), zone.clone()),
            views: SavedViews::new(store.clone(), Arc::new(Drawn)),
            contacts: Contacts::new(store.clone(), clock.clone(), zone.clone()),
            suggesting: Suggesting::new(store.clone()),
            known: KnownContacts::new(
                store,
                names,
                roles,
                Arc::new(Kept(Arc::new(CurationStore::new(database.clone(), clock.clone())))),
            ),
        }
    }
}

/// The accounts Curation's Screener may file for: those the Directory may use.
impl Mailboxes for KnownAccounts {
    fn known(&self) -> Result<HashSet<String>, Fault> {
        Ok(self.emails()?.into_iter().collect())
    }
}

/// The accounts Attention mutes and follows up on: those the Directory may use.
impl Accounts for KnownAccounts {
    fn emails(&self) -> Result<Vec<String>, Fault> {
        KnownAccounts::emails(self)
    }
}

/// Whether a search can be a filter, as Discovery judges one, with a date that names no zone placed in the person's.
#[derive(Debug)]
pub(crate) struct ArrivalConditions(pub(crate) Arc<dyn Zone>);

impl Conditions for ArrivalConditions {
    fn refusal(&self, q: &str) -> Option<String> {
        mm_discovery::arrival::refusal(q, |wall| mm_discovery::search::placed(&*self.0, wall))
    }
}

/// `n` random bytes in URL-safe base64 without padding.
pub(crate) fn token_urlsafe(n: usize) -> Result<String, Fault> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bytes = drawn(n)?;
    let mut out = String::with_capacity(n.div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let word = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[((word >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    Ok(out)
}

impl FilterIds for Drawn {
    fn filter_id(&self) -> Result<String, Fault> {
        Ok(format!("f-{}", token_urlsafe(8)?))
    }
}

/// Curation's use cases.
#[derive(Debug)]
pub struct Curation {
    pub screener: Arc<Screener>,
    pub filters: Filters,
    pub audit: Audit,
    pub cleanup: Cleanup,
    /// The database, for the copy a request names.
    pub(crate) database: Arc<Database>,
}

impl Curation {
    pub(crate) fn assemble(
        database: &Arc<Database>,
        directory: &Arc<Directory>,
        clock: &Arc<dyn Clock>,
        zone: &Arc<dyn Zone>,
        filing: Arc<dyn Filing>,
    ) -> Curation {
        let store = Arc::new(CurationStore::new(database.clone(), clock.clone()));
        Curation {
            screener: Arc::new(Screener::new(
                store.clone(),
                store.clone(),
                Arc::new(KnownAccounts(directory.clone())),
                filing,
                clock.clone(),
                zone.clone(),
            )),
            filters: Filters::new(store.clone(), Arc::new(ArrivalConditions(zone.clone())), Arc::new(Drawn)),
            audit: Audit::new(store.clone()),
            cleanup: Cleanup::new(store.clone(), store, clock.clone(), zone.clone()),
            database: database.clone(),
        }
    }

    /// The pk the copy `key`, `folder` and `uid` name has now, or None where that copy isn't there.
    pub(crate) fn copy_pk(&self, key: i64, folder: &str, uid: Option<i64>) -> Result<Option<i64>, Fault> {
        self.database.read(|c| mm_store::copies::copy_pk(c, key, folder, uid))
    }
}

/// Attention's use cases.
#[derive(Debug)]
pub struct Attention {
    pub snoozing: Arc<Snoozing>,
    pub muting: Arc<Muting>,
    /// Shared with Compose, whose send that marks an original answered settles what it met at once.
    pub follow_ups: Arc<FollowUps>,
    pub tasks: Tasks,
    /// The database, for the copies and the message a request names.
    pub(crate) database: Arc<Database>,
}

impl Attention {
    pub(crate) fn assemble(
        database: &Arc<Database>,
        directory: &Arc<Directory>,
        clock: &Arc<dyn Clock>,
        zone: &Arc<dyn Zone>,
        flags: Arc<dyn Flags>,
        events: Arc<dyn AttentionEvents>,
        read_only: bool,
    ) -> Attention {
        let book = Arc::new(AttentionStore::new(database.clone()));
        let accounts = Arc::new(KnownAccounts(directory.clone()));
        Attention {
            snoozing: Arc::new(Snoozing::new(SnoozingParts {
                book: book.clone(),
                flags: flags.clone(),
                events: events.clone(),
                clock: clock.clone(),
                zone: zone.clone(),
                read_only,
            })),
            muting: Arc::new(Muting::new(MutingParts {
                book: book.clone(),
                accounts: accounts.clone(),
                flags,
                events: events.clone(),
                clock: clock.clone(),
                read_only,
            })),
            follow_ups: Arc::new(FollowUps::new(
                book.clone(),
                accounts.clone(),
                events.clone(),
                clock.clone(),
                zone.clone(),
            )),
            tasks: Tasks::new(book, accounts, events, clock.clone(), zone.clone()),
            database: database.clone(),
        }
    }

    /// The pk the copy `key`, `folder` and `uid` name has now, or None where that copy isn't there.
    pub(crate) fn copy_pk(&self, key: i64, folder: &str, uid: Option<i64>) -> Result<Option<i64>, Fault> {
        self.database.read(|c| mm_store::copies::copy_pk(c, key, folder, uid))
    }

    /// A copy of message `key` now: the one at `uid` in `folder`, else in `folder`, else another; None where none is left.
    pub(crate) fn message_pk(&self, key: i64, folder: Option<&str>, uid: Option<i64>) -> Result<Option<i64>, Fault> {
        self.database.read(|c| mm_store::copies::message_pk(c, key, folder, uid))
    }
}

/// Tidy's runs, as the brief's strip reads the newest (the Mailbox's `tidy::latest`).
#[derive(Debug)]
pub struct Tidying {
    stack: Arc<UndoStack>,
}

impl Tidying {
    pub(crate) fn assemble(database: &Arc<Database>, clock: &Arc<dyn Clock>) -> Tidying {
        Tidying { stack: Arc::new(UndoStack::new(database.clone(), clock.clone())) }
    }

    /// `GET /api/tidy`: the newest run a person can still take back, and what it filed, the last first.
    pub fn latest(&self) -> Result<serde_json::Value, Fault> {
        Ok(match mm_mailbox::tidy::latest(&*self.stack)? {
            Some(run) => serde_json::json!({
                "ok": true, "group": run.group, "filed": run.filed.len(),
                "items": run.filed.iter().map(|d| serde_json::json!({"subject": d.subject, "who": d.who})).collect::<Vec<_>>(),
            }),
            None => serde_json::json!({"ok": true, "group": null, "filed": 0, "items": []}),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use mm_accounts::Directory;
    use mm_accounts::ports::ConfigFile;
    use mm_kernel::errors::Fault;
    use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Secret};
    use serde_json::{Map, Value, json};

    use crate::wiring::KnownAccounts;

    #[derive(Debug)]
    struct File(Map<String, Value>);

    impl ConfigFile for File {
        fn read(&self) -> Result<Map<String, Value>, Fault> {
            Ok(self.0.clone())
        }

        fn write(&self, _raw: &Map<String, Value>) -> Result<(), Fault> {
            Err(Fault::new("ReadOnly"))
        }
    }

    #[derive(Debug)]
    struct Empty;

    impl Keychain for Empty {
        fn find(&self, _item: &str) -> Result<Option<Secret>, KeychainProblem> {
            Ok(None)
        }
    }

    #[derive(Debug)]
    struct Frozen;

    impl Clock for Frozen {
        fn now(&self) -> Moment {
            Moment::from_micros(1_793_620_800_000_000)
        }
    }

    fn entry(email: &str, disabled: bool) -> Value {
        json!({"email": email, "type": "imap", "host": "127.0.0.1", "port": 1143, "disabled": disabled})
    }

    #[test]
    fn every_context_is_told_the_same_accounts_by_the_one_adapter_disabled_ones_left_out() {
        let Value::Object(raw) = json!({"accounts": [
            entry("ada@example.test", false),
            entry("bea@example.test", true),
            entry("cy@example.test", false),
        ]}) else {
            unreachable!()
        };
        let accounts = KnownAccounts(Arc::new(Directory::new(Arc::new(File(raw)), Arc::new(Empty), Arc::new(Frozen))));
        let enabled = vec!["ada@example.test".to_owned(), "cy@example.test".to_owned()];
        let known: HashSet<String> = enabled.iter().cloned().collect();

        assert_eq!(mm_curation::ports::Mailboxes::known(&accounts).ok(), Some(known), "Curation's Screener");
        assert_eq!(mm_attention::ports::Accounts::emails(&accounts).ok(), Some(enabled.clone()), "Attention's");
        assert_eq!(mm_mailbox::ports::AccountBook::emails(&accounts).ok(), Some(enabled.clone()), "the Mailbox's");
        let queued = mm_mailbox::command_ports::MoveAccounts::emails(&accounts).ok();
        assert_eq!(queued, Some(enabled.clone()), "the Mailbox's change queue's");
        assert_eq!(mm_discovery::ports::AccountNames::emails(&accounts).ok(), Some(enabled.clone()), "Discovery's");
        assert_eq!(mm_assistant::ports::AccountList::emails(&accounts).ok(), Some(enabled), "the Assistant's");
    }
}

//! What Discovery's use cases need of the world: the stored mail as a query finds it, who it came from and went to,
//! the saved views, the accounts, the rule book and the attachments stored. The store (`mm-store`) and the program
//! implement them; Discovery knows no other context.

use std::collections::HashSet;
use std::fmt;

use mm_kernel::errors::Fault;
use serde_json::Value;

use crate::query::QuerySpec;

/// A stored copy a search found, with the AI's verdict on its message where there is one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub pk: i64,
    pub key: Option<i64>,
    pub uid: i64,
    pub account: String,
    pub folder: String,
    pub from_addr: Option<String>,
    pub from_name: Option<String>,
    /// To and Cc as one text, as the store keeps them (`mm_kernel::addressees`).
    pub recipients: Option<String>,
    pub subject: Option<String>,
    pub date_iso: Option<String>,
    /// Seconds since 1970 UTC, where it has a date.
    pub ts: Option<i64>,
    pub snippet: Option<String>,
    pub seen: bool,
    pub flagged: bool,
    pub has_attach: bool,
    pub is_junk: bool,
    pub bucket: Option<String>,
    pub thread_id: Option<String>,
    pub importance: Option<i64>,
    pub category: Option<String>,
    pub action: Option<String>,
}

/// Which folder plays which part: by name alone, or by what the last LIST said and else by name.
pub trait FolderRoles: Send + Sync + fmt::Debug {
    fn role(&self, account: &str, folder: &str) -> String;
    fn role_by_name(&self, folder: &str) -> String;
}

/// Stored mail as a query finds it.
pub trait SearchIndex: Send + Sync + fmt::Debug {
    /// Everything `spec` finds, in the order a list shows it, a message once however many folders hold it: the copy
    /// each shows, by its row number, which stays in the core, in the view that took it. None for a query the index
    /// rejects. `roles` says which folders play All Mail, whose copy shows last, and which play the parts that `apart`
    /// goes by.
    fn search_order(
        &self,
        spec: &QuerySpec,
        account: Option<&str>,
        thread: Option<&str>,
        apart: Apart,
        roles: &dyn FolderRoles,
    ) -> Result<Option<Vec<i64>>, Fault>;
    /// Each of `pks` as it stands now, in their order, where `spec` still finds it as it looks `at`: None for one it no
    /// longer finds (filed off where it looks, no longer what it asks for, or on its way out). None for a query the
    /// index rejects.
    fn found(&self, spec: &QuerySpec, at: &Searched<'_>, pks: &[i64]) -> Result<Option<Vec<Option<Found>>>, Fault>;
    /// Each stored copy of the message `key`, by its row number, its folder and its UID there: those snoozed or on their
    /// way out left out.
    fn copies(&self, key: i64) -> Result<Vec<(i64, String, i64)>, Fault>;
}

/// What a search leaves out by where a message is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Apart {
    /// The copies in the folders playing these parts.
    pub playing: &'static [&'static str],
    /// What is archived, under whichever other label it is listed too: what is in the Archive or in All Mail and not in
    /// the Inbox, and on Gmail, whose archive is the Inbox's label taken off, whatever isn't in the Inbox.
    pub archived: bool,
}

/// Where a search looks: the one account, the one conversation, what it leaves out, and which folder plays which part.
#[derive(Clone, Copy, Debug)]
pub struct Searched<'a> {
    pub account: Option<&'a str>,
    pub thread: Option<&'a str>,
    pub apart: Apart,
    pub roles: &'a dyn FolderRoles,
}

/// A sender, as autocomplete offers one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sender {
    pub addr: Option<String>,
    pub name: Option<String>,
    pub n: i64,
}

/// What the stored mail says of one sender, a message counted once however many folders hold it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub n: i64,
    pub last: Option<i64>,
    pub first: Option<i64>,
    pub name: Option<String>,
    pub replied: i64,
}

/// One of a sender's recent messages, as their card lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recent {
    pub key: Option<i64>,
    pub uid: i64,
    pub folder: String,
    pub account: String,
    pub subject: Option<String>,
    pub thread_id: Option<String>,
    pub date_iso: Option<String>,
    pub seen: bool,
}

/// A row of who stored mail went to: the recipient, where the copy is, whether it is junk and who sent it, and how
/// many such copies there are (1 where not counted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipient {
    pub addr: String,
    pub account: String,
    pub folder: String,
    pub is_junk: bool,
    pub sender: Option<String>,
    pub n: i64,
}

/// What the stored mail says about the addresses asked after. Holds no subject and no date.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// The accounts that hold mail.
    pub accounts: Vec<String>,
    /// (address, folder): non-junk mail from one of them.
    pub senders: Vec<(String, String)>,
    /// (account, folder): every folder synced.
    pub synced: Vec<(String, String)>,
    /// Where a draft is kept.
    pub draft_folders: HashSet<String>,
    /// Mail to one of them.
    pub copies: Vec<Recipient>,
    /// What the outbox delivered, as JSON lists.
    pub envelopes: Vec<Option<String>>,
    /// Too little history to call anyone new.
    pub thin: bool,
}

/// Stored mail by who it came from and went to (`ContactMail`).
pub trait ContactMail: Send + Sync + fmt::Debug {
    fn senders_like(&self, needle: &str) -> Result<Vec<Sender>, Fault>;
    /// (domain, count) of the domains people have written from that hold `needle`, the commonest first.
    fn sender_domains_like(&self, needle: &str) -> Result<Vec<(Option<String>, i64)>, Fault>;
    /// What the mail says of one sender, by their lowercase address: their messages counted, how many were answered,
    /// the first and last times one came and the name they wrote under.
    fn tally(&self, addr: &str) -> Result<Tally, Fault>;
    /// A sender's card: their tally, the accounts they write to, the most often first, and their latest messages.
    fn card(&self, addr: &str) -> Result<(Tally, Vec<String>, Vec<Recent>), Fault>;
    fn known_facts(&self, forms: &[String], min_history: i64) -> Result<Facts, Fault>;
    fn written_copies(&self, own: &[String], sent: &[String]) -> Result<Vec<Recipient>, Fault>;
}

/// Where a person's saved views are kept: whatever was kept, as JSON parses it, which may be anything.
pub trait ViewsStore: Send + Sync + fmt::Debug {
    fn read(&self) -> Result<Value, Fault>;
    /// Read what is kept, change it with `change`, and write what it gives back, if it gives anything, in one write
    /// block, so two changes at once lose neither.
    fn change(&self, change: &mut dyn FnMut(Value) -> Option<Value>) -> Result<(), Fault>;
}

/// The accounts as the rest of the app names them.
pub trait AccountNames: Send + Sync + fmt::Debug {
    /// Those the app may use.
    fn emails(&self) -> Result<Vec<String>, Fault>;
    /// Every one the config names, one turned off too.
    fn every(&self) -> Result<Vec<String>, Fault>;
}

/// Whom the rule book keeps. A domain rule isn't knowing a person, so only senders count.
pub trait KeptSenders: Send + Sync + fmt::Debug {
    fn kept(&self) -> Result<HashSet<String>, Fault>;
}

/// A stored row, by column name, each value as SQLite holds it.
pub type Row = serde_json::Map<String, serde_json::Value>;

/// The attachments stored of the mail of `accounts`: each that isn't inline and has a name, of a copy not on its
/// way out, the newest message first and then in the order they were stored.
pub trait StoredDocuments: Send + Sync + fmt::Debug {
    fn attachments(&self, accounts: &[String]) -> Result<Vec<Row>, Fault>;
}

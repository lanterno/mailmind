//! What the Mailbox's use cases need of the world: the store, the mail servers and the accounts. The store
//! (`mm-store`) and the program implement them; the Mailbox knows no other context.

use std::fmt;
use std::sync::Arc;

use mm_kernel::errors::Fault;

use crate::roles::Folder;

/// The accounts, as far as the Mailbox asks after them.
pub trait Accounts: Send + Sync + fmt::Debug {
    /// Whether an account the app may use is saved under exactly `account`.
    fn known(&self, account: &str) -> Result<bool, Fault>;

    /// The account's Trash, as its entry names it: one folder the rail never offers to rename or delete. None where
    /// no entry says, and then the folder that plays Trash is the only one.
    fn trash(&self, _account: &str) -> Result<Option<String>, Fault> {
        Ok(None)
    }
}

/// How many rows each view that isn't a folder holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewCounts {
    pub snoozed: i64,
    pub muted: i64,
    pub waiting: i64,
    pub replylater: i64,
}

/// The mail MailMind keeps, as the Mailbox reads it.
pub trait StoredMail: Send + Sync + fmt::Debug {
    /// (folder, unseen, total) of what is stored for the account, each folder a sync has read among them: of the
    /// rows its list shows, so none on its way out, snoozed or muted.
    fn stored_folder_counts(&self, account: &str) -> Result<Vec<(String, Option<i64>, i64)>, Fault>;

    /// Those of the folders a sync has read alone: what the rail counts in place of the server's STATUS, as their
    /// lists count. A folder that holds only what MailMind filed there, never opened, isn't one.
    fn synced_folder_counts(&self, account: &str) -> Result<Vec<(String, Option<i64>, i64)>, Fault>;

    /// The name of each folder the account has mail stored in, or a sync has read: what a LIST that leaves one out
    /// says another client deleted or renamed.
    fn stored_folders(&self, account: &str) -> Result<Vec<String>, Fault> {
        Ok(self.stored_folder_counts(account)?.into_iter().map(|(folder, _, _)| folder).collect())
    }

    /// How many rows each view that isn't a folder holds across `accounts`, read together. Muted, waiting and
    /// Reply Later are Attention's, counted only where the thread still has mail.
    fn view_counts(&self, accounts: &[String]) -> Result<ViewCounts, Fault>;
}

/// Why a session couldn't do what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionError {
    /// The server couldn't be reached, or the connection to it was lost: asking again may help (`UNREACHABLE`).
    Unreachable(&'static str),
    /// The server refused the command, or something else went wrong.
    Failed(Fault),
}

impl SessionError {
    pub fn class(self) -> &'static str {
        match self {
            SessionError::Unreachable(class) => class,
            SessionError::Failed(fault) => fault.class,
        }
    }
}

/// A logged-in connection to an account's mail server, for reads.
pub trait MailSession: Send {
    /// The folders LIST names.
    fn folders(&mut self) -> Result<Vec<Folder>, SessionError>;
    /// A folder's (unseen, total), as STATUS gives them.
    fn status(&mut self, folder: &str) -> Result<(i64, i64), SessionError>;
    /// Log out, whatever the server says.
    fn logout(&mut self);
}

/// Where sessions come from.
pub trait MailSessions: Send + Sync + fmt::Debug {
    /// A logged-in session on `account`'s server.
    fn open(&self, account: &str) -> Result<Box<dyn MailSession>, SessionError>;
}

// ── The reads a person waits on: the lists and a conversation ────────────────────────────────────────────────────────

/// A row as a query gave it: each column by its name, its value as SQLite held it. A row number may be among them, for
/// the use case to tell rows apart by; none leaves the core.
pub type Row = serde_json::Map<String, serde_json::Value>;

/// A part of a route the Rust server can't do yet: its route answers it as one it doesn't implement.
pub use mm_kernel::errors::NOT_YET;

/// A page of a list, and how many rows the whole list holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub rows: Vec<Row>,
    pub total: i64,
}

/// A held list's order, taken as it opened: each copy by its row number, or each conversation by its account and
/// thread, in the order its list gives them. The row numbers stay in the core, in the view that took them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    Copies(Vec<i64>),
    Conversations(Vec<Conversation>),
}

/// A conversation a list holds as one row: its account's thread. Mail no thread was found for is one conversation, as
/// its list groups it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    pub account: Arc<str>,
    pub thread_id: Option<String>,
}

/// Some of an order's places, from one place on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placed<'a> {
    Copies(&'a [i64]),
    Conversations(&'a [Conversation]),
}

impl Order {
    /// How many rows the list held as it opened.
    pub fn len(&self) -> usize {
        match self {
            Order::Copies(pks) => pks.len(),
            Order::Conversations(conversations) => conversations.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether each row is a conversation.
    pub fn grouped(&self) -> bool {
        matches!(self, Order::Conversations(_))
    }

    /// The places from `start` up to `end`, held to the order's ends.
    pub fn places(&self, start: usize, end: usize) -> Placed<'_> {
        fn cut<T>(all: &[T], start: usize, end: usize) -> &[T] {
            let end = end.min(all.len());
            &all[start.min(end)..end]
        }
        match self {
            Order::Copies(pks) => Placed::Copies(cut(pks, start, end)),
            Order::Conversations(conversations) => Placed::Conversations(cut(conversations, start, end)),
        }
    }

    /// The conversation at the place `at`, where each row is one.
    pub fn conversation(&self, at: usize) -> Option<&Conversation> {
        match self {
            Order::Copies(_) => None,
            Order::Conversations(conversations) => conversations.get(at),
        }
    }

    /// The places `keep` says yes to, by their place in this order, in the same order.
    #[must_use]
    pub fn only(self, keep: impl Fn(usize) -> bool) -> Order {
        fn kept<T>(all: Vec<T>, keep: impl Fn(usize) -> bool) -> Vec<T> {
            all.into_iter().enumerate().filter(|(at, _)| keep(*at)).map(|(_, it)| it).collect()
        }
        match self {
            Order::Copies(pks) => Order::Copies(kept(pks, keep)),
            Order::Conversations(conversations) => Order::Conversations(kept(conversations, keep)),
        }
    }
}

/// A held list's order with what the Inbox's tabs read of each of its rows, one a place: its verdict's `importance`,
/// `category` and `action`, its `is_junk`, whether it is read (a copy's `seen`, or how many of a conversation are
/// `unread`), and the copy that shows for it (`message_key`, `folder` and `uid`: a conversation's latest).
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub order: Order,
    pub rows: Vec<Row>,
}

impl Placed<'_> {
    pub fn len(&self) -> usize {
        match self {
            Placed::Copies(pks) => pks.len(),
            Placed::Conversations(conversations) => conversations.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// What the lists read of the database (and Attention's lists beside them). No list holds a row on its way out
/// (`pending_removal`), and a folder's or the Inboxes' leaves out what is snoozed or muted.
pub trait StoredLists: Send + Sync + fmt::Debug {
    /// A folder's rows, newest first, or one a conversation (its latest) if `grouped`.
    fn folder_page(&self, account: &str, folder: &str, grouped: bool, limit: i64, offset: i64) -> Result<Page, Fault>;
    /// The order of every row `folder_page` lists, as it stands.
    fn folder_order(&self, account: &str, folder: &str, grouped: bool) -> Result<Order, Fault>;
    /// `folder_order`'s order with what the Inbox's tabs read of each row, read together.
    fn folder_standing(&self, account: &str, folder: &str, grouped: bool) -> Result<Standing, Fault>;
    /// The row `folder_page` gives for each place, in their order: None for one the folder no longer lists (its copy
    /// filed off, or every message of its conversation).
    fn folder_placed(&self, account: &str, folder: &str, placed: Placed<'_>) -> Result<Vec<Option<Row>>, Fault>;
    /// The row a folder lists for one copy, by its UID there, its key, or both: of a key's two copies in one folder,
    /// the newer. None where the folder lists none, as for mail snoozed, muted or on its way out.
    fn copy_row(&self, account: &str, folder: &str, uid: Option<i64>, key: Option<i64>) -> Result<Option<Row>, Fault>;
    /// The Inboxes of `accounts` as one list, as `folder_page` gives one.
    fn inboxes_page(&self, accounts: &[String], grouped: bool, limit: i64, offset: i64) -> Result<Page, Fault>;
    /// The order of every row `inboxes_page` lists, as it stands.
    fn inboxes_order(&self, accounts: &[String], grouped: bool) -> Result<Order, Fault>;
    /// `inboxes_order`'s order with what the Inbox's tabs read of each row, read together.
    fn inboxes_standing(&self, accounts: &[String], grouped: bool) -> Result<Standing, Fault>;
    /// The row `inboxes_page` gives for each place, as `folder_placed` gives a folder's.
    fn inboxes_placed(&self, accounts: &[String], placed: Placed<'_>) -> Result<Vec<Option<Row>>, Fault>;
    /// What is snoozed in `accounts`, soonest wake first.
    fn snoozed_page(&self, accounts: &[String], limit: i64, offset: i64) -> Result<Page, Fault>;
    /// Each muted thread of `accounts`, by its latest message, newest first.
    fn muted(&self, accounts: &[String]) -> Result<Vec<Row>, Fault>;
    /// Each thread of `accounts` with a follow-up due, by its latest message, the latest due first.
    fn waiting(&self, accounts: &[String]) -> Result<Vec<Row>, Fault>;
    /// Each thread of `accounts` pinned to reply to later, by its latest message, the newest pin first.
    fn reply_later(&self, accounts: &[String]) -> Result<Vec<Row>, Fault>;
    /// A conversation's messages in the account, oldest first, every copy of each.
    fn thread(&self, account: &str, thread_id: &str) -> Result<Vec<Row>, Fault>;
    /// The conversation the account's copies of the message `key` are in now, if it holds one.
    fn thread_holding(&self, account: &str, key: i64) -> Result<Option<String>, Fault>;
    /// The conversations holding the copy of the message `key` at `uid` in `folder`: one, unless two accounts' folders
    /// hold the message under the same number.
    fn conversations_holding(&self, key: i64, folder: &str, uid: i64) -> Result<Vec<Conversation>, Fault>;
    /// Whether the folder's first scan has begun (`sync_state.scan_state`): it read the folder whole, or its newest
    /// mail with the rest still being read.
    fn scan_begun(&self, account: &str, folder: &str) -> Result<bool, Fault>;
}

/// How a folder's sync went as it opened, for its list to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    /// Synced, or caught up: the list is what is stored.
    Done,
    /// Its first scan is still reading: what is stored now, then `folder-synced`.
    Syncing,
    /// Its first scan failed.
    SyncFailed,
    /// A catch-up is still reading.
    CatchingUp,
}

/// The sync a folder's opening starts (`on_open`, `scanning_first`), or a copy MailMind put there that couldn't be
/// read back (`read_again`).
pub trait FolderSyncs: Send + Sync + fmt::Debug {
    /// A folder opens: its first scan, or a catch-up if one is due, waited for a moment.
    fn on_open(&self, account: &str, folder: &str) -> Result<Opened, Fault>;
    /// Whether a first scan of the folder is still to finish, starting one if none runs.
    fn scanning_first(&self, account: &str, folder: &str) -> Result<bool, Fault>;
    /// Read these messages MailMind put in the folder now, in the background, by their Message-IDs, as reading them back
    /// where they were put failed; and where that fails too, catch the folder up, if it has been read before.
    /// `folder-synced` says when it ends. Best effort: it never fails what asked.
    fn read_again(&self, account: &str, folder: &str, message_ids: &[String]);
}

/// The accounts as the Mailbox's reads name them.
pub trait AccountBook: Send + Sync + fmt::Debug {
    /// The accounts the app may use, by address, in the file's order.
    fn emails(&self) -> Result<Vec<String>, Fault>;
    /// What the page names each account by, disabled ones too.
    fn faces(&self) -> Result<Faces, Fault>;
}

/// Each account's alias, webmail and signature (the default where it has none), by address, and the default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Faces {
    pub aliases: Vec<(String, Option<String>)>,
    pub webmail: Vec<(String, Option<String>)>,
    pub signatures: Vec<(String, String)>,
    pub signature_default: String,
    /// Each account's place among the palette's colours, kept as accounts come and go.
    pub colours: Vec<(String, i64)>,
}

/// What the digest reads of the database, together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredDigest {
    /// The kept mail the AI found worth something, the most important first, then the newest.
    pub rows: Vec<Row>,
    /// How many messages are stored, kept, summarized, verified, and kept with no summary yet.
    pub stats: [(&'static str, i64); 5],
}

pub trait DigestReads: Send + Sync + fmt::Debug {
    fn digest(&self, limit: i64) -> Result<StoredDigest, Fault>;
}

/// How the sync stands now (`Syncing.status`, each account's, and `Syncing.sync`, the whole one's).
pub trait SyncStatus: Send + Sync + fmt::Debug {
    fn status(&self) -> serde_json::Value;
    fn sync(&self) -> serde_json::Value;
}

/// How AI stands, with no call made.
pub trait AiStatus: Send + Sync + fmt::Debug {
    fn report(&self) -> Result<serde_json::Value, Fault>;
}

/// A message as stored, to open: the row of a copy, its raw bytes and what is kept of its parts.
pub trait StoredBodies: Send + Sync + fmt::Debug {
    /// The row the copy `key`, `folder` and `uid` names now: at that uid, or without one the only copy in that
    /// folder (`copy_pk`).
    fn copy_pk(&self, key: i64, folder: &str, uid: Option<i64>) -> Result<Option<i64>, Fault>;
    /// The message's row, every column.
    fn message(&self, pk: i64) -> Result<Option<Row>, Fault>;
    /// Its raw RFC822 bytes, where they are stored.
    fn raw(&self, pk: i64) -> Result<Option<Vec<u8>>, Fault>;
    /// What is kept of one of its parts: its filename and content type.
    fn part(&self, pk: i64, part_id: &str) -> Result<Option<Row>, Fault>;
    /// Keep what its parts are (`insert_attachments`), in place of what was kept where that differs, its `has_attach`
    /// following: a body stored before the MIME reading changed lists, and downloads, the files it is read to hold
    /// now. Nothing is written where they are the same.
    fn keep_parts(&self, pk: i64, parts: &[mm_content::mime::Attachment]) -> Result<(), Fault>;
}

/// What a body's fetch comes to when its server couldn't be reached, didn't answer in time or dropped the connection
/// (`session::ServerError::Unreachable`): asking again may help, and nothing here went wrong.
pub const UNREACHED: Fault = Fault::new("ServerUnreachable");

/// A message's body from its server where it isn't stored (`Ingest.fetch_body`).
pub trait BodyFetch: Send + Sync + fmt::Debug {
    /// Its raw bytes, fetched and stored first where they aren't: empty when its server has nothing, None when its
    /// row has gone. A server that couldn't be reached, or didn't answer in time, is `UNREACHED`.
    fn fetch(&self, pk: i64) -> Result<Option<Vec<u8>>, Fault>;
    /// Fetch it in the background if the account's IMAP work can take it now: false when it is busy.
    fn prefetch(&self, pk: i64) -> Result<bool, Fault>;
}

/// The senders whose images load without asking, as kept: the `image_senders` document in the database.
pub trait ImageSendersStore: Send + Sync + fmt::Debug {
    /// What is kept, as JSON parses it, or None when nothing is kept yet or it won't parse.
    fn read(&self) -> Result<Option<serde_json::Value>, Fault>;

    /// Read what is kept and keep what `change` makes of it, in one write block, so two changes at once, from two
    /// windows, lose neither. When `change` makes nothing, nothing is written.
    fn change(
        &self,
        change: &mut dyn FnMut(Option<serde_json::Value>) -> Option<serde_json::Value>,
    ) -> Result<(), Fault>;
}

/// What another context adds to a message as it opens (`Reader`).
pub trait Opening: Send + Sync + fmt::Debug {
    /// The invite it carries, and the part that holds it, each null when it carries none.
    fn invite_of(
        &self,
        pk: i64,
        parts: &[mm_content::mime::Attachment],
        raw: &[u8],
    ) -> Result<(serde_json::Value, serde_json::Value), Fault>;
    /// For a draft, its `draft_id`, `draft_mode` and `is_draft`; nothing for another message.
    fn draft_info(&self, row: &Row) -> Result<Row, Fault>;
    /// What is said of its sender beside their name, null for what can't be an address.
    fn sender_facts(&self, addr: Option<&str>) -> Result<serde_json::Value, Fault>;
}

/// One (account, folder)'s sync health as the store keeps it: its last sync that worked and its last that failed, the
/// failure's class and kind, never what it said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncHealth {
    pub account: String,
    pub folder: String,
    pub last_ok_ts: Option<String>,
    pub last_error: Option<String>,
    pub last_error_ts: Option<String>,
    pub last_error_kind: Option<String>,
    pub sync_count: i64,
}

/// What each folder's syncs have come to, as the store keeps it.
pub trait StoredSyncs: Send + Sync + fmt::Debug {
    /// Every (account, folder)'s sync health, by account, then folder.
    fn sync_health(&self) -> Result<Vec<SyncHealth>, Fault>;
}

/// An account as the per-account counts name it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub email: String,
    pub kind: String,
    pub alias: Option<String>,
}

/// Every account the app may use (`Accounts.accounts`).
pub trait AccountList: Send + Sync + fmt::Debug {
    /// The accounts, in the order the config names them, disabled ones left out.
    fn accounts(&self) -> Result<Vec<Listed>, Fault>;
}

/// What the classifier makes of each account's stored inbox (`Classifier.plan_stored` and `buckets`).
pub trait InboxPlans: Send + Sync + fmt::Debug {
    /// How each account's stored inbox falls into buckets, in the order the accounts are named: `account`, `kind`,
    /// `in_inbox`, `by_bucket`, `junk`, `keep`, `top_senders` and `error`, in that order.
    fn plans_stored(&self, accounts: &[Listed]) -> Result<Vec<serde_json::Map<String, serde_json::Value>>, Fault>;
    /// Every bucket and whether it is junk.
    fn buckets(&self) -> serde_json::Value;
}

/// A Gmail account's own labels as the store keeps them.
pub trait StoredLabels: Send + Sync + fmt::Debug {
    /// Each of `account`'s own labels (none of Gmail's system ones) and how many messages carry it, a message once
    /// however many copies it has, by name with case ignored.
    fn labels_of_account(&self, account: &str) -> Result<Vec<(String, i64)>, Fault>;
}

/// What makes a body's HTML safe for the reader and the document its frame loads: the sanitizer itself
/// (`mm_content::sanitize::sanitize`) wherever MailMind runs. The frame's sandbox and policy are the boundary and this
/// is the defence behind them (docs/security.md), so it is a seam only for the test launcher, which takes it away to
/// show the walls hold alone.
pub trait Sanitizer: Send + Sync + fmt::Debug {
    /// `html` made safe to show, as `mm_content::sanitize::sanitize` makes it.
    fn sanitize(&self, html: &str, load_images: bool, fold: bool) -> mm_content::sanitize::Sanitized;
}

/// What draws a PDF's first pages for its preview: the server's renderer, which reads each stranger's PDF in a process
/// of its own with its memory and time held down (`mm_server::pdf_pages`), or none where the build carries no renderer
/// (the Mac and iPhone app's, whose Quick Look shows the file itself).
pub trait PdfPages: Send + Sync + fmt::Debug {
    /// The first pages of `pdf` drawn (`mm_content::pdf::render`), or none where it can't be.
    fn pages(&self, pdf: &[u8]) -> Option<mm_content::pdf::Pages>;
}

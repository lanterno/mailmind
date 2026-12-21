//! What the tools need of the world: the mail as it is stored, a body from its server where it isn't, the accounts as
//! they are now, the person's drafts, and a record of each call and each change.
//!
//! Every read of mail is given the accounts it may read, and gives nothing of another: an empty list reads nothing.

use std::collections::BTreeMap;
use std::fmt;

use mm_kernel::errors::{Failure, Fault};

/// An account a consumer may read, as the Directory knows it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub address: String,
    /// The name its person gave it.
    pub name: Option<String>,
    /// `gmail`, `proton`, `imap` and the rest.
    pub kind: String,
}

/// A stored copy of a message, as a list of messages says it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    /// The message's key: the same for each of its copies, whichever folder each is in.
    pub key: i64,
    pub account: String,
    pub folder: String,
    pub from_name: Option<String>,
    pub from_address: Option<String>,
    /// To and Cc, as one text.
    pub recipients: Option<String>,
    pub subject: Option<String>,
    /// When it says it was sent, in ISO 8601.
    pub date: Option<String>,
    /// The same, in seconds since 1970: 0 or None where it gives no date that reads.
    pub ts: Option<i64>,
    pub snippet: Option<String>,
    pub message_id: Option<String>,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub draft: bool,
    pub junk: bool,
    pub has_attachments: bool,
    /// This copy is on its way out, by a move its server hasn't had yet.
    pub leaving: bool,
    pub thread: Option<String>,
}

/// A folder of an account, as its server lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// As a message's header names it.
    pub name: String,
    /// As a person reads it.
    pub called: String,
    /// The part it plays, as `Mail::role` says it.
    pub role: String,
}

/// A message in a conversation: its text where MailMind has it already.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    pub header: Header,
    pub text: Option<String>,
}

/// A file a message carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub content_type: String,
    pub size: usize,
    /// It shows in the text, as a picture does, rather than beside it.
    pub inline: bool,
}

/// A message opened.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opened {
    pub header: Header,
    /// Its text, or its HTML's.
    pub text: String,
    /// It has more text than `text` holds.
    pub cut: bool,
    pub to: String,
    pub cc: String,
    pub reply_to: String,
    pub files: Vec<File>,
}

/// How a folder's syncs stand.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderSync {
    pub account: String,
    pub folder: String,
    /// When its mail was last read from the server.
    pub synced_at: Option<String>,
    /// The kind of failure the syncs since have met, for an Inbox: none is kept of another folder's.
    pub failing: Option<String>,
}

/// A page of what a search finds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub headers: Vec<Header>,
    pub more: bool,
}

/// What a scan for new mail asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scan<'a> {
    pub accounts: &'a [String],
    /// The keys above this one, at most `limit` of them, in order.
    pub after: i64,
    pub limit: usize,
    /// And these, whatever they are above.
    pub owed: &'a [i64],
    /// Leave out, of the keys above `after`, mail dated before this, in seconds since 1970. Mail with no date that
    /// reads stays, and so does a key with no copy.
    pub since: Option<i64>,
}

/// What a scan finds, all of it as it stood at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scanned {
    /// Who the key `after` is (`arrivals::witness`), None where `accounts` have no such key.
    pub witness: Option<u64>,
    /// The accounts' newest key and who it is, None where they have none.
    pub newest: Option<(i64, u64)>,
    pub above: Vec<Slot>,
    /// Those of `owed` still known, in order.
    pub owed: Vec<Slot>,
}

/// A message's key, and its copy where it has one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    pub key: i64,
    pub witness: u64,
    /// When its last copy went, in seconds since 1970.
    pub gone_at: Option<i64>,
    pub header: Option<Header>,
}

/// The mail as the store keeps it.
pub trait StoredMail: Send + Sync + fmt::Debug {
    /// The copy of message `key` to read, in one of `accounts`: its Inbox's first, one on its way out last. The row's
    /// number stays in the core.
    fn newest_copy(&self, accounts: &[String], key: i64) -> Result<Option<(i64, Header)>, Fault>;
    /// Every copy of message `key` in `accounts`, in that order.
    fn copies(&self, accounts: &[String], key: i64) -> Result<Vec<Header>, Fault>;
    /// These rows as they are now, in their order: one gone, or outside `accounts`, is left out.
    fn at(&self, accounts: &[String], rows: &[i64]) -> Result<Vec<Header>, Fault>;
    /// The newest `limit` messages of the conversation `thread` of `account`, oldest first, each once, and how many
    /// there are in all.
    fn conversation(&self, account: &str, thread: &str, limit: usize) -> Result<(Vec<Said>, usize), Fault>;
    fn scan(&self, scan: &Scan<'_>) -> Result<Scanned, Fault>;
    /// How each folder of `accounts` read so far stands.
    fn syncs(&self, accounts: &[String]) -> Result<Vec<FolderSync>, Fault>;
}

/// What the tools read, the store's mail and what is past it.
pub trait Mail: Send + Sync + fmt::Debug {
    /// Every account MailMind may use now: one removed or disabled isn't among them.
    fn accounts(&self) -> Result<Vec<Account>, Fault>;
    /// The part a folder plays: `inbox`, `trash`, `sent`, `custom` and the rest.
    fn role(&self, account: &str, folder: &str) -> String;
    /// The folders of `account`, asked of its server where they aren't known of late: Unreachable where it can't be
    /// asked and never said.
    fn folders(&self, account: &str) -> Result<Vec<Folder>, Failure>;
    fn stored(&self) -> &dyn StoredMail;
    /// What `query` finds in `accounts`. A query the index won't take is refused.
    fn search(&self, accounts: &[String], query: &str, limit: usize, offset: usize) -> Result<Found, Failure>;
    /// Message `key` of `accounts`, its body read from its server first where it isn't stored, marking nothing read.
    /// None where they hold no such message.
    fn open(&self, accounts: &[String], key: i64) -> Result<Option<Opened>, Failure>;
}

/// What is kept of who may ask: one text, which `consumers` writes and reads.
pub trait ConsumerDocument: Send + Sync + fmt::Debug {
    fn read(&self) -> Result<Option<String>, Fault>;
    /// Read it and keep what `change` makes of it, in one write block, so two changes at once lose neither. When
    /// `change` makes nothing, nothing is written.
    fn change(&self, change: &mut dyn FnMut(Option<&str>) -> Option<String>) -> Result<(), Fault>;
}

/// What is kept of a person's choice to answer programs: one text, which `door` writes and reads.
pub trait DoorDocument: Send + Sync + fmt::Debug {
    fn chosen(&self) -> Result<Option<String>, Fault>;
    fn choose(&self, text: &str) -> Result<(), Fault>;
}

/// A draft as a program writes it. Its addresses are bare, so a person sees where each goes, and there is no Bcc, which
/// they could miss.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Letter {
    /// The account it is from.
    pub account: String,
    /// The message it answers, by its key.
    pub answers: Option<i64>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    /// What the program wrote: a reply's quote and the account's signature go under it.
    pub text: String,
}

/// A draft saved: its number, and whether its server has it yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Saved {
    pub draft: i64,
    pub on_server: bool,
}

/// A draft a program wrote, as it stands now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftNow {
    pub id: i64,
    /// The number of the change that first saved it.
    pub origin: i64,
    pub account: String,
    pub version: i64,
    pub subject: Option<String>,
    /// It answers a message.
    pub answers: bool,
    /// Somebody else saved it last: the person, in a composer.
    pub changed: bool,
}

/// The person's drafts, as a program's are written among them.
pub trait DraftBox: Send + Sync + fmt::Debug {
    /// Save `letter`, carrying `key`, as a new draft or in the place of `over`, unless that has been saved since.
    fn save(&self, letter: &Letter, over: Option<&DraftNow>, key: &str) -> Result<Saved, Failure>;
    /// Delete draft `id`, unless it has been saved since `version`, or is on its way out.
    fn discard(&self, id: i64, version: i64) -> Result<(), Failure>;
}

/// What marking a message changes: its message, by its key, and each flag that will be another than it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub account: String,
    pub message: i64,
    pub read: Option<bool>,
    pub starred: Option<bool>,
}

/// The person's messages, as a program marks them.
pub trait MarkBox: Send + Sync + fmt::Debug {
    /// Make each of `marks`, shown at once and left for its server, or none where one can't be kept. A message that
    /// is there no more, or on its way out, is passed over.
    fn mark(&self, marks: &[Mark]) -> Result<(), Failure>;
}

/// A message a program files: one copy of it, and where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    pub account: String,
    pub message: i64,
    /// Its Message-ID, by which its move is found again, and it on its server.
    pub message_id: String,
    /// The folder the copy is in.
    pub from: String,
}

/// Where a program's moves go: None to archive them.
pub type Target<'a> = Option<&'a Folder>;

/// The person's messages, as a program files them.
pub trait MoveBox: Send + Sync + fmt::Debug {
    /// Archive these messages, or move them to the folder `to` of their account: off the lists at once, and left for
    /// their server. Each carries the key beside it. All of them, or none where one can't be kept; and whether each
    /// was: one that is there no more, or on its way out, is passed over.
    fn file(&self, moves: &[(&Move, String)], to: Target<'_>) -> Result<Vec<bool>, Failure>;
    /// Put back what these commands moved, the oldest first: how many went back. One still waiting is taken back.
    fn back(&self, commands: &[i64]) -> Result<usize, Failure>;
}

/// A change about to be made.
#[derive(Clone, Copy, Debug)]
pub struct NewChange<'a> {
    /// The program, by its id, and its name then, for once it is removed.
    pub program: &'a str,
    pub name: &'a str,
    pub kind: &'a str,
    pub account: &'a str,
    /// The change that first made what this one changes.
    pub origin: Option<i64>,
    pub mark: Option<&'a Mark>,
    /// The message it files, and the name a person reads of the folder it goes to: None to archive it.
    pub moved: Option<(&'a Move, Option<&'a str>)>,
    pub at: &'a str,
}

/// What a program marked, and the message as it is now, None once it is there no more.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marked {
    pub mark: Mark,
    /// Which of its flags are still this change's to answer for, read then starred: neither was undone here, nor given
    /// to the message again by a later change.
    pub stands: (bool, bool),
    pub now: Option<Held>,
}

/// A message as it is now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub read: bool,
    pub starred: bool,
    /// It is on its way out.
    pub leaving: bool,
    pub subject: Option<String>,
}

/// A message a program filed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    pub message: i64,
    /// What its move's command is numbered, while that can be taken back: it waits, or it went and nothing moved the
    /// message since. None once it was undone, the message was moved again, or its server wouldn't move it.
    pub command: Option<i64>,
    pub subject: Option<String>,
}

/// What a change was, as it stands now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Made {
    /// A draft, None once it was sent or deleted.
    Draft(Option<DraftNow>),
    /// The messages of one account it marked in one request.
    Marks(Vec<Marked>),
    /// The messages of one account it filed in one request, and the folder they went to, as a person reads its name:
    /// None where it archived them.
    Moves { to: Option<String>, each: Vec<Moved> },
}

/// What a program changed, at its newest change: a draft saved three times is one, and so are the messages of an
/// account marked together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    /// The number of its first change.
    pub id: i64,
    pub name: String,
    pub account: String,
    pub at: String,
    pub made: Made,
}

/// The record of what programs changed, apart from what anybody called.
pub trait ChangeRecord: Send + Sync + fmt::Debug {
    /// Record `changes`, all of one program, and give their numbers; None, and nothing recorded, where they would be
    /// more than `most` since `hour`. Those that mark or file messages of one account are one to the person, under the
    /// number of the first. What is older than `oldest` is let go, but for the record of a draft still there.
    fn begin(
        &self,
        changes: &[NewChange<'_>],
        hour: &str,
        most: usize,
        oldest: &str,
    ) -> Result<Option<Vec<i64>>, Fault>;
    /// The change numbered `id` wasn't made: its record goes, unless a draft carries it after all.
    fn not_made(&self, id: i64) -> Result<(), Fault>;
    /// The marks these `messages` had of the change whose first is numbered `id` were undone: none of them stands any
    /// more.
    fn undone(&self, id: i64, messages: &[i64]) -> Result<(), Fault>;
    /// The draft `id`, where `program` wrote it and it is there.
    fn draft(&self, program: &str, id: i64) -> Result<Option<DraftNow>, Fault>;
    /// The newest `most` changes since `oldest`, the newest first.
    fn changes(&self, oldest: &str, most: usize) -> Result<Vec<Changed>, Fault>;
    /// The one whose first change is numbered `id`.
    fn numbered(&self, id: i64) -> Result<Option<Changed>, Fault>;
}

/// The record of who called what, and when: never what was asked or answered.
pub trait CallTrail: Send + Sync + fmt::Debug {
    fn called(&self, consumer: &str, tool: &str) -> Result<(), Fault>;
    /// When each consumer, by its id, last called anything.
    fn last_calls(&self) -> Result<BTreeMap<String, String>, Fault>;
}

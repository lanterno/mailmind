//! A change to the mail on a server, as it goes through the one path: accepted, tried, settled. What its row says,
//! which copy of a message it is of, what reverses it and what the tray shows of it are here too. Values in and values
//! out: `commands` does the asking.
//!
//! A copy of a message is its folder, that folder's UIDVALIDITY and its UID there (`At`). A change is of one copy, and
//! names it so: a Message-ID may be on two mails, or twice in one folder.

use std::collections::BTreeMap;

use mm_kernel::parsed::truthy;
use serde_json::{Map, Value, json};

use crate::session::renumbered;
use crate::sync_plan::COLUMNS;

/// What became of a command, as far as whoever asked for it hears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The server holds the change, or the message had already left its folder.
    Applied,
    /// Not yet, and the worker has it: its server can't be reached or may be at it still, its account's gate stayed
    /// held, or its message is on its way out.
    Queued,
    /// The server said NO or BAD: nothing happened, and no retry will make it.
    Refused,
    /// The account has no folder to move it to.
    NoFolder,
    /// The account is gone.
    Removed,
    /// An Undo or a Discard got there first.
    Cancelled,
}

impl Outcome {
    /// Whether no retry can make it happen.
    pub fn wont_happen(self) -> bool {
        matches!(self, Outcome::Refused | Outcome::NoFolder | Outcome::Removed)
    }
}

/// What a row of the command log holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub id: i64,
    pub account: String,
    /// trash, archive, junk, move or flag.
    pub kind: String,
    /// The message's Message-ID, what outlasts a renumber; empty when it has none.
    pub message_id: String,
    /// Where the message was when it was accepted.
    pub src_folder: String,
    /// Where it goes, once that is known.
    pub dest: Option<String>,
    /// The copy as accepted, the flags, what they replaced, where a COPY was going to land: a JSON object.
    pub params: Value,
    /// queued, running, done or error.
    pub state: String,
    pub attempts: i64,
    pub next_attempt_at: i64,
    /// The server said nothing to the last try, and may be at it still until then: nothing asks for it again before.
    pub silent_until: i64,
    /// The server holds the change: done once.
    pub applied: bool,
    /// A try may have reached the server: the next asks before it repeats anything.
    pub begun: bool,
    /// What the server's answer left: where the copy landed, and what an Undo takes off it. A JSON object.
    pub outcome: Value,
    pub last_error: Option<String>,
}

/// The param a move's COPY writes down before it is asked: where it was going to land (`Landing`).
pub const LANDING: &str = "landing";
/// The same of the way back, an Undo's, in the folder the message left.
pub const RETURNING: &str = "returning";
/// The param of a mark nobody asked for (`marks::By::Itself`).
pub const BY_ITSELF: &str = "by_itself";

impl Command {
    /// One of its params.
    pub fn param(&self, name: &str) -> Option<&Value> {
        self.params.get(name).filter(|v| !v.is_null())
    }

    /// Whether it changes a message's flags, and leaves it where it is.
    pub fn is_mark(&self) -> bool {
        self.kind == "flag"
    }

    /// Whether its server may hold some of it: a try at it had a session. One given up on gave its message back as the
    /// server had it then, so what the server holds now is nothing of its.
    pub fn may_be_held(&self) -> bool {
        self.begun && self.state != "error"
    }

    /// What moves that go together (`runs`) have in common, one MOVE on one session carrying them all. None for what
    /// goes alone: a mark, and a move whose try has begun, which first asks what became of that.
    pub(crate) fn alike(&self) -> Option<Alike<'_>> {
        let goes = !self.is_mark() && !self.begun;
        goes.then(|| Alike {
            account: &self.account,
            kind: &self.kind,
            from: &self.src_folder,
            to: self.dest.as_deref(),
        })
    }

    /// Whether nobody asked for it, and so nobody is told where it won't happen: a mark MailMind set by itself.
    pub fn is_by_itself(&self) -> bool {
        self.param(BY_ITSELF).is_some_and(truthy)
    }

    /// The flags a mark asks for, and those it replaced, which a refusal puts back.
    pub fn flags(&self) -> Vec<(String, bool)> {
        flags_of(self.param("flags"))
    }

    pub fn was(&self) -> Vec<(String, bool)> {
        flags_of(self.param("was"))
    }

    /// Whether the message was read as a move was asked of it.
    pub fn was_seen(&self) -> bool {
        self.param("seen").is_none_or(truthy)
    }

    /// The copy it is of: in the folder it was asked in or, for a mark, in the one a move since took it to.
    pub fn at(&self) -> At<'_> {
        let uid = number(&self.params, "uid").filter(|uid| *uid != 0);
        At { folder: &self.src_folder, uidvalidity: number(&self.params, "epoch"), uid }
    }

    /// Where the server said the copy it moved landed.
    pub fn landed(&self) -> Option<ServerCopy> {
        ServerCopy::read(self.outcome.get("copy")?)
    }

    /// Where a COPY it asked for was going to land, under the param of that name: none was asked before it was written.
    pub fn landing(&self, name: &str) -> Option<Landing> {
        Landing::read(self.param(name)?)
    }
}

/// Of which account's and which verb a move is, out of which folder, and into which where that is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Alike<'a> {
    account: &'a str,
    kind: &'a str,
    from: &'a str,
    to: Option<&'a str>,
}

/// The most moves that go together: a list of their UIDs a server reads as one command, and no longer a turn at the
/// account's gate than whoever waits for that can.
pub const TOGETHER: usize = 200;

/// `changes`, in the order they were asked, as they are tried: each alone, or with the moves alike among those before
/// the next mark, as a mark waits for no move asked after it.
pub fn runs<'a>(changes: impl IntoIterator<Item = &'a Command>) -> Vec<Vec<i64>> {
    let mut runs: Vec<Vec<i64>> = Vec::new();
    // The run that the next move alike joins, while there is room in it.
    let mut open: BTreeMap<Alike<'_>, usize> = BTreeMap::new();
    for change in changes {
        if change.is_mark() {
            open.clear();
        }
        let alike = change.alike();
        match alike.and_then(|alike| open.get(&alike)).filter(|at| runs[**at].len() < TOGETHER) {
            Some(at) => runs[*at].push(change.id),
            None => {
                open.extend(alike.map(|alike| (alike, runs.len())));
                runs.push(vec![change.id]);
            }
        }
    }
    runs
}

/// Which copy of a message is meant, by where it is or was: its folder, and as far as they are known its UID there and
/// the folder's UIDVALIDITY then, under which that UID is this message's and no other's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct At<'a> {
    pub folder: &'a str,
    pub uidvalidity: Option<u32>,
    pub uid: Option<u32>,
}

impl At<'_> {
    /// Its UID where the folder, whose UIDVALIDITY is `uidvalidity` now, still numbers its mail as it did then, as far
    /// as either says.
    pub fn uid_now(self, uidvalidity: Option<u32>) -> Option<u32> {
        self.uid.filter(|_| !renumbered(self.uidvalidity, uidvalidity))
    }

    /// Whether this may be the copy that `other` is, of messages under one Message-ID: it isn't where the folder gave
    /// them two UIDs, numbered as it was for both.
    pub fn may_be(self, other: At<'_>) -> bool {
        let apart = matches!((self.uid_now(other.uidvalidity), other.uid), (Some(one), Some(two)) if one != two);
        self.folder == other.folder && !apart
    }
}

/// A copy of a message on its server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerCopy {
    pub folder: String,
    /// The folder's, where the server says it.
    pub uidvalidity: Option<u32>,
    pub uid: u32,
}

impl ServerCopy {
    fn read(value: &Value) -> Option<ServerCopy> {
        Some(ServerCopy {
            folder: value.get("folder")?.as_str()?.to_owned(),
            uidvalidity: number(value, "epoch"),
            uid: number(value, "uid")?,
        })
    }

    /// As a command's row holds it.
    pub fn stored(&self) -> Value {
        json!({"folder": self.folder, "epoch": self.uidvalidity, "uid": self.uid})
    }

    pub fn at(&self) -> At<'_> {
        At { folder: &self.folder, uidvalidity: self.uidvalidity, uid: Some(self.uid) }
    }
}

/// Where a COPY lands in a folder: at `next`, the UID the folder said its next message takes, or after it, while the
/// folder keeps its UIDVALIDITY. Written down before the COPY is asked, it tells the copy that COPY left, its answer
/// lost, from any that was there before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Landing {
    pub uidvalidity: u32,
    pub next: u32,
}

impl Landing {
    fn read(value: &Value) -> Option<Landing> {
        Some(Landing { uidvalidity: number(value, "epoch")?, next: number(value, "next")? })
    }

    /// As a command's row holds it.
    pub fn stored(self) -> Value {
        json!({"epoch": self.uidvalidity, "next": self.next})
    }
}

fn number(value: &Value, name: &str) -> Option<u32> {
    value.get(name).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok())
}

/// A message's row, as the command path reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub pk: i64,
    pub account: String,
    pub folder: String,
    pub uid: i64,
    pub message_id: Option<String>,
    pub subject: Option<String>,
    pub from_name: Option<String>,
    pub from_addr: Option<String>,
    pub thread_id: Option<String>,
    /// The command taking it away, while one is.
    pub pending_removal: Option<i64>,
    /// The flag columns (`sync_plan::COLUMNS`).
    pub flags: [i64; 5],
}

impl Message {
    /// Whether it holds the flag named by its column.
    pub fn holds(&self, flag: &str) -> bool {
        COLUMNS.iter().position(|c| *c == flag).is_some_and(|i| self.flags[i] != 0)
    }

    /// The copy it is the row of, its folder's rows being numbered under `uidvalidity`.
    pub fn at(&self, uidvalidity: Option<u32>) -> At<'_> {
        At { folder: &self.folder, uidvalidity, uid: u32::try_from(self.uid).ok() }
    }

    /// Its Message-ID, trimmed; empty when it has none.
    pub fn mid(&self) -> String {
        self.message_id.as_deref().unwrap_or_default().trim().to_owned()
    }

    /// Whether it is in a thread: one without a thread id is a conversation of one.
    pub fn has_thread(&self) -> bool {
        !self.thread_id.as_deref().unwrap_or_default().trim().is_empty()
    }
}

/// A change accepted, its row written in one transaction with what it hides.
#[derive(Clone, Debug, PartialEq)]
pub struct Accepted {
    pub account: String,
    /// Its row, claimed for a try now; None where this request was seen before, and nothing new was written.
    pub claimed: Option<Command>,
    /// What an Undo of the move goes by (`undo_entry`): none for a mark, nor for a message with no Message-ID, which
    /// nothing could find again.
    pub reversal: Option<Value>,
}

/// What a try at a command left on the server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerAnswer {
    /// Why it won't happen; None once the server holds the change.
    pub wont: Option<Outcome>,
    /// The folder it went to.
    pub dest: Option<String>,
    /// The server marked it read on the way to Trash: a reversal takes that off.
    pub unseen: bool,
    /// Asked of it under another label, Gmail took it out of the Inbox too: a reversal puts it back there.
    pub unlabelled: bool,
    /// The change took the message there, in this try or in an earlier one: it hadn't left by another's doing.
    pub went: bool,
    /// Where the message is on the server now: asked as it landed, so its row follows it and it stays searchable before
    /// that folder's next sync, and an Undo finds it. None where the server didn't say.
    pub copy: Option<ServerCopy>,
}

impl ServerAnswer {
    pub fn wont(outcome: Outcome) -> ServerAnswer {
        ServerAnswer { wont: Some(outcome), ..ServerAnswer::default() }
    }
}

/// What makes this request's row its own: the same request again finds it, and nothing else does.
pub fn idempotency_key(kind: &str, account: &str, message_id: &str, pk: i64, request: &str) -> String {
    let named = if message_id.is_empty() { pk.to_string() } else { message_id.to_owned() };
    format!("{kind}:{account}:{named}:{request}")
}

/// Whether a message can be asked to move: it isn't on its way out already, nor where `to` names.
pub fn takes_a_move(row: &Message, to: Option<&str>) -> bool {
    row.pending_removal.is_none() && Some(row.folder.as_str()) != to
}

/// What a move's row keeps of its message as it is accepted, `epoch` being the folder's UIDVALIDITY then.
pub fn move_params(row: &Message, epoch: Option<u32>) -> Value {
    json!({"uid": row.uid, "epoch": epoch, "seen": row.holds("seen"), "subject": row.subject})
}

/// A flag change's params: the copy as asked on, the flags, and those it replaces.
pub fn flag_params(row: &Message, epoch: Option<u32>, flags: &[(&str, bool)]) -> Value {
    let wanted: Map<String, Value> = flags.iter().map(|(k, v)| ((*k).to_owned(), Value::Bool(*v))).collect();
    let was: Map<String, Value> = flags.iter().map(|(k, _)| ((*k).to_owned(), Value::Bool(row.holds(k)))).collect();
    json!({"uid": row.uid, "epoch": epoch, "flags": wanted, "was": was})
}

/// A JSON object of flags as (name, on) pairs, the names the columns', in its order.
pub fn flags_of(value: Option<&Value>) -> Vec<(String, bool)> {
    let Some(Value::Object(flags)) = value else { return Vec::new() };
    flags.iter().map(|(k, v)| (k.clone(), truthy(v))).collect()
}

fn undo_label(kind: &str) -> &'static str {
    match kind {
        "trash" => "Trashed",
        "archive" => "Archived",
        "junk" => "Marked junk",
        "move" => "Moved",
        _ => "Updated",
    }
}

/// The kind of undo entry that takes a command's move back.
pub const MOVE_BACK: &str = "move";

/// What takes the move `id` of `account` back, for Undo's reversers: its command says the rest.
pub fn reversal_of(id: i64, account: &str) -> Value {
    json!({"kind": MOVE_BACK, "command": id, "account": account})
}

/// What Undo keeps of the move `id` of the message `row`: what takes it back, and what shows it. None for a message
/// with no Message-ID: a server that doesn't say where it puts a copy leaves nothing to find it by.
pub fn undo_entry(kind: &str, id: i64, row: &Message) -> Option<Value> {
    if row.mid().is_empty() {
        return None;
    }
    let who = match row.from_name.as_deref() {
        Some(name) if !name.is_empty() => Some(name),
        _ => row.from_addr.as_deref(),
    };
    let mut entry = reversal_of(id, &row.account);
    entry["label"] = json!(undo_label(kind));
    entry["subject"] = json!(row.subject);
    entry["who"] = json!(who);
    Some(entry)
}

/// The command an undo `entry` reverses, by its number: None for an entry no command made.
pub fn reversed_by(entry: &Value) -> Option<i64> {
    entry.get("command").and_then(Value::as_i64).filter(|id| *id != 0)
}

/// What a change given back because its folder went from the server says, for the tray: another client deleted or
/// renamed it, which no retry undoes (`gone_folders`).
pub const FOLDER_GONE: &str = "folder_gone";

/// What a change that won't happen says of why, for the tray.
pub fn why_given_up(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Removed => "account removed",
        Outcome::NoFolder => "no_folder",
        _ => "refused",
    }
}

/// A change that hasn't reached a server, as the tray shows it.
pub fn tray_item(row: &Command, subject: &Value) -> Value {
    json!({"id": row.id, "account": row.account, "op": row.kind, "folder": row.src_folder, "dest": row.dest,
           "flags": row.params.get("flags").cloned().unwrap_or(Value::Null), "state": row.state,
           "attempts": row.attempts, "error": row.last_error, "subject": subject,
           "next_attempt_at": row.next_attempt_at.max(row.silent_until)})
}

/// How many changes wait, a try included, and how many were given up on, from {state: how many}.
pub fn tray_counts(counts: &BTreeMap<String, i64>) -> (i64, i64) {
    let n = |state: &str| counts.get(state).copied().unwrap_or(0);
    (n("queued") + n("running"), n("error"))
}

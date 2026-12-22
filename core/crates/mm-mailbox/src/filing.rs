//! Filing a message as a person asks, through the one command path (`MailCommands`), and what each outcome answers. A
//! message that has gone is NotFound, and one the server wouldn't take a Conflict in the words for it: either way it is
//! where it was. The tray's Retry and Discard of what is waiting are here too.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_kernel::events::Topic;
use mm_kernel::log::{self, Field};
use mm_kernel::seams::{Clock, Moment};
use serde_json::{Value, json};

use crate::command::{Accepted, Outcome};
use crate::command_ports::{self, Tokens, Tx};
use crate::commands::{MailCommands, Told, Withdrawn};
use crate::folders::Folders;
use crate::gates::{Gates, Priority, Refused, Wait, on_gate};
use crate::ingest::Ingest;
use crate::ports::FolderSyncs;
use crate::stats::LiveStats;
use crate::sync_ports::{Events, MailboxEvent};
use crate::undo;

const TAG: &str = "do";
/// What a message gone from where the request saw it is told.
pub const GONE: &str = "not found";
/// Rows one request may file: the page sends more as more requests, under one undo group.
pub const BULK_MAX: usize = 500;
/// The filing verbs a marked row may take.
pub const FILING_VERBS: [&str; 3] = ["archive", "trash", "junk"];
/// The status of a move a person was answered for once it was accepted, its try still to come.
pub const ACCEPTED: &str = "accepted";
/// The flags a request may set: \Deleted, \Draft and \Answered are the app's to set, never a request's.
pub const FLAG_NAMES: [&str; 2] = ["flagged", "seen"];

/// A copy of a message as a request names it: its key, its folder, and its uid there where given.
pub type NamedCopy = (i64, String, Option<i64>);

/// What each verb's filing is called once done.
fn filed(kind: &str) -> &'static str {
    match kind {
        "trash" => "trashed",
        "archive" => "archived",
        "junk" => "junked",
        _ => "moved",
    }
}

/// Whether an answer `file_untold` gave says its move landed within the request, as it does in its verb's word.
pub fn went(said: &Value) -> bool {
    said.get("msg")
        .and_then(Value::as_str)
        .is_some_and(|m| ["trash", "archive", "junk", "move"].map(filed).contains(&m))
}

/// What a person is told of a move of `kind` that won't happen: the verb's own words, else the plain ones.
pub fn refusal(kind: &str, outcome: Outcome) -> &'static str {
    match (kind, outcome) {
        ("archive", Outcome::NoFolder) => "no archive folder on this account",
        ("junk", Outcome::NoFolder) => "no junk folder on this account",
        ("archive", _) => "the server refused the archive",
        _ => "the server refused the move",
    }
}

/// What one message of many came to: its answer, or what it raised.
type Said = Result<Value, Problem>;

/// What the person hears of many moves: one the server refused went back alone, and the rest stay filed, named by
/// their key, folder and uid as they were. With none filed, what the first raised, or NotFound with none to file. A
/// move the worker has, queued or waiting on its account's gate, counts as queued, as it does when it is the only one.
/// A move answered for once accepted, its try to come, counts as filed.
pub fn of_many(
    accepted: &[(i64, Option<Accepted>)],
    results: &HashMap<i64, Said>,
    names: &std::collections::BTreeMap<i64, (i64, String, i64)>,
) -> Result<Value, Problem> {
    let filed: Vec<(i64, &Value)> =
        accepted.iter().filter_map(|(p, _)| results.get(p).and_then(|r| r.as_ref().ok()).map(|v| (*p, v))).collect();
    if filed.is_empty() {
        let first = accepted.iter().find_map(|(p, _)| results.get(p).and_then(|r| r.as_ref().err()));
        return Err(first.cloned().unwrap_or_else(|| Problem::not_found(GONE)));
    }
    let queued = filed
        .iter()
        .filter(|(_, said)| matches!(said.get("status").and_then(Value::as_str), Some("queued" | "waiting")))
        .count();
    let named: Vec<Value> = filed
        .iter()
        .filter_map(|(p, _)| names.get(p))
        .map(|(key, folder, uid)| json!({"key": key, "folder": folder, "uid": uid}))
        .collect();
    let undoable = filed.iter().any(|(_, said)| said.get("undoable").is_some_and(crate::command::truthy));
    Ok(json!({"ok": true, "msg": if queued > 0 { "queued" } else { "filed" }, "filed": named, "count": filed.len(),
              "failed": accepted.len() - filed.len(), "queued": queued, "undoable": undoable}))
}

/// What each message a person filed answers once it is accepted, before any try (`accepted_answer`).
fn answers_once_accepted(kind: &str, accepted: &[(i64, Option<Accepted>)]) -> HashMap<i64, Said> {
    accepted.iter().map(|(pk, one)| (*pk, accepted_answer(kind, one.as_ref()))).collect()
}

/// What a person hears of one move once it is accepted: the verb's word, as a client says it, with the status
/// `accepted`: its try is still to come (`Filing::try_accepted`), and what becomes of it is told as events. A resubmit
/// of a request already accepted, or one whose claim another try has, is `queued`; one with no message to move is
/// NotFound.
fn accepted_answer(kind: &str, accepted: Option<&Accepted>) -> Said {
    let Some(accepted) = accepted else { return Err(Problem::not_found(GONE)) };
    if !accepted.created || accepted.claimed.is_none() {
        return Ok(json!({"ok": true, "msg": "queued", "status": "queued", "undoable": false}));
    }
    Ok(json!({"ok": true, "msg": filed(kind), "status": ACCEPTED, "undoable": accepted.undoable}))
}

/// The answer for marked rows: `of_many`'s, with how many rows failed whole and whether any only in part.
fn rows_said(
    accepted: &[(i64, Option<Accepted>)],
    results: &HashMap<i64, Said>,
    members: &[Vec<i64>],
    names: &std::collections::BTreeMap<i64, (i64, String, i64)>,
) -> Result<Value, Problem> {
    let mut said = of_many(accepted, results, names)?;
    let (rows_failed, partial) = rows_tally(results, members);
    said["rows_failed"] = json!(rows_failed);
    said["partial"] = json!(partial);
    Ok(said)
}

/// Marked rows accepted: each message with its acceptance, the messages each row stands for, and their names.
type AcceptedRows = (Vec<(i64, Option<Accepted>)>, Vec<Vec<i64>>, std::collections::BTreeMap<i64, (i64, String, i64)>);

/// Moves a person was answered for once they were accepted, whose tries are still to come: `Filing::try_accepted`
/// runs them once that answer has gone.
#[derive(Debug)]
#[must_use = "a move accepted waits for its try, which try_accepted runs"]
pub struct Accepting {
    kind: String,
    accepted: Vec<(i64, Option<Accepted>)>,
}

impl Accepting {
    /// Whether no try is to come: nothing was accepted afresh.
    pub fn is_empty(&self) -> bool {
        !self.accepted.iter().any(|(_, one)| one.as_ref().is_some_and(|a| a.created && a.claimed.is_some()))
    }
}

/// How marked rows came out, each standing for members of its own: a row failed if none of its messages was filed,
/// and is partial if only some were.
fn rows_tally(results: &HashMap<i64, Said>, members: &[Vec<i64>]) -> (usize, bool) {
    let each: Vec<usize> =
        members.iter().map(|pks| pks.iter().filter(|p| results.get(p).is_some_and(Result::is_ok)).count()).collect();
    let failed = each.iter().filter(|n| **n == 0).count();
    let partial = each.iter().zip(members).any(|(n, pks)| *n > 0 && *n < pks.len());
    (failed, partial)
}

#[derive(Debug)]
pub struct Filing {
    commands: Arc<MailCommands>,
    ingest: Arc<Ingest>,
    syncs: Arc<dyn FolderSyncs>,
    folders: Arc<Folders>,
    gates: Arc<dyn Gates>,
    clock: Arc<dyn Clock>,
    events: Arc<dyn Events>,
    tokens: Arc<dyn Tokens>,
    stats: Arc<LiveStats>,
}

/// What wires Filing.
#[derive(Debug)]
pub struct FilingParts {
    pub commands: Arc<MailCommands>,
    pub ingest: Arc<Ingest>,
    /// What reads a folder again where a discarded move's message couldn't be read back.
    pub syncs: Arc<dyn FolderSyncs>,
    pub folders: Arc<Folders>,
    pub gates: Arc<dyn Gates>,
    pub clock: Arc<dyn Clock>,
    pub events: Arc<dyn Events>,
    pub tokens: Arc<dyn Tokens>,
    /// The counts the page shows, which a change that lands, or is given back, moves.
    pub stats: Arc<LiveStats>,
}

impl Filing {
    /// How long the tray's Discard waits for a try at the change to end.
    pub const PENDING_WAIT: Duration = Duration::from_secs(15);

    pub fn new(parts: FilingParts) -> Filing {
        let FilingParts { commands, ingest, syncs, folders, gates, clock, events, tokens, stats } = parts;
        Filing { commands, ingest, syncs, folders, gates, clock, events, tokens, stats }
    }

    /// The worker has changes to carry: it starts on them now, and the tray shows them. What another context queued
    /// on its own (a mute marking its thread read, a snooze waking read mail unread) says so here too.
    pub fn flags_queued(&self) {
        self.commands.kick();
        self.stats.invalidate();
        self.events.publish(MailboxEvent::Page { topic: Topic::Outbox, data: json!({}) });
    }

    /// A queued change reached the server or won't, or a person asked it again or dropped it.
    pub fn settled(&self) {
        self.stats.invalidate();
        self.events.publish(MailboxEvent::Page { topic: Topic::CommandsChanged, data: json!({}) });
    }

    /// Changes a person asked for landed on their server within the request, so no worker will say so: a client
    /// reads its lists and counts again, once for the request however many messages it moved, as it does when a
    /// queued move lands (`settled`).
    pub fn landed(&self) {
        self.events.publish(MailboxEvent::Page { topic: Topic::CommandsChanged, data: json!({}) });
    }

    /// A change landed on its server: the counts, and the rail's badges, move.
    fn invalidate(&self) {
        self.stats.invalidate();
        if let Err(fault) = self.folders.invalidate(None) {
            log::warning(TAG, "the rail's counts kept couldn't go", &[], Some(fault.class));
        }
    }

    /// What keeps a move's reversal under `group`, in the block that accepts the move.
    fn pushing(&self, group: Option<&str>) -> impl Fn(&dyn Tx, &Value) -> Result<(), Fault> + '_ {
        let group = group.map(str::to_owned);
        move |tx, entry| undo::push(tx, entry, group.as_deref(), self.clock.now())
    }

    /// A move accepted and committed: a try at it, what the person hears of it, and whether it landed on its server
    /// within the request, which no worker will tell a client of. `told` says whether anyone waits for that answer:
    /// with no one waiting, a refusal goes to the tray (`MailCommands::submit_after_answer`).
    fn submit_move(&self, kind: &str, accepted: Option<&Accepted>, told: Told) -> Result<(Value, bool), Failure> {
        let Some(accepted) = accepted else { return Err(Problem::not_found(GONE).into()) };
        if !accepted.created {
            return Ok((json!({"ok": true, "msg": "queued", "status": "queued", "undoable": false}), false));
        }
        let tried = self.try_move(accepted, told, Duration::ZERO)?;
        self.said_of(kind, accepted, tried)
    }

    /// The try at a move accepted afresh, as `told` says: one after its answer leaves the gate `first` to what its
    /// asker asks next.
    fn try_move(&self, accepted: &Accepted, told: Told, first: Duration) -> Result<Outcome, Fault> {
        match told {
            Told::Now => self.commands.submit(accepted),
            Told::Later => self.commands.submit_after_answer(accepted, first),
        }
    }

    /// What `submit_move` says of a try that came to `tried`, and whether it landed.
    fn said_of(&self, kind: &str, accepted: &Accepted, tried: Outcome) -> Result<(Value, bool), Failure> {
        match tried {
            Outcome::Applied => {
                self.invalidate();
                Ok((json!({"ok": true, "msg": filed(kind), "undoable": accepted.undoable}), true))
            }
            outcome @ (Outcome::Queued | Outcome::Waiting) => {
                self.flags_queued();
                let said =
                    json!({"ok": true, "msg": "queued", "status": outcome.name(), "undoable": accepted.undoable});
                Ok((said, false))
            }
            Outcome::Cancelled => Ok((json!({"ok": true, "msg": "cancelled", "undoable": false}), false)),
            outcome => {
                // The message is listed again.
                self.stats.invalidate();
                Err(Problem::new(Kind::Conflict, refusal(kind, outcome)).into())
            }
        }
    }

    /// A move of one message a person asked for, through the command path: what they hear once it is accepted, and
    /// its try, for `try_accepted` once that answer is on its way.
    pub fn file(
        &self,
        kind: &str,
        pk: i64,
        undo_group: Option<&str>,
        mutation_id: Option<&str>,
        to: Option<&str>,
    ) -> Result<(Value, Accepting), Failure> {
        let push = self.pushing(undo_group);
        let accepted = self.commands.accept_move(kind, pk, mutation_id, Some(&push), to)?;
        let said = accepted_answer(kind, accepted.as_ref())?;
        Ok((said, Accepting { kind: kind.to_owned(), accepted: vec![(pk, accepted)] }))
    }

    /// The tries at moves a person was answered for once they were accepted (`file` and the rest), with no one
    /// waiting on them, as filing many is tried: each tells the clients what became of it, a landing as `landed`, a
    /// wait as the tray's (`flags_queued`) and a refusal as the worker's (`MailboxEvent::Restored`, the tray's
    /// error). Run it once the answer has gone, on work of its own.
    pub fn try_accepted(&self, accepting: Accepting) {
        self.try_each(&accepting.kind, &accepting.accepted, Told::Later);
    }

    /// A move of one message, telling no client, whose try the caller waits for: what it hears of it, and whether it
    /// landed within the request. What files many one at a time (a plan, a sender's cleanup) tells once for all.
    pub fn file_untold(
        &self,
        kind: &str,
        pk: i64,
        undo_group: Option<&str>,
        mutation_id: Option<&str>,
        to: Option<&str>,
    ) -> Result<(Value, bool), Failure> {
        let push = self.pushing(undo_group);
        let accepted = self.commands.accept_move(kind, pk, mutation_id, Some(&push), to)?;
        self.submit_move(kind, accepted.as_ref(), Told::Now)
    }

    /// Trash message `pk` with nothing for Undo to reverse, as blocking its sender does: whether it went or will go.
    /// One that has gone, or that its server wouldn't take, is where it was.
    pub fn trash_now(&self, pk: i64) -> Result<bool, Fault> {
        let accepted = self.commands.accept_move("trash", pk, None, None, None)?;
        match self.submit_move("trash", accepted.as_ref(), Told::Now) {
            Ok((_, landed)) => {
                if landed {
                    self.landed();
                }
                Ok(true)
            }
            Err(Failure::Problem(no)) if matches!(no.kind, Kind::NotFound | Kind::Conflict) => Ok(false),
            Err(Failure::Problem(_)) => Err(Fault::new("Problem")),
            Err(Failure::Fault(fault)) => Err(fault),
        }
    }

    /// Flag changes another program asked for (`mm_server::mcp_marks`), left to the worker: what the lists show of
    /// them is read again now, as it is when each reaches its server.
    pub fn queue_flags(&self, changes: &[(i64, Vec<(&str, bool)>)]) -> Result<(), Fault> {
        self.commands.queue_flags(changes)?;
        self.invalidate();
        self.flags_queued();
        self.landed();
        Ok(())
    }

    /// Moves another program asked for (`mm_server::mcp_moves`), left to the worker, each a copy by its key and its
    /// folder, with its request's name: archived, or moved to the folder `to`. Whether each was accepted.
    pub fn queue_moves(
        &self,
        moves: &[(i64, &str, &str)],
        accounts: &BTreeSet<&str>,
        to: Option<&str>,
    ) -> Result<Vec<bool>, Fault> {
        let accepted = self.commands.queue_moves(if to.is_some() { "move" } else { "archive" }, moves, to)?;
        if let Some(to) = to {
            accounts.iter().try_for_each(|account| self.folders.touched(account, to))?;
        }
        self.invalidate();
        self.flags_queued();
        self.landed();
        Ok(accepted)
    }

    /// A flag change, through the command path: what the person hears of it.
    pub fn set_flags(&self, pk: i64, flags: &[(&str, bool)], mutation_id: Option<&str>) -> Result<Value, Failure> {
        let Some(accepted) = self.commands.accept_flags(pk, flags, mutation_id)? else {
            return Err(Problem::not_found(GONE).into());
        };
        if !accepted.created {
            return Ok(json!({"ok": true, "msg": "queued", "status": "queued", "undoable": false}));
        }
        match self.commands.submit(&accepted)? {
            Outcome::Applied => {
                self.invalidate();
                Ok(json!({"ok": true, "msg": "ok", "undoable": false}))
            }
            outcome @ (Outcome::Queued | Outcome::Waiting) => {
                self.flags_queued();
                Ok(json!({"ok": true, "msg": "queued", "status": outcome.name(), "undoable": false}))
            }
            Outcome::Cancelled => Ok(json!({"ok": true, "msg": "cancelled", "undoable": false})),
            _ => Err(Problem::new(Kind::Conflict, "the server refused the flag change").into()),
        }
    }

    /// The message a move to a picked folder names and where it goes, as (its account, the folder), once it's a
    /// folder the message's own account may file into. Reads and lets go, and may ask the server what folders it has.
    fn picked_folder(&self, pk: i64, to: &str) -> Result<String, Failure> {
        if to.is_empty() {
            return Err(Problem::bad_request().into());
        }
        let Some(row) = command_ports::read(self.commands.store(), |tx| tx.message(pk))? else {
            return Err(Problem::not_found(GONE).into());
        };
        if row.folder == to {
            return Err(Problem::refused("it's in that folder already").into());
        }
        self.folders.ensure_takes_filing(&row.account, to)?;
        Ok(row.account)
    }

    /// Move one message to a folder of its account's that a person picked, as `file` does.
    pub fn move_to(
        &self,
        pk: i64,
        to: &str,
        undo_group: Option<&str>,
        mutation_id: Option<&str>,
    ) -> Result<(Value, Accepting), Failure> {
        let account = self.picked_folder(pk, to)?;
        let filed = self.file("move", pk, undo_group, mutation_id, Some(to))?;
        self.folders.touched(&account, to)?;
        Ok(filed)
    }

    /// The messages a conversation's row stands for: its thread in its folder. One without a thread id is a
    /// conversation of one, never the folder's unthreaded pool.
    fn conversation_of(tx: &dyn Tx, pk: i64) -> Result<Vec<i64>, Fault> {
        let Some(row) = tx.message(pk)? else { return Ok(Vec::new()) };
        if row.has_thread() {
            return tx.thread_pks_in(&row.account, &row.folder, row.thread_id.as_deref().unwrap_or_default());
        }
        Ok(vec![pk])
    }

    /// Archive, trash or move a whole conversation: every message sharing the anchor's thread in the anchor's folder.
    /// One transaction accepts them all under one undo group, so they leave the lists together and a single Undo
    /// restores them. The answer is once they are accepted; then each is tried on its own (`try_accepted`).
    pub fn file_thread(
        &self,
        kind: &str,
        pk: i64,
        to: Option<&str>,
        undo_group: Option<&str>,
        mutation_id: Option<&str>,
    ) -> Result<(Value, Accepting), Failure> {
        let account = match to {
            Some(to) => Some(self.picked_folder(pk, to)?),
            None => None,
        };
        let group = match undo_group {
            Some(g) if !g.is_empty() => g.to_owned(),
            _ => format!("thread:{}", self.tokens.hex(6)),
        };
        let push = self.pushing(Some(&group));
        let (accepted, names) = command_ports::write(self.commands.store(), |tx| {
            let pks = Self::conversation_of(tx, pk)?;
            let names = tx.names_of(&pks)?;
            let mut accepted = Vec::new();
            for p in pks {
                accepted.push((p, self.commands.accept_move_within(tx, kind, p, mutation_id, Some(&push), to)?));
            }
            Ok((accepted, names))
        })?;
        let said = of_many(&accepted, &answers_once_accepted(kind, &accepted), &names)?;
        if let (Some(account), Some(to)) = (account, to) {
            self.folders.touched(&account, to)?;
        }
        Ok((said, Accepting { kind: kind.to_owned(), accepted }))
    }

    /// The messages a marked row stands for, none if its copy has gone.
    fn row_members(tx: &dyn Tx, named: &NamedCopy, whole: bool) -> Result<Vec<i64>, Fault> {
        let Some(pk) = tx.copy_pk(named.0, &named.1, named.2)? else { return Ok(Vec::new()) };
        if whole { Self::conversation_of(tx, pk) } else { Ok(vec![pk]) }
    }

    /// Archive, trash or junk the marked rows a person marked as one: the answer once they are accepted, and their
    /// tries, for `try_accepted`. A row counts as failed if none of its messages could be, and is `partial` if some
    /// were.
    pub fn file_many(
        &self,
        verb: &str,
        rows: &[(NamedCopy, bool)],
        undo_group: Option<&str>,
        mutation_id: Option<&str>,
    ) -> Result<(Value, Accepting), Failure> {
        self.file_rows(verb, rows, undo_group, mutation_id, None)
    }

    /// File the rows as one as `file_many` does, but the caller waits for their tries (Tidy's run, a sender's
    /// cleanup): a row counts as failed if none of its messages was filed, which a refusal counts in.
    pub fn file_many_now(
        &self,
        verb: &str,
        rows: &[(NamedCopy, bool)],
        undo_group: Option<&str>,
        mutation_id: Option<&str>,
    ) -> Result<Value, Failure> {
        let (accepted, members, names) = self.accept_rows(verb, rows, undo_group, mutation_id, None)?;
        let results = self.try_each(verb, &accepted, Told::Now);
        Ok(rows_said(&accepted, &results, &members, &names)?)
    }

    /// Move the marked rows to a folder a person picked, as `file_many` files them. A folder is one account's, so
    /// rows of two accounts are refused whole, before any leaves a list.
    pub fn move_many(
        &self,
        to: &str,
        rows: &[(NamedCopy, bool)],
        undo_group: Option<&str>,
        mutation_id: Option<&str>,
    ) -> Result<(Value, Accepting), Failure> {
        let accounts: HashSet<String> = command_ports::read(self.commands.store(), |tx| {
            let mut accounts = HashSet::new();
            for ((key, folder, uid), _) in rows {
                if let Some(pk) = tx.copy_pk(*key, folder, *uid)? {
                    accounts.extend(tx.message(pk)?.map(|m| m.account));
                }
            }
            Ok(accounts)
        })?;
        if accounts.is_empty() {
            return Err(Problem::not_found(GONE).into());
        }
        if accounts.len() > 1 {
            return Err(Problem::refused("those are in different accounts").into());
        }
        if to.is_empty() {
            return Err(Problem::bad_request().into());
        }
        let account = accounts.into_iter().next().unwrap_or_default();
        self.folders.ensure_takes_filing(&account, to)?;
        let filed = self.file_rows("move", rows, undo_group, mutation_id, Some(to))?;
        self.folders.touched(&account, to)?;
        Ok(filed)
    }

    fn file_rows(
        &self,
        verb: &str,
        rows: &[(NamedCopy, bool)],
        undo_group: Option<&str>,
        mutation_id: Option<&str>,
        to: Option<&str>,
    ) -> Result<(Value, Accepting), Failure> {
        let (accepted, members, names) = self.accept_rows(verb, rows, undo_group, mutation_id, to)?;
        let said = rows_said(&accepted, &answers_once_accepted(verb, &accepted), &members, &names)?;
        Ok((said, Accepting { kind: verb.to_owned(), accepted }))
    }

    /// The marked rows' messages, each accepted under one undo group in one transaction: each with its acceptance,
    /// the messages each row stands for, and their names.
    fn accept_rows(
        &self,
        verb: &str,
        rows: &[(NamedCopy, bool)],
        undo_group: Option<&str>,
        mutation_id: Option<&str>,
        to: Option<&str>,
    ) -> Result<AcceptedRows, Fault> {
        let group = match undo_group {
            Some(g) if !g.is_empty() => g.to_owned(),
            _ => format!("bulk:{}", self.tokens.hex(6)),
        };
        let push = self.pushing(Some(&group));
        command_ports::write(self.commands.store(), |tx| {
            // Before any leaves a list.
            let mut members = Vec::new();
            for (named, whole) in rows {
                members.push(Self::row_members(tx, named, *whole)?);
            }
            let all: Vec<i64> = members.iter().flatten().copied().collect();
            let names = tx.names_of(&all)?;
            let mut taken = HashSet::new();
            let mut accepted = Vec::new();
            for p in members.iter().flatten() {
                // Two rows of one conversation.
                if taken.insert(*p) {
                    accepted.push((*p, self.commands.accept_move_within(tx, verb, *p, mutation_id, Some(&push), to)?));
                }
            }
            Ok((accepted, members, names))
        })
    }

    /// Moves accepted and committed: a try at each, as filing one message is, on the gate with no transaction open.
    /// A try takes about as long as one: past FILE_WAIT the rest are left to the worker. Once one finds its verb has
    /// no folder to go to on its account (`Outcome::NoFolder`), the rest of that account's are forgone, since each
    /// would find the same: no server is asked again, and the one refusal is all that is told.
    fn try_each(&self, kind: &str, accepted: &[(i64, Option<Accepted>)], told: Told) -> HashMap<i64, Said> {
        let mut out = HashMap::new();
        // Tries after the answer: the first leaves the gate a moment to what its asker asks next, the next message's
        // body, and the rest follow it.
        let mut first = match told {
            Told::Now => Duration::ZERO,
            Told::Later => MailCommands::YIELD,
        };
        let wait = i64::try_from((first + MailCommands::FILE_WAIT).as_micros()).unwrap_or(i64::MAX);
        let until = Moment::from_micros(self.clock.now().micros().saturating_add(wait));
        let (mut left, mut landed) = (false, false);
        let mut nowhere: HashSet<String> = HashSet::new();
        for (i, (p, one)) in accepted.iter().enumerate() {
            let undoable = one.as_ref().is_some_and(|a| a.undoable);
            let fresh = one.as_ref().filter(|a| a.created && a.claimed.is_some());
            let late = i > 0 && one.as_ref().is_some_and(|a| a.created) && self.clock.now() >= until;
            let said = match (late, one, fresh) {
                (_, _, Some(one)) if nowhere.contains(&one.account) => self
                    .commands
                    .forgo(one)
                    .map_err(Failure::from)
                    .and_then(|()| self.said_of(kind, one, Outcome::NoFolder))
                    .map(|(said, _)| said),
                (true, Some(one), _) => self.commands.leave_to_worker(one).map_err(Failure::from).map(|status| {
                    left = true;
                    json!({"ok": true, "msg": "queued", "status": status.name(), "undoable": undoable})
                }),
                (false, _, Some(one)) => {
                    self.try_move(one, told, std::mem::take(&mut first)).map_err(Failure::from).and_then(|tried| {
                        if tried == Outcome::NoFolder {
                            nowhere.insert(one.account.clone());
                        }
                        let (said, went) = self.said_of(kind, one, tried)?;
                        landed |= went;
                        Ok(said)
                    })
                }
                _ => self.submit_move(kind, one.as_ref(), told).map(|(said, went)| {
                    landed |= went;
                    said
                }),
            };
            let said = match said {
                Ok(value) => Ok(value),
                Err(Failure::Problem(no)) if matches!(no.kind, Kind::NotFound | Kind::Conflict) => Err(no),
                Err(failure) => {
                    // It's back in the queue; the rest are claimed, and wait on this loop.
                    let class = match &failure {
                        Failure::Fault(fault) => fault.class,
                        Failure::Problem(_) => "Problem",
                    };
                    log::warning(TAG, "%(what)s failed", &[(Field::What, kind)], Some(class));
                    self.flags_queued();
                    Ok(json!({"ok": true, "status": "queued", "undoable": undoable}))
                }
            };
            out.insert(*p, said);
        }
        if left {
            self.flags_queued();
        }
        // Once for them all; the worker tells of each it was left.
        if landed {
            self.landed();
        }
        out
    }

    /// The tray's Retry: a change the queue gave up on goes back in.
    pub fn pending_retry(&self, id: i64) -> Result<Value, Failure> {
        if !self.commands.retry(id)? {
            return Err(Problem::not_found("").into());
        }
        // Due now, which no wait for the next one due says.
        self.commands.kick();
        self.settled();
        Ok(json!({"ok": true}))
    }

    /// The tray's Discard, on the account's gate. A message whose row went when it was queued, or that the server put
    /// back where it was, is read back. A gate that stays held is Busy.
    pub fn pending_discard(&self, id: i64) -> Result<Value, Failure> {
        let Some(row) = command_ports::read(self.commands.store(), |tx| tx.command(id))? else {
            return Err(Problem::not_found("").into());
        };
        let job = || -> Result<bool, Failure> {
            let Some(Withdrawn { row: gone, .. }) = self.commands.discard(id)? else { return Ok(false) };
            if gone.kind == "flag" || gone.message_id.is_empty() {
                return Ok(true);
            }
            let listed = command_ports::read(self.commands.store(), |tx| {
                tx.copy_in(&gone.account, &gone.src_folder, &gone.message_id, false)
            })?;
            if !listed {
                let read = self.ingest.ingest_message(&gone.account, &gone.src_folder, &gone.message_id);
                if let Err(e) = &read {
                    log::warning("pending", "reading a discarded move's message back", &[], Some(e.class()));
                }
                if !matches!(read, Ok(stored) if stored > 0) {
                    self.syncs.read_again(&gone.account, &gone.src_folder, &[gone.message_id]);
                }
            }
            Ok(true)
        };
        match on_gate(&*self.gates, &row.account, Priority::Interactive, Wait::For(Self::PENDING_WAIT), job) {
            Err(Refused::Busy) => return Err(Problem::new(Kind::Busy, "").into()),
            Err(Refused::Nested) => return Err(Fault::new("NestedGate").into()),
            Ok(Err(failure)) => return Err(failure),
            Ok(Ok(false)) => return Err(Problem::not_found("").into()),
            Ok(Ok(true)) => {}
        }
        self.settled();
        Ok(json!({"ok": true}))
    }
}

//! One path for a change to the mail on a server, online or offline.
//!
//! Accept, in one transaction: the command's row, its message out of the lists (or its flags shown) and what Undo
//! will need. Try (`tries`), a job on the account's gate, which a caller waits for only so long, and a person's change
//! none of (`submit_after_answer`): it is answered once accepted, and hears the rest as events. Settle, under the same
//! gate: `applied`, what the server's answer left and the local rows commit together. A connection failure leaves the
//! row for the worker (`worker`), which backs off and tries again, and a try that followed another asks the server
//! first (`ServerOps::apply`), so a change applies once. An Undo and a Discard take one back (`taking_back`). Moves
//! alike, thousands filed at once, are tried and taken back many at a time (`together`).
//!
//! The changes of one message need no order, so each goes by itself, and none waits behind another that keeps failing.
//! A message has at most one move on its way, as it is off the lists from then on, and one mark of each flag, the last
//! asked (`marks::queue`). A mark goes where its message goes: as a move lands, or is taken back, the marks still to
//! come are aimed at the copy there is then. Until it is known where a move that has begun left its message, they wait.
//!
//! The queue is durable, over the mail_commands table: an atomic claim, the `applied` flag as the exactly-once gate,
//! backoff doubling from 20 seconds to 15 minutes, and rows a crash left running put back.

mod taking_back;
mod together;
mod tries;
mod worker;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_kernel::seams::Clock;
use mm_kernel::when;
use serde_json::{Value, json};

use crate::command::{self, Accepted, At, Command, Message};
use crate::command_ports::{self, CommandStore, MoveAccounts, NewCommand, Tokens, Tx};
use crate::folders::Folders;
use crate::gates::{Gates, Priority, Refused, Wait, on_gate};
use crate::marks::{self, By};
use crate::server_ops::ServerOps;
use crate::session::{MailServer, ServerError};
use crate::sync_ports::{Events, GivenBack, MailboxEvent};
use crate::undo;
use crate::workers::Kick;

pub use taking_back::{Taken, TakenBack, ToRead};
pub use together::CameTo;
pub use tries::Told;

const TAG: &str = "commands";

/// What a read-only process answers a change to the mail it may not make: nothing is queued.
pub use mm_kernel::errors::READ_ONLY;

/// Why a try at a command didn't come to an outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TryFailed {
    Server(ServerError),
    /// The store's trouble, or a panic.
    Fault(Fault),
}

impl TryFailed {
    pub fn class(self) -> &'static str {
        match self {
            TryFailed::Server(e) => e.class(),
            TryFailed::Fault(fault) => fault.class,
        }
    }

    /// Whether the server said nothing in the time it was given: it may still be at what it was asked.
    fn is_silence(self) -> bool {
        self == TryFailed::Server(ServerError::SILENCE)
    }
}

impl From<Fault> for TryFailed {
    fn from(fault: Fault) -> TryFailed {
        TryFailed::Fault(fault)
    }
}

impl From<ServerError> for TryFailed {
    fn from(error: ServerError) -> TryFailed {
        TryFailed::Server(error)
    }
}

#[derive(Debug)]
pub struct MailCommands {
    store: Arc<dyn CommandStore>,
    accounts: Arc<dyn MoveAccounts>,
    server: ServerOps,
    folders: Arc<Folders>,
    gates: Arc<dyn Gates>,
    clock: Arc<dyn Clock>,
    events: Arc<dyn Events>,
    tokens: Arc<dyn Tokens>,
    /// This process only reads: a change is refused before anything is queued or shown, so none waits for a run that
    /// writes; one queued before still waits for one.
    read_only: bool,
    /// Wakes the worker.
    kicked: Arc<Kick>,
}

/// What wires MailCommands.
#[derive(Debug)]
pub struct CommandParts {
    pub store: Arc<dyn CommandStore>,
    pub accounts: Arc<dyn MoveAccounts>,
    pub server: ServerOps,
    pub folders: Arc<Folders>,
    pub gates: Arc<dyn Gates>,
    pub clock: Arc<dyn Clock>,
    pub events: Arc<dyn Events>,
    pub tokens: Arc<dyn Tokens>,
    pub read_only: bool,
}

impl MailCommands {
    /// About a day of tries, as the backoff goes: an outage isn't a reason to put mail back.
    pub const MAX_ATTEMPTS: i64 = 101;
    /// How long a click waits for the account's gate before the worker takes it over.
    pub const FILE_WAIT: Duration = Duration::from_millis(2500);
    /// How long a person's change, answered once it was accepted, leaves its account's gate to whatever they ask next
    /// before its try (`submit_after_answer`): the next message's body, asked as the answer comes, goes first. A move's
    /// message is hidden already and its Undo offered, and a mark shown, so this costs them nothing they see.
    pub const YIELD: Duration = Duration::from_millis(300);
    /// Seconds a click's try waits for each answer: FILE_WAIT and this are all a hung server costs a click.
    pub const TRY_TIMEOUT: u64 = 12;
    /// Seconds a change is left alone once its server said nothing: it may still be at it.
    pub const AFTER_SILENCE: i64 = 60;
    const BACKOFF_BASE: i64 = 20;
    const BACKOFF_CAP: i64 = 900;
    /// The longest the worker waits between drains, in seconds, kicked or not.
    pub const POLL: i64 = 30;
    /// How long a folder's change waits for the account's gate: no worker takes one over, so a person hears.
    pub const FOLDER_WAIT: Duration = Duration::from_secs(10);

    pub fn new(parts: CommandParts) -> MailCommands {
        let CommandParts { store, accounts, server, folders, gates, clock, events, tokens, read_only } = parts;
        let kicked = Arc::new(Kick::default());
        MailCommands { store, accounts, server, folders, gates, clock, events, tokens, read_only, kicked }
    }

    pub fn store(&self) -> &dyn CommandStore {
        &*self.store
    }

    pub fn server(&self) -> &ServerOps {
        &self.server
    }

    pub(crate) fn now(&self) -> i64 {
        self.clock.now().whole_seconds()
    }

    fn now_iso(&self) -> String {
        when::iso(self.clock.now())
    }

    /// The name of a request nothing asks again: its own.
    fn new_request(&self) -> String {
        self.tokens.hex(16)
    }

    /// A read-only process changes nothing on a server, and queues nothing for later: it refuses a change before
    /// anything is written, so the message stays as it was here too.
    pub(crate) fn refuse_writes(&self) -> Result<(), Fault> {
        if self.read_only { Err(READ_ONLY) } else { Ok(()) }
    }

    // ── accept ──

    /// Accept a move of message `pk` in the caller's block, which commits it with whatever else it accepts: None
    /// when there is no such message, it is on its way out already or it is in the folder `to` names already. `to`
    /// is a folder a person picked, for a `move`. `request` names a request that may be asked again, which then finds
    /// what it accepted before; without a name each is its own. An Undo can take back only one whose `reversal` the
    /// caller puts on the stack in the same block (`undo::push`). Submit only once the block has committed. A read-only
    /// process refuses it (`READ_ONLY`) before anything is read.
    pub fn accept_move_within(
        &self,
        tx: &dyn Tx,
        kind: &str,
        pk: i64,
        request: Option<&str>,
        to: Option<&str>,
    ) -> Result<Option<Accepted>, Fault> {
        self.refuse_writes()?;
        let Some(row) = tx.message(pk)?.filter(|row| command::takes_a_move(row, to)) else { return Ok(None) };
        let row = self.archived_copy(tx, kind, row)?;
        let accepted = match self.queue_move(tx, kind, &row, request, to)? {
            None => Accepted { account: row.account, claimed: None, reversal: None },
            Some(id) => {
                let reversal = command::undo_entry(kind, id, &row);
                Accepted { account: row.account, claimed: tx.claim(id)?, reversal }
            }
        };
        Ok(Some(accepted))
    }

    /// The copy that a move of `kind` asked of `row` is of: that one, but for an archive on Gmail, which takes a
    /// message out of the Inbox and leaves it under its labels. Asked of it under one of those, it is of its copy in
    /// the Inbox, where one is listed there.
    fn archived_copy(&self, tx: &dyn Tx, kind: &str, row: Message) -> Result<Message, Fault> {
        if kind != "archive" || row.folder == "INBOX" || row.mid().is_empty() {
            return Ok(row);
        }
        let Some(pk) = tx.newest_copy_in(&row.account, "INBOX", &row.mid())? else { return Ok(row) };
        let account = self.accounts.move_account(&row.account)?;
        // One in Spam or the Trash is under no label: another mail has its Message-ID.
        let labelled = account.is_some_and(|account| account.provider.archive_is_label_removal)
            && !self.is_outside(&row.account, &row.folder)?;
        let copy = if labelled { tx.message(pk)?.filter(|copy| copy.pending_removal.is_none()) } else { None };
        Ok(copy.unwrap_or(row))
    }

    /// The command of a move of the message `row`, queued and claimed by nobody, and its message off the lists it
    /// leaves: None for a request seen before. It takes the place of a move of it asked before, one given up on or,
    /// where its folder was numbered afresh and listed it again, one still to go: that leaves the tray, and nothing to
    /// undo.
    fn queue_move(
        &self,
        tx: &dyn Tx,
        kind: &str,
        row: &Message,
        request: Option<&str>,
        to: Option<&str>,
    ) -> Result<Option<i64>, Fault> {
        let (email, mid) = (row.account.as_str(), row.mid());
        let epoch = tx.uidvalidity(email, &row.folder)?;
        let params = command::move_params(row, epoch);
        let request = request.map_or_else(|| self.new_request(), str::to_owned);
        let inserted = tx.insert_command(&NewCommand {
            account: email,
            idempotency_key: &command::idempotency_key(kind, email, &mid, row.pk, &request),
            kind,
            message_id: &mid,
            src_folder: &row.folder,
            dest: to,
            params: &params,
            created_at: &self.now_iso(),
        })?;
        let Some(id) = inserted else { return Ok(None) };
        for before in tx.open_changes_of(email, &mid)? {
            if before.id != id && !before.is_mark() && before.at().may_be(row.at(epoch)) {
                command_ports::take_the_place_of(tx, id, &before)?;
                // What that one hid here is this one's to hide, and its rows under other labels are listed again.
                let hid = Hidden::by(tx, &before)?;
                tx.restore_pending(before.id)?;
                hid.here.into_iter().try_for_each(|pk| tx.mark_pending_removal(pk, id))?;
                tx.cancel_unapplied(before.id)?;
                undo::forget(tx, before.id)?;
            }
        }
        self.take_off(tx, id, row, kind, to)?;
        Ok(Some(id))
    }

    /// The message `row` off the lists that the move `id` of `kind` takes it out of.
    fn take_off(&self, tx: &dyn Tx, id: i64, row: &Message, kind: &str, to: Option<&str>) -> Result<(), Fault> {
        tx.mark_pending_removal(row.pk, id)?;
        // One in Spam or the Trash is under no label: another mail has its Message-ID.
        if self.leaves_every_label(&row.account, kind, to)? && !self.is_outside(&row.account, &row.folder)? {
            for (pk, folder) in tx.shown_elsewhere(row.pk)? {
                if !self.is_outside(&row.account, &folder)? {
                    tx.mark_pending_removal(pk, id)?;
                }
            }
        }
        Ok(())
    }

    /// Whether `folder` is the account's Spam or Trash.
    fn is_outside(&self, account: &str, folder: &str) -> Result<bool, Fault> {
        Ok(["junk", "trash"].contains(&self.folders.role_as_listed(account, folder)?))
    }

    /// Whether a move takes its message out of every other folder too, as Gmail has what is in Spam or the Trash under
    /// no label.
    fn leaves_every_label(&self, account: &str, kind: &str, to: Option<&str>) -> Result<bool, Fault> {
        let outside = match to {
            Some(folder) => self.is_outside(account, folder)?,
            None => matches!(kind, "junk" | "trash"),
        };
        Ok(outside && self.accounts.move_account(account)?.is_some_and(|it| it.provider.archive_is_label_removal))
    }

    /// Accept these moves for the worker, with no try a caller waits for and nothing on the undo stack: each message
    /// leaves the lists at once, all of them or, where the store fails, none. Each names the copy, by its key and its
    /// folder, and its request, by which its command is found again (`command::idempotency_key`). Whether each was
    /// accepted: one that is gone, on its way out already or in `to` isn't, nor one with no Message-ID, which nothing
    /// could find again to put back. A read-only process refuses them (`READ_ONLY`) before anything is written.
    pub fn queue_moves(&self, kind: &str, moves: &[(i64, &str, &str)], to: Option<&str>) -> Result<Vec<bool>, Fault> {
        self.refuse_writes()?;
        command_ports::write(&*self.store, |tx| {
            let mut accepted = Vec::with_capacity(moves.len());
            for (key, folder, request) in moves {
                let found = tx.copy_pk(*key, folder, None)?.map_or(Ok(None), |pk| tx.message(pk))?;
                let taken = found.filter(|row| !row.mid().is_empty() && command::takes_a_move(row, to));
                if let Some(row) = &taken {
                    self.queue_move(tx, kind, row, Some(request), to)?;
                }
                accepted.push(taken.is_some());
            }
            Ok(accepted)
        })
    }

    /// What reverses the move `id`, as Undo's reversers take it (`command::undo_entry`), for one that isn't on the undo
    /// stack. None when the command is gone, or moved nothing.
    pub fn reversal(&self, id: i64) -> Result<Option<Value>, Fault> {
        let row = command_ports::read(&*self.store, |tx| tx.command(id))?;
        Ok(row.filter(|row| !row.is_mark()).map(|row| command::reversal_of(row.id, &row.account)))
    }

    /// Accept a flag change on message `pk` in the caller's block, which shows on its row at once: None when there is
    /// no such message. Submit only once the block has committed. A read-only process refuses it (`READ_ONLY`) before
    /// anything is written.
    pub fn accept_flags_within(
        &self,
        tx: &dyn Tx,
        pk: i64,
        flags: &[(&str, bool)],
        by: By,
    ) -> Result<Option<Accepted>, Fault> {
        self.refuse_writes()?;
        let Some(row) = tx.message(pk)? else { return Ok(None) };
        let queued = marks::queue(tx, &row, flags, by, &self.new_request(), &self.now_iso())?;
        let claimed = queued.map_or(Ok(None), |id| tx.claim(id))?;
        Ok(Some(Accepted { account: row.account, claimed, reversal: None }))
    }

    /// Accept these flag changes for the worker, with no try a caller waits for: each shows on its row at once, all of
    /// them or, where the store fails, none. A message that is gone, or on its way out, is passed over. A read-only
    /// process refuses them (`READ_ONLY`) before anything is written.
    pub fn queue_flags(&self, changes: &[(i64, Vec<(&str, bool)>)]) -> Result<(), Fault> {
        self.refuse_writes()?;
        let (request, at) = (self.new_request(), self.now_iso());
        command_ports::write(&*self.store, |tx| {
            for (pk, flags) in changes {
                if let Some(row) = tx.message(*pk)?.filter(|row| row.pending_removal.is_none()) {
                    marks::queue(tx, &row, flags, By::Request, &request, &at)?;
                }
            }
            Ok(())
        })
    }

    /// No one waits for a try at these any more, as a click on many gives up in the end: the worker has them.
    pub fn leave_to_worker(&self, accepted: &[&Accepted]) -> Result<(), Fault> {
        command_ports::write(&*self.store, |tx| {
            accepted.iter().filter_map(|one| one.claimed.as_ref()).try_for_each(|row| tx.put_back(row.id, 0))
        })
    }

    // ── a folder's change ──

    /// `change` on a session of `account`'s server, as a job on its gate a person waits for: a folder made, renamed or
    /// deleted. It never queues, since a change made later could meet a folder changed since. In a read-only process it
    /// is refused before anything is asked, and with the gate held past FOLDER_WAIT it is busy and never ran.
    pub fn change_folder<T>(
        &self,
        account: &str,
        change: impl FnOnce(&mut dyn MailServer) -> Result<T, ServerError>,
    ) -> Result<Result<T, ServerError>, Failure> {
        self.refuse_writes()?;
        let ran = on_gate(&*self.gates, account, Priority::Interactive, Wait::For(Self::FOLDER_WAIT), || {
            self.server.on_server(account, Some(Self::TRY_TIMEOUT), change)
        });
        match ran {
            Ok(answer) => Ok(answer),
            Err(Refused::Busy) => Err(Problem::new(Kind::Busy, "").into()),
            Err(Refused::Nested) => Err(Fault::new("NestedGate").into()),
        }
    }

    // ── the rows a change is of ──

    /// The row here of `copy`, which is of the message of the change `row`: the one at its UID, as a try takes it, or
    /// where that isn't known, or the folder is numbered afresh since, the newest there with its Message-ID.
    fn row_at(tx: &dyn Tx, row: &Command, copy: At<'_>) -> Result<Option<i64>, Fault> {
        match copy.uid_now(tx.uidvalidity(&row.account, copy.folder)?) {
            Some(uid) => tx.pk_at(&row.account, copy.folder, uid),
            None if row.message_id.is_empty() => Ok(None),
            None => tx.newest_copy_in(&row.account, copy.folder, &row.message_id),
        }
    }

    /// The same of the copy the change is of.
    fn row_in_folder(tx: &dyn Tx, row: &Command) -> Result<Option<Message>, Fault> {
        Self::row_at(tx, row, row.at())?.map_or(Ok(None), |pk| tx.message(pk))
    }

    /// Its message's row wherever that is now: in the folder the change was asked in, else the newest with its
    /// Message-ID, as another client may have filed it since.
    fn row_anywhere(tx: &dyn Tx, row: &Command) -> Result<Option<Message>, Fault> {
        match Self::row_in_folder(tx, row)? {
            Some(message) => Ok(Some(message)),
            None => tx.message_by_msgid(&row.account, &row.message_id),
        }
    }

    // ── the tray ──

    /// What the pending-changes tray shows: the changes that haven't reached a server, newest first, and how many
    /// wait and how many were given up on. A subject the row doesn't hold comes from its message.
    pub fn list_open(&self, limit: i64) -> Result<Value, Fault> {
        command_ports::read(&*self.store, |tx| {
            let mut items = Vec::new();
            for row in tx.open_commands(limit)? {
                let subject = match row.param("subject") {
                    Some(subject) => subject.clone(),
                    None => Self::row_anywhere(tx, &row)?.map_or(json!(""), |message| json!(message.subject)),
                };
                items.push(command::tray_item(&row, &subject));
            }
            let (waiting, stuck) = command::tray_counts(&tx.open_counts()?);
            Ok(json!({"items": items, "waiting": waiting, "stuck": stuck}))
        })
    }

    /// How many changes stand in each state, done ones too: what `/api/debug/health` shows.
    pub fn counts(&self) -> Result<BTreeMap<String, i64>, Fault> {
        command_ports::read(&*self.store, |tx| tx.counts())
    }

    /// Ask again for a change given up on: a move's message leaves the lists as when it was accepted, and a mark is
    /// asked anew of its message where that is now. False when it isn't one. A read-only process refuses it: it would
    /// wait for a run that writes.
    pub fn retry(&self, id: i64) -> Result<bool, Fault> {
        self.refuse_writes()?;
        command_ports::write(&*self.store, |tx| {
            let Some(row) = tx.command(id)?.filter(|row| row.state == "error") else { return Ok(false) };
            if row.is_mark() {
                tx.cancel_unapplied(id)?;
                if let Some(message) = Self::row_anywhere(tx, &row)? {
                    let flags = row.flags();
                    let flags: Vec<(&str, bool)> = flags.iter().map(|(name, on)| (name.as_str(), *on)).collect();
                    marks::queue(tx, &message, &flags, By::Request, &self.new_request(), &self.now_iso())?;
                }
                return Ok(true);
            }
            tx.requeue(id)?;
            if let Some(message) = Self::row_in_folder(tx, &row)? {
                self.take_off(tx, id, &message, &row.kind, row.dest.as_deref())?;
            }
            Ok(true)
        })
    }

    /// Wake the worker now rather than at its next poll: something was queued for it.
    pub fn kick(&self) {
        self.kicked.kick();
    }
}

/// The rows a move hides.
struct Hidden {
    /// In the folder it was asked in.
    here: Vec<i64>,
    /// Under other labels, which its message leaves too (Gmail's Spam and Trash).
    elsewhere: Vec<i64>,
}

impl Hidden {
    fn by(tx: &dyn Tx, row: &Command) -> Result<Hidden, Fault> {
        let (here, elsewhere): (Vec<_>, Vec<_>) =
            tx.pending_removal(row.id)?.into_iter().partition(|(_, folder)| *folder == row.src_folder);
        let pks = |rows: Vec<(i64, String)>| rows.into_iter().map(|(pk, _)| pk).collect();
        Ok(Hidden { here: pks(here), elsewhere: pks(elsewhere) })
    }
}

/// What tells the clients that the change `row` was given back, and why, as the tray says it. Of one nobody asked for,
/// only that mail changed.
pub(crate) fn given_back(row: &Command, why: &str) -> MailboxEvent {
    let given_back = (!row.is_by_itself()).then(|| GivenBack { kind: row.kind.clone(), why: why.to_owned() });
    MailboxEvent::Restored { id: row.id, account: row.account.clone(), given_back }
}

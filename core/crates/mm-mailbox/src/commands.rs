//! One path for a change to the mail on a server, online or offline.
//!
//! Accept, in one transaction: the command's row, its message out of the lists (or its flags shown) and what Undo
//! will need. Submit: a try on the account's gate, which a caller waits for only so long, and a person's change none of
//! (`submit_after_answer`): it is answered once accepted, and hears the rest as events. A message's changes reach its
//! server in the order they were asked (`try_on_gate`). Settle, under the same gate: `applied`, what the server's
//! answer left and the local rows commit together. A connection failure leaves the row for the worker, which backs off
//! and tries again, and a try that followed another asks the server first (`ServerOps::apply`), so a change applies at
//! most once.
//!
//! The queue is durable, over the mail_commands table: an atomic claim, the `applied` flag as the exactly-once gate,
//! backoff doubling from 20 seconds to 15 minutes, and rows a crash left running put back. Its worker
//! (`workers::run_forever`) drains it whenever kicked, when the next row comes due, and at least every `POLL`. An
//! account's server that answers again (`release`) lets go of the waits of its changes backing off, so they go now
//! rather than minutes on. A try that panics is an attempt that failed (`Panic`), as one that lost its connection is:
//! it backs off, and its message is listed again at the last; the rest of the pass goes on. A pass runs each
//! account's due changes in turn on a thread of their own, so a server that never answers holds up only its own.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use mm_kernel::errors::{Failure, Fault, Kind, Problem, caught};
use mm_kernel::log::{self, Field};
use mm_kernel::seams::Clock;
use mm_kernel::when;
use serde_json::{Value, json};

use crate::command::{self, Accepted, Command, Message, Outcome, ServerAnswer};
use crate::command_ports::{self, CommandStore, MoveAccount, MoveAccounts, NewCommand, Tokens, Tx};
use crate::destination::{self, Destination};
use crate::gates::{Gates, Priority, Refused, Wait, on_gate, on_gate_yielding};
use crate::server_ops::{PutBack, ServerOps};
use crate::session::{MailServer, ServerError};
use crate::sync_ports::{Events, MailboxEvent};
use crate::undo;
use crate::workers::{Kick, Queue};

const TAG: &str = "commands";

/// What a read-only process answers a change to the mail it may not make: nothing is queued.
pub use mm_kernel::errors::READ_ONLY;

/// What a Discard answers when the server didn't say where a move that may have reached it left the message.
const NOT_PUT_BACK: &str = "the change may have reached the server, which couldn\u{2019}t put it back now";

/// A change taken back before it applied (`MailCommands::withdraw`).
#[derive(Clone, Debug, PartialEq)]
pub struct Withdrawn {
    pub row: Command,
    /// Where the server put back a move that may have reached it; None when no server was asked.
    pub put_back: Option<PutBack>,
}

/// Why a try at a command didn't come to an outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TryFailed {
    Server(ServerError),
    Store(Fault),
}

impl TryFailed {
    pub fn class(self) -> &'static str {
        match self {
            TryFailed::Server(e) => e.class(),
            TryFailed::Store(fault) => fault.class,
        }
    }

    /// Whether the server said nothing in the time it was given: it may still be at what it was asked.
    fn is_silence(self) -> bool {
        self == TryFailed::Server(ServerError::Unreachable("Timeout"))
    }
}

impl From<Fault> for TryFailed {
    fn from(fault: Fault) -> TryFailed {
        TryFailed::Store(fault)
    }
}

impl From<ServerError> for TryFailed {
    fn from(error: ServerError) -> TryFailed {
        TryFailed::Server(error)
    }
}

/// How a try ended, on the gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tried {
    To(Outcome),
    /// It never ran: the server may still be at this change, or at one asked of its message before, which goes first.
    Behind,
}

/// What the worker's try at a change came to, as its log and the clients hear it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Worked {
    Applied,
    /// The server, or the account, won't have it, and why: its message is listed again.
    Refused(&'static str),
    /// The last attempt it is allowed failed, and why: its message is listed again.
    GaveUp(&'static str),
    /// An attempt failed, and why: another follows in so many seconds.
    Failed(&'static str, i64),
    /// It waits its turn, or an Undo or a Discard got there first.
    Nothing,
}

/// Who hears what became of a try: the person waiting on the answer (`submit`), or no one, since they were answered
/// once the change was accepted (`submit_after_answer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Told {
    Now,
    Later,
}

#[derive(Debug)]
pub struct MailCommands {
    store: Arc<dyn CommandStore>,
    accounts: Arc<dyn MoveAccounts>,
    server: ServerOps,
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
        let CommandParts { store, accounts, server, gates, clock, events, tokens, read_only } = parts;
        let kicked = Arc::new(Kick::default());
        MailCommands { store, accounts, server, gates, clock, events, tokens, read_only, kicked }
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

    /// Seconds to wait after the `attempts`-th attempt failed.
    fn backoff(attempts: i64) -> i64 {
        let doubled = 2_i64.checked_pow(u32::try_from(attempts.max(1) - 1).unwrap_or(u32::MAX)).unwrap_or(i64::MAX);
        Self::BACKOFF_CAP.min(Self::BACKOFF_BASE.saturating_mul(doubled))
    }

    /// The name of a request nothing asks again: its own.
    fn new_request(&self) -> String {
        self.tokens.hex(16)
    }

    /// The new command's row, claimed for a try now. It isn't `begun` until that try opens a session: an Undo that
    /// comes first, as one may while a try left until after the answer waits for the gate, asks no server.
    fn claim_new(&self, tx: &dyn Tx, id: i64) -> Result<Option<Command>, Fault> {
        tx.claim(id)
    }

    /// A read-only process changes nothing on a server, and queues nothing for later: it refuses a change before
    /// anything is written, so the message stays as it was here too.
    pub(crate) fn refuse_writes(&self) -> Result<(), Fault> {
        if self.read_only { Err(READ_ONLY) } else { Ok(()) }
    }

    /// Where a move goes, as far as that is known with no server: kept for an Undo before it lands.
    fn known_destination(&self, kind: &str, email: &str) -> Result<Destination, Fault> {
        Ok(match self.accounts.move_account(email)? {
            Some(account) => destination::known_without_server(kind, account.provider.archive_is_label_removal),
            // The account is gone, which a try finds out.
            None => Destination::default(),
        })
    }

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
        let Some(mut accepted) = self.move_command(tx, kind, pk, request, to)? else { return Ok(None) };
        if let Some(id) = accepted.id.filter(|_| accepted.created) {
            accepted.claimed = self.claim_new(tx, id)?;
        }
        Ok(Some(accepted))
    }

    /// The command of a move, queued and claimed by nobody, and its message off the lists: what
    /// `accept_move_within` claims for a try, and `queue_moves` leaves to the worker.
    fn move_command(
        &self,
        tx: &dyn Tx,
        kind: &str,
        pk: i64,
        request: Option<&str>,
        to: Option<&str>,
    ) -> Result<Option<Accepted>, Fault> {
        self.refuse_writes()?;
        let row = tx.message(pk)?;
        let Some(row) = row.filter(|r| command::takes_a_move(Some(r), to)) else { return Ok(None) };
        let (email, mid) = (row.account.clone(), row.mid());
        let place = match to {
            Some(to) => Destination::folder(Some(to.to_owned())),
            None => self.known_destination(kind, &email)?,
        };
        let params = command::move_params(pk, &row, tx.uidvalidity(&email, &row.folder)?);
        let request = request.map_or_else(|| self.new_request(), str::to_owned);
        let key = command::idempotency_key(kind, &email, &mid, pk, &request);
        let (id, created) = tx.insert_command(&NewCommand {
            account: &email,
            idempotency_key: &key,
            kind,
            message_id: &mid,
            src_folder: &row.folder,
            dest: place.folder.as_deref(),
            params: &params,
            created_at: &self.now_iso(),
        })?;
        let Some(id) = id.filter(|_| created) else {
            // A resubmit of the same request.
            return Ok(Some(Accepted { id, account: email, created: false, reversal: None, claimed: None }));
        };
        tx.mark_pending_removal(pk, id)?;
        let reversal = (!mid.is_empty()).then(|| command::undo_entry(kind, id, &row, &mid, &place));
        Ok(Some(Accepted { id: Some(id), account: email, created: true, reversal, claimed: None }))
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
                let found = match tx.copy_pk(*key, folder, None)? {
                    Some(pk) => tx.message(pk)?.filter(|row| !row.mid().is_empty()),
                    None => None,
                };
                accepted.push(match found {
                    Some(row) => self.move_command(tx, kind, row.pk, Some(request), to)?.is_some(),
                    None => false,
                });
            }
            Ok(accepted)
        })
    }

    /// What reverses the move `id`, as Undo's reversers take it (`command::undo_entry`), for one that isn't on the undo
    /// stack. None when the command is gone, or moved nothing.
    pub fn reversal(&self, id: i64) -> Result<Option<Value>, Fault> {
        let Some(row) = command_ports::read(&*self.store, |tx| tx.command(id))? else { return Ok(None) };
        if row.kind == "flag" {
            return Ok(None);
        }
        let drops_label = self.known_destination(&row.kind, &row.account)?.drop_inbox_label;
        Ok(Some(json!({"kind": if drops_label { "gmail_archive" } else { "move" }, "command": row.id,
                       "account": row.account, "src_folder": row.src_folder,
                       "dest_folder": row.dest.unwrap_or_default(), "message_id": row.message_id})))
    }

    /// Accept a move of message `pk` in a block of its own, with nothing for an Undo to reverse.
    pub fn accept_move(&self, kind: &str, pk: i64) -> Result<Option<Accepted>, Fault> {
        command_ports::write(&*self.store, |tx| self.accept_move_within(tx, kind, pk, None, None))
    }

    /// A flag change on message `row`, for the server, shown on the row at once, in the caller's block. The command
    /// keeps the flags it replaced, which a refusal, or one given up on, puts back.
    fn flag_command(
        &self,
        tx: &dyn Tx,
        row: &Message,
        flags: &[(&str, bool)],
        request: &str,
    ) -> Result<(Option<i64>, bool), Fault> {
        let mid = row.mid();
        let params = command::flag_params(row, tx.uidvalidity(&row.account, &row.folder)?, flags);
        let key = command::idempotency_key("flag", &row.account, &mid, row.pk, request);
        let (id, created) = tx.insert_command(&NewCommand {
            account: &row.account,
            idempotency_key: &key,
            kind: "flag",
            message_id: &mid,
            src_folder: &row.folder,
            dest: None,
            params: &params,
            created_at: &self.now_iso(),
        })?;
        if created {
            let shown: Vec<(String, bool)> = flags.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect();
            tx.set_local_flags(row.pk, &shown)?;
        }
        Ok((id, created))
    }

    /// Accept a flag change on message `pk` in the caller's block, which shows on its row at once: None when there is
    /// no such message. Submit only once the block has committed. A read-only process refuses it (`READ_ONLY`) before
    /// anything is written.
    pub fn accept_flags_within(&self, tx: &dyn Tx, pk: i64, flags: &[(&str, bool)]) -> Result<Option<Accepted>, Fault> {
        self.refuse_writes()?;
        let Some(row) = tx.message(pk)? else { return Ok(None) };
        let (id, created) = self.flag_command(tx, &row, flags, &self.new_request())?;
        let claimed = match id.filter(|_| created) {
            Some(id) => self.claim_new(tx, id)?,
            None => None,
        };
        Ok(Some(Accepted { id, account: row.account, created: created && id.is_some(), reversal: None, claimed }))
    }

    /// Accept these flag changes for the worker, with no try a caller waits for: each shows on its row at once, all of
    /// them or, where the store fails, none. A message that is gone, or on its way out, is passed over. A read-only
    /// process refuses them (`READ_ONLY`) before anything is written.
    pub fn queue_flags(&self, changes: &[(i64, Vec<(&str, bool)>)]) -> Result<(), Fault> {
        self.refuse_writes()?;
        let request = self.new_request();
        command_ports::write(&*self.store, |tx| {
            for (pk, flags) in changes {
                if let Some(row) = tx.message(*pk)?.filter(|row| row.pending_removal.is_none()) {
                    self.flag_command(tx, &row, flags, &request)?;
                }
            }
            Ok(())
        })
    }

    // ── a try, and what settles it ──

    /// The message row a change was asked on, while there is one of that number.
    fn asked_on(tx: &dyn Tx, row: &Command) -> Result<Option<Message>, Fault> {
        row.param("pk").and_then(Value::as_i64).map_or(Ok(None), |pk| tx.message(pk))
    }

    /// The local row a change is for in the folder it was asked in: the one it was asked on while that is still its
    /// message there, since a folder may hold a message twice and a try takes that copy; else the newest copy there.
    fn row_in_folder(tx: &dyn Tx, row: &Command) -> Result<Option<i64>, Fault> {
        let its_own = Self::asked_on(tx, row)?
            .filter(|m| m.account == row.account && m.folder == row.src_folder && m.mid() == row.message_id);
        match its_own {
            Some(message) => Ok(Some(message.pk)),
            None if row.message_id.is_empty() => Ok(None),
            None => tx.newest_copy_in(&row.account, &row.src_folder, &row.message_id),
        }
    }

    /// The local row a flag change is for: the one in the folder it was asked in, else the newest with its
    /// Message-ID, else the row it was asked on.
    fn flagged_row(tx: &dyn Tx, row: &Command) -> Result<Option<i64>, Fault> {
        if let Some(pk) = Self::row_in_folder(tx, row)? {
            return Ok(Some(pk));
        }
        let elsewhere = if row.message_id.is_empty() {
            Self::asked_on(tx, row)?
        } else {
            tx.message_by_msgid(&row.account, &row.message_id)?
        };
        Ok(elsewhere.map(|m| m.pk))
    }

    /// What the server now holds, on the local rows. A move takes the rows it marked pending_removal or, when there
    /// are none, its row in the source folder (`row_in_folder`): the first follows the message to the copy the server
    /// named (`copy`), so it is listed and searchable there at once, and the rest go, as all go when the server named
    /// none or the folder holds that copy already. A flag change sets the flags on its row. Running it again changes
    /// nothing.
    fn local_mirror(&self, tx: &dyn Tx, row: &Command, copy: Option<&(String, u32)>) -> Result<(), Fault> {
        if row.kind == "flag" {
            // A later mark on the message shows already, and lands after this one.
            let marked_since = tx.on_their_way_with(row)?.iter().any(|o| o.id > row.id && o.kind == "flag");
            if !marked_since && let Some(pk) = Self::flagged_row(tx, row)? {
                tx.set_local_flags(pk, &command::flags_of(row.param("flags")))?;
            }
            return Ok(());
        }
        let mut pks = tx.pending_removal_pks(row.id)?;
        if pks.is_empty() {
            pks.extend(Self::row_in_folder(tx, row)?);
        }
        if let Some((folder, uid)) = copy {
            Self::aim_marks_since(tx, row, folder, Some(*uid))?;
        }
        let now = self.now();
        let mut pks = pks.into_iter();
        if let Some((folder, uid)) = copy
            && let Some(pk) = pks.next()
            && !tx.relocate(pk, folder, i64::from(*uid))?
        {
            tx.delete_message(pk, now)?;
        }
        for pk in pks {
            tx.delete_message(pk, now)?;
        }
        Ok(())
    }

    /// The marks asked of the copy the move `row` took since it was asked, which are still to come, are of the copy at
    /// `uid` in `folder` now, or without one of the one its Message-ID finds there: each would else be set on the UID
    /// the message had before, where nothing is.
    fn aim_marks_since(tx: &dyn Tx, row: &Command, folder: &str, uid: Option<u32>) -> Result<(), Fault> {
        let epoch = tx.uidvalidity(&row.account, folder)?;
        for mark in tx.on_their_way_with(row)? {
            if mark.id > row.id && mark.kind == "flag" && mark.param("pk") == row.param("pk") {
                let mut params = mark.params;
                params["uid"] = json!(uid);
                params["epoch"] = json!(epoch);
                tx.aim(mark.id, folder, &params)?;
            }
        }
        Ok(())
    }

    /// The server holds the change: `applied`, what its answer left and the local rows, in one transaction, while
    /// the gate still keeps out a cancel.
    fn settle(&self, row: &Command, answer: &ServerAnswer) -> Result<(), Fault> {
        let at = self.now_iso();
        command_ports::write(&*self.store, |tx| {
            tx.mark_applied(row.id)?;
            let outcome = answer.unseen.then(|| json!({"unseen": true}));
            tx.record(row.id, answer.dest.as_deref(), outcome.as_ref())?;
            self.local_mirror(tx, row, answer.copy.as_ref())?;
            tx.finish(row.id, &at)
        })
    }

    /// One try, as a job on the account's gate, each answer waited for as long as `timeout` says. Each try asks for the
    /// gate on its own, so one asked later may have it sooner. What was asked of the same message before and is still
    /// on its way goes first then, on this turn: else an older mark would land over a newer one, or find its message
    /// moved. What the turn came to is written while it lasts (`conclude`, `conclude_worked`), since the job that has
    /// the gate next may be a try at a later change of the message, and goes by it.
    fn try_on_gate(&self, id: i64, timeout: Option<u64>) -> Result<Tried, TryFailed> {
        let on_their_way = command_ports::read(&*self.store, |tx| match tx.command(id)? {
            Some(row) => tx.on_their_way_with(&row),
            None => Ok(Vec::new()),
        })?;
        for before in on_their_way.iter().filter(|other| other.id < id) {
            match self.carry(before.id, timeout) {
                Ok(Tried::To(Outcome::Applied)) if before.state == "queued" => {
                    self.events.publish(MailboxEvent::Applied { id: before.id, account: before.account.clone() });
                }
                // What else it may come to is its own try's to say, which meets the same.
                Ok(Tried::To(_)) => {}
                Ok(Tried::Behind) => return Ok(Tried::Behind),
                Err(failed) if failed.is_silence() => return Ok(Tried::Behind),
                Err(failed) => return Err(failed),
            }
        }
        self.carry(id, timeout)
    }

    /// The change `id` carried to its server and settled, on the gate its caller holds. The row is read again here,
    /// since an Undo or a Discard may have deleted it while this waited, and another try carried it. A row with
    /// `applied` set has only its bookkeeping left. One whose last try the server said nothing to is left alone for
    /// `AFTER_SILENCE`: a copy still being made, asked for again, would be made twice.
    fn carry(&self, id: i64, timeout: Option<u64>) -> Result<Tried, TryFailed> {
        let Some(fresh) = command_ports::read(&*self.store, |tx| tx.command(id))? else {
            return Ok(Tried::To(Outcome::Cancelled));
        };
        if fresh.state == "done" {
            return Ok(Tried::To(Outcome::Applied));
        }
        let mut answer = ServerAnswer::default();
        if !fresh.applied {
            if fresh.silent_until > self.now() {
                return Ok(Tried::Behind);
            }
            let Some(account) = self.accounts.move_account(&fresh.account)? else {
                return Ok(Tried::To(Outcome::Removed));
            };
            // Begun once a session is open, before anything is sent: an Undo or a Discard of one that opened none asks
            // no server.
            let opened = || {
                if fresh.begun {
                    return Ok(());
                }
                command_ports::write(&*self.store, |tx| tx.set_begun(id)).map_err(ServerError::Failed)
            };
            let tried = self.server.apply(&fresh, &account, timeout, opened).map_err(TryFailed::from);
            if tried.as_ref().is_err_and(|failed| failed.is_silence()) {
                let until = self.now() + Self::AFTER_SILENCE;
                command_ports::write(&*self.store, |tx| tx.set_silent(id, until))?;
            }
            answer = tried?;
            if let Some(wont) = answer.wont {
                return Ok(Tried::To(wont));
            }
        }
        self.settle(&fresh, &answer)?;
        Ok(Tried::To(Outcome::Applied))
    }

    /// A try now, for the person waiting: what became of the command. It waits for the gate only FILE_WAIT, and for
    /// each answer only TRY_TIMEOUT, and a server that can't be reached leaves the command for the worker, which leaves
    /// one that said nothing alone for AFTER_SILENCE. A change that won't happen leaves nothing behind, since whoever
    /// is waiting hears of it now.
    pub fn submit(&self, accepted: &Accepted) -> Result<Outcome, Fault> {
        self.try_accepted(accepted, Told::Now, Duration::ZERO)
    }

    /// A try at a change whose asker was answered once it was accepted, as `submit` tries one, but behind what a
    /// person waits for on the gate (`Priority::AfterUser`), and only once it has left the gate `first` to any job
    /// that asks for it (`Gates::run_yielding`): a body read already waiting for the gate goes first, and so does one
    /// asked a moment after the answer, which would otherwise wait for this try's whole exchange with the server.
    /// `first` is `YIELD` for a request's first try and nothing for the rest, which come after it. No one hears what
    /// became of it from here, so a change that won't happen is the worker's kind of refusal: to error, for the tray,
    /// its message listed again (`give_back`), and `MailboxEvent::Restored` told, which the clients read. Its undo
    /// entry goes, as when someone waits: the Undo its asker was offered has nothing left to reverse. One with no
    /// folder to go to (`no_folder`) is told and then forgotten, as when someone waits, since no Retry would find one.
    pub fn submit_after_answer(&self, accepted: &Accepted, first: Duration) -> Result<Outcome, Fault> {
        self.try_accepted(accepted, Told::Later, first)
    }

    fn try_accepted(&self, accepted: &Accepted, told: Told, first: Duration) -> Result<Outcome, Fault> {
        let Some(row) = &accepted.claimed else { return Ok(Outcome::Queued) };
        let priority = match told {
            Told::Now => Priority::Interactive,
            Told::Later => Priority::AfterUser,
        };
        let wait = Wait::For(Self::FILE_WAIT);
        let ran = on_gate_yielding(&*self.gates, &row.account, priority, wait, first, || {
            let tried = caught(|| self.try_on_gate(row.id, Some(Self::TRY_TIMEOUT)));
            self.conclude(row, told, tried)
        });
        let outcome = match ran {
            Ok(came_to) => came_to?,
            Err(refused) => {
                command_ports::write(&*self.store, |tx| tx.put_back(row.id, 0))?;
                return match refused {
                    Refused::Busy => Ok(Outcome::Waiting),
                    Refused::Nested => Err(Fault::new("NestedGate")),
                };
            }
        };
        if told == Told::Later && outcome.wont_happen() {
            self.tell_refused(row, command::why_given_up(outcome));
        }
        Ok(outcome)
    }

    /// What a person's try at `row` came to, written on the gate: a change that didn't reach its server goes back to
    /// the queue, for the worker, and one that won't happen is given back.
    fn conclude(
        &self,
        row: &Command,
        told: Told,
        tried: Result<Result<Tried, TryFailed>, Fault>,
    ) -> Result<Outcome, Fault> {
        let left_to_the_worker = |due: i64| command_ports::write(&*self.store, |tx| tx.put_back(row.id, due));
        match tried {
            Ok(Ok(Tried::To(outcome))) => {
                if outcome.wont_happen() {
                    command_ports::write(&*self.store, |tx| {
                        // No Retry finds a folder the account hasn't, so that one leaves nothing in the tray either.
                        if told == Told::Now || outcome == Outcome::NoFolder {
                            return self.forget(tx, row);
                        }
                        // Its asker was offered an Undo, and is told now that it never happened: nothing to reverse.
                        Self::restore(tx, row, command::why_given_up(outcome))?;
                        Self::forget_undo(tx, row)
                    })?;
                }
                Ok(outcome)
            }
            Ok(Ok(Tried::Behind)) => {
                left_to_the_worker(0)?;
                Ok(Outcome::Waiting)
            }
            Ok(Err(failed @ TryFailed::Server(ServerError::Unreachable(_)))) => {
                left_to_the_worker(if failed.is_silence() { self.now() + Self::AFTER_SILENCE } else { 0 })?;
                Ok(Outcome::Queued)
            }
            // No answer to give, and a hidden message mustn't wait for a restart. A try that had settled its change
            // before it panicked is no longer running, and stays as it is.
            Ok(Err(failed)) => left_to_the_worker(0).and(Err(Fault::new(failed.class()))),
            Err(panic) => left_to_the_worker(0).and(Err(panic)),
        }
    }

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

    /// A move another of the same verb on its account found had nowhere to go (`Outcome::NoFolder`), and said so:
    /// forgotten as that one was, with no server asked and nothing more told.
    pub fn forgo(&self, accepted: &Accepted) -> Result<(), Fault> {
        let Some(row) = &accepted.claimed else { return Ok(()) };
        command_ports::write(&*self.store, |tx| self.forget(tx, row))
    }

    /// No one waits for a try at these any more, as a click on many gives up in the end: the worker has them.
    pub fn leave_to_worker(&self, accepted: &[&Accepted]) -> Result<(), Fault> {
        command_ports::write(&*self.store, |tx| {
            accepted.iter().filter_map(|one| one.claimed.as_ref()).try_for_each(|row| tx.put_back(row.id, 0))
        })
    }

    /// The move `row` won't happen, so there is nothing to reverse: the newest entry for it goes.
    fn forget_undo(tx: &dyn Tx, row: &Command) -> Result<(), Fault> {
        if row.kind == "flag" || row.message_id.is_empty() {
            return Ok(());
        }
        undo::forget(tx, |entry| command::reverses(entry, row))
    }

    /// The change someone is waiting on won't happen, and they hear so now: as if it was never asked.
    fn forget(&self, tx: &dyn Tx, row: &Command) -> Result<(), Fault> {
        Self::give_back(tx, row)?;
        Self::forget_undo(tx, row)?;
        tx.cancel_unapplied(row.id).map(|_| ())
    }

    /// The change `row` won't happen: a move's message is listed again, and a flag change's row gets back the
    /// flags it had when the change was asked for.
    pub(crate) fn give_back(tx: &dyn Tx, row: &Command) -> Result<(), Fault> {
        tx.restore_pending(row.id)?;
        if row.kind == "flag" {
            let was = command::flags_of(row.param("was"));
            if let (Some(pk), false) = (Self::flagged_row(tx, row)?, was.is_empty()) {
                tx.set_local_flags(pk, &was)?;
            }
        }
        Ok(())
    }

    /// The given-up change `row` is asked for again: as when it was accepted, a move's message leaves the lists and a
    /// flag change shows, its `was` now the flags it replaces this time.
    fn take_up(tx: &dyn Tx, row: &Command) -> Result<(), Fault> {
        if row.kind == "flag" {
            let Some(found) = Self::flagged_row(tx, row)? else { return Ok(()) };
            let Some(now) = tx.message(found)? else { return Ok(()) };
            let flags = command::flags_of(row.param("flags"));
            let named: Vec<(&str, bool)> = flags.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let mut params = row.params.clone();
            params["was"] = command::held_now(&now, &named);
            tx.set_params(row.id, &params)?;
            return tx.set_local_flags(now.pk, &flags);
        }
        match Self::row_in_folder(tx, row)? {
            Some(pk) => tx.mark_pending_removal(pk, row.id),
            None => Ok(()),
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
                    None => match Self::flagged_row(tx, &row)? {
                        Some(pk) => tx.message(pk)?.map_or(json!(""), |m| json!(m.subject)),
                        None => json!(""),
                    },
                };
                items.push(command::tray_item(&row, &subject));
            }
            let (waiting, stuck) = command::tray_counts(&tx.open_counts()?);
            Ok(json!({"items": items, "waiting": waiting, "stuck": stuck}))
        })
    }

    /// How many changes stand in each state, done ones too (`QUEUE.counts`): what `/api/debug/health` shows.
    pub fn counts(&self) -> Result<BTreeMap<String, i64>, Fault> {
        command_ports::read(&*self.store, |tx| tx.counts())
    }

    /// Ask again for a change given up on. False when it isn't one. A read-only process refuses it: it would wait for a
    /// run that writes.
    pub fn retry(&self, id: i64) -> Result<bool, Fault> {
        self.refuse_writes()?;
        command_ports::write(&*self.store, |tx| {
            let Some(row) = tx.command(id)? else { return Ok(false) };
            if !tx.requeue(id)? {
                return Ok(false);
            }
            Self::take_up(tx, &row)?;
            Ok(true)
        })
    }

    /// The account a try at the move `row` may have reached the server of: one begun, not applied and still waiting,
    /// whose message the server can find by its Message-ID. None for anything else, and for an account that is gone.
    /// One given up on (`error`) gave its message back as the server had it then, and it may have been filed again
    /// since: nothing of what the server holds now is its to put back.
    fn may_have_reached(&self, row: &Command) -> Result<Option<MoveAccount>, Fault> {
        let waiting = matches!(row.state.as_str(), "queued" | "running");
        if row.kind == "flag" || !row.begun || row.applied || !waiting || row.message_id.trim().is_empty() {
            return Ok(None);
        }
        self.accounts.move_account(&row.account)
    }

    /// Take back the change `id`, which hasn't applied: cancelled, and its message as the server has it again. A move
    /// a try may have reached the server with is put back there first (`ServerOps::put_back`), so its message is
    /// listed again only where it is: the rows it hid come back where it stayed, and go where it was moved back (its
    /// row is read again) or has left. `forget` takes its entry off the undo stack too, as a Discard does. None when
    /// it had applied or is gone; a server that can't be asked or won't put it back changes nothing here. A read-only
    /// process refuses one that would ask a server (`READ_ONLY`). The caller holds the account's gate, so a try at it
    /// is over or hasn't begun.
    pub fn withdraw(&self, id: i64, forget: bool) -> Result<Option<Withdrawn>, TryFailed> {
        let Some(row) = command_ports::read(&*self.store, |tx| tx.command(id))? else { return Ok(None) };
        if row.applied {
            return Ok(None);
        }
        let put_back = match self.may_have_reached(&row)? {
            Some(account) => {
                self.refuse_writes()?;
                Some(self.server.put_back(&row, &account)?)
            }
            None => None,
        };
        let now = self.now();
        let withdrawn = command_ports::write(&*self.store, |tx| {
            let hidden = tx.pending_removal_pks(id)?;
            if !tx.cancel_unapplied(id)? {
                return Ok(None);
            }
            match put_back {
                Some(there @ (PutBack::Returned | PutBack::Gone)) => {
                    for pk in hidden {
                        tx.delete_message(pk, now)?;
                    }
                    if there == PutBack::Returned {
                        // The server gave it a UID of its own.
                        Self::aim_marks_since(tx, &row, &row.src_folder, None)?;
                    }
                }
                Some(PutBack::Stayed) | None => Self::give_back(tx, &row)?,
            }
            if forget {
                Self::forget_undo(tx, &row)?;
            }
            Ok(Some(Withdrawn { row: row.clone(), put_back }))
        })?;
        // What was asked of its message since waits behind it no more.
        self.kick();
        Ok(withdrawn)
    }

    /// Drop a change that hasn't applied: its message is as the server has it again (`withdraw`), and there is
    /// nothing for Undo to reverse. The row, or None when it had applied or is gone. A server that can't be asked to
    /// put back a move that may have reached it is `Unreachable`, and one that won't a `Conflict`: the change still
    /// waits, as it was.
    pub fn discard(&self, id: i64) -> Result<Option<Withdrawn>, Failure> {
        match self.withdraw(id, true) {
            Ok(withdrawn) => Ok(withdrawn),
            Err(TryFailed::Store(fault)) => Err(fault.into()),
            Err(TryFailed::Server(ServerError::Refused(_))) => Err(Problem::new(Kind::Conflict, NOT_PUT_BACK).into()),
            Err(TryFailed::Server(_)) => Err(Problem::new(Kind::Unreachable, NOT_PUT_BACK).into()),
        }
    }

    /// A change that won't happen, and no one is waiting to hear: to error, for the tray, and the local row as the
    /// server has it.
    fn restore(tx: &dyn Tx, row: &Command, why: &str) -> Result<(), Fault> {
        tx.attempt_failed(row.id, true, row.attempts + 1, 0, why)?;
        Self::give_back(tx, row)
    }

    /// `restore`, told to the clients and the log.
    fn tell_refused(&self, row: &Command, why: &str) {
        self.events.publish(given_back(row, why));
        log::warning(
            TAG,
            "#%(id)s won't apply (%(why)s); its message is listed again",
            &[(Field::Id, &row.id.to_string()), (Field::Why, why)],
            None,
        );
    }

    // ── the worker ──

    /// One queued command, tried as the worker tries it.
    pub fn apply_one(&self, id: i64) -> Result<(), Fault> {
        let Some(row) = command_ports::write(&*self.store, |tx| tx.claim(id))? else {
            // Lost the claim: cancelled, or another worker has it.
            return Ok(());
        };
        let ran = on_gate(&*self.gates, &row.account, Priority::AfterUser, Wait::Ever, || {
            let tried = caught(|| self.try_on_gate(id, None));
            self.conclude_worked(&row, tried)
        });
        let came_to = match ran {
            Ok(came_to) => came_to?,
            Err(Refused::Busy) => self.attempt_failed(&row, "Busy")?,
            Err(Refused::Nested) => self.attempt_failed(&row, "NestedGate")?,
        };
        let id_text = id.to_string();
        match came_to {
            Worked::Applied => {
                self.events.publish(MailboxEvent::Applied { id, account: row.account.clone() });
                log::info(TAG, "applied #%(id)s %(what)s", &[(Field::Id, &id_text), (Field::What, &row.kind)]);
            }
            Worked::Refused(why) => self.tell_refused(&row, why),
            Worked::GaveUp(why) => {
                self.events.publish(given_back(&row, why));
                log::warning(
                    TAG,
                    "#%(id)s unreachable (%(why)s); giving up",
                    &[(Field::Id, &id_text), (Field::Why, why)],
                    None,
                );
            }
            Worked::Failed(why, delay) => log::warning(
                TAG,
                "#%(id)s unreachable (%(why)s); retry %(count)ss",
                &[(Field::Id, &id_text), (Field::Why, why), (Field::Count, &delay.to_string())],
                None,
            ),
            Worked::Nothing => {}
        }
        Ok(())
    }

    /// What the worker's try at `row` came to, written on the gate.
    fn conclude_worked(&self, row: &Command, tried: Result<Result<Tried, TryFailed>, Fault>) -> Result<Worked, Fault> {
        match tried {
            Ok(Ok(Tried::To(Outcome::Applied))) => Ok(Worked::Applied),
            Ok(Ok(Tried::To(outcome))) if outcome.wont_happen() => {
                let why = command::why_given_up(outcome);
                command_ports::write(&*self.store, |tx| Self::restore(tx, row, why))?;
                Ok(Worked::Refused(why))
            }
            Ok(Ok(Tried::To(_))) => Ok(Worked::Nothing),
            // No attempt at this one.
            Ok(Ok(Tried::Behind)) => {
                command_ports::write(&*self.store, |tx| tx.put_back(row.id, 0))?;
                Ok(Worked::Nothing)
            }
            Ok(Err(failed)) => self.attempt_failed(row, failed.class()),
            // A try that panicked once its change had settled left nothing to put right.
            Err(_) if !self.running(row.id)? => Ok(Worked::Nothing),
            Err(panic) => self.attempt_failed(row, panic.class),
        }
    }

    /// The worker's attempt at `row` failed, and why (a lost connection, a panic or anything else): another follows
    /// after its back-off, since a hidden message can't wait for a restart, or after the last its message is listed
    /// again.
    fn attempt_failed(&self, row: &Command, why: &'static str) -> Result<Worked, Fault> {
        let attempts = row.attempts + 1;
        let gives_up = attempts >= Self::MAX_ATTEMPTS;
        let delay = Self::backoff(attempts);
        let due = self.now() + delay;
        command_ports::write(&*self.store, |tx| {
            tx.attempt_failed(row.id, gives_up, attempts, due, why)?;
            if gives_up { Self::give_back(tx, row) } else { Ok(()) }
        })?;
        Ok(if gives_up { Worked::GaveUp(why) } else { Worked::Failed(why, delay) })
    }

    /// Whether a try still holds command `id`'s claim.
    fn running(&self, id: i64) -> Result<bool, Fault> {
        command_ports::read(&*self.store, |tx| Ok(tx.command(id)?.is_some_and(|now| now.state == "running")))
    }

    /// Each queued command that is due, each account's in its lane on a thread of its own, oldest first, so one whose
    /// server never answers holds up only its own account's; it returns once every lane has run. One that fails, or
    /// panics, is logged and never stops the rest. A read-only process queued none, and leaves what a full run queued
    /// for the next.
    pub fn drain(&self) -> Result<(), Fault> {
        if self.read_only {
            return Ok(());
        }
        let now = self.now();
        let lanes = command_ports::read(&*self.store, |tx| {
            let mut lanes: BTreeMap<String, Vec<i64>> = BTreeMap::new();
            for id in tx.due(now)? {
                if let Some(row) = tx.command(id)? {
                    lanes.entry(row.account).or_default().push(id);
                }
            }
            Ok(lanes)
        })?;
        std::thread::scope(|scope| {
            for ids in lanes.into_values() {
                scope.spawn(move || {
                    for id in ids {
                        // A try that panicked is put right in apply_one; this catches what panics around it.
                        if let Err(fault) = caught(|| self.apply_one(id)).and_then(|applied| applied) {
                            log::error(
                                TAG,
                                "apply_one #%(id)s errored",
                                &[(Field::Id, &id.to_string())],
                                Some(fault.class),
                            );
                        }
                    }
                });
            }
        });
        Ok(())
    }

    /// At boot: rows a crash left running go back to the queue.
    pub fn recover(&self) -> Result<(), Fault> {
        command_ports::write(&*self.store, |tx| tx.reset_running())
    }

    /// The account's server answers again, or a person asked to try it again: its changes waiting out a backoff go now,
    /// rather than when their waits run out, minutes on. Their attempts stand, so one that keeps failing still gives
    /// up. How many were waiting; a read-only process, which queued none, lets none go.
    pub fn release(&self, account: &str) -> Result<usize, Fault> {
        if self.read_only {
            return Ok(0);
        }
        let now = self.now();
        let released = command_ports::write(&*self.store, |tx| tx.release(account, now))?;
        if released > 0 {
            self.kick();
        }
        Ok(released)
    }

    /// Wake the worker now rather than at its next poll: something was queued for it.
    pub fn kick(&self) {
        self.kicked.kick();
    }

    /// Seconds from now until the next queued row comes due, at most POLL, and none if one has come due since the
    /// last drain began to look (`looked`): that drain may have missed it, and no kick is coming. A row due before
    /// it looked isn't waited for: a kick brings the drain that takes it, and a read-only process's poll.
    pub fn until_due(&self, looked: i64) -> i64 {
        let now = self.now();
        match command_ports::read(&*self.store, |tx| tx.next_due(looked)) {
            Ok(Some(due)) => (due - now).clamp(0, Self::POLL),
            Ok(None) => Self::POLL,
            Err(fault) => {
                // The poll still comes.
                log::warning(TAG, "next due", &[], Some(fault.class));
                Self::POLL
            }
        }
    }
}

/// What tells the clients that the change `row` was given back, and why, as the tray says it.
pub(crate) fn given_back(row: &Command, why: &str) -> MailboxEvent {
    MailboxEvent::Restored { id: row.id, account: row.account.clone(), kind: row.kind.clone(), why: why.to_owned() }
}

/// The change queue as its worker drains it (`workers::run_forever`).
impl Queue for MailCommands {
    fn tag(&self) -> &'static str {
        TAG
    }

    fn kicked(&self) -> Arc<Kick> {
        self.kicked.clone()
    }

    fn recover(&self) -> Result<(), Fault> {
        MailCommands::recover(self)
    }

    fn now(&self) -> i64 {
        MailCommands::now(self)
    }

    fn until_due(&self, looked: i64) -> i64 {
        MailCommands::until_due(self, looked)
    }

    fn drain(&self) -> Result<(), Fault> {
        MailCommands::drain(self)
    }
}

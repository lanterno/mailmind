//! A change taken back: a move by its Undo, and any that hasn't landed by the tray's Discard.

use std::slice;

use mm_kernel::errors::{Failure, Fault, Kind, Problem};

use super::{Hidden, MailCommands, TryFailed};
use crate::command::{Command, ServerAnswer};
use crate::command_ports::{self, MoveAccount, Tx};
use crate::server_ops::Back;
use crate::session::ServerError;
use crate::undo;

/// What a Discard answers when the server didn't say where a change that may have reached it left the message.
const NOT_PUT_BACK: &str = "the change may have reached the server, which couldn\u{2019}t put it back now";

/// A change taken back: its message is where it was, with the marks it had.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TakenBack {
    /// What is to be read again there, its message having come back to a place of its own, or no row of it being left.
    pub to_read: Option<ToRead>,
}

/// A message to be read again: its account, its folder and its Message-ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToRead {
    pub account: String,
    pub folder: String,
    pub message_id: String,
    /// The UID its row here followed it to: its text is kept with that, and only what its server says of it is read.
    /// None where no row did.
    pub row_at: Option<u32>,
}

impl ToRead {
    fn of(row: &Command, row_at: Option<u32>) -> ToRead {
        let Command { account, src_folder: folder, message_id, .. } = row.clone();
        ToRead { account, folder, message_id, row_at }
    }
}

/// What taking a move back came to: None where its message is in neither place, having left by no doing of ours.
pub type Taken = Result<Option<TakenBack>, TryFailed>;

impl TakenBack {
    /// Of the move `row`, whose message is where `back` says: whether a row here `followed` it there.
    pub(super) fn of(row: &Command, back: &Back, followed: bool) -> TakenBack {
        let row_at = back.to.as_ref().filter(|_| followed).map(|to| to.uid);
        TakenBack { to_read: (back.had_left || !followed).then(|| ToRead::of(row, row_at)) }
    }
}

impl MailCommands {
    /// Take back the move `id`, whether it has landed or not, an Undo's way. A command that is gone gave its message
    /// back as it went, which leaves nothing to do: it was given up on, or dropped, as the Undo waited for the gate.
    pub fn take_back(&self, id: i64) -> Taken {
        match command_ports::read(&*self.store, |tx| tx.command(id))? {
            Some(row) => self.back(row),
            None => Ok(Some(TakenBack::default())),
        }
    }

    /// Drop a change that hasn't landed, the tray's way: its message is as the server has it again, and there is
    /// nothing for Undo to reverse. None when it has landed or is gone. A server that can't be asked to put back a
    /// change that may have reached it is `Unreachable`, and one that won't a `Conflict`: the change still waits, as it
    /// was.
    pub fn discard(&self, id: i64) -> Result<Option<TakenBack>, Failure> {
        let row = command_ports::read(&*self.store, |tx| tx.command(id))?;
        let Some(row) = row.filter(|row| !row.applied) else { return Ok(None) };
        match self.back(row) {
            // Gone where no one here knows: over, as its next try would have found it.
            Ok(back) => Ok(Some(back.unwrap_or_default())),
            Err(TryFailed::Fault(fault)) => Err(fault.into()),
            Err(TryFailed::Server(ServerError::Refused(_))) => Err(Problem::new(Kind::Conflict, NOT_PUT_BACK).into()),
            Err(TryFailed::Server(_)) => Err(Problem::new(Kind::Unreachable, NOT_PUT_BACK).into()),
        }
    }

    /// Take back the change `row`. One that no try reached a server with asks none: it is cancelled, and its message
    /// listed again as it was. Any other is put back there first, so its message is listed only where it is. A server
    /// that can't be asked, won't, or may be at the change still changes nothing here. A read-only process refuses one
    /// that would ask a server (`READ_ONLY`). The caller holds the account's gate, so a try at it is over or hasn't
    /// begun.
    fn back(&self, row: Command) -> Taken {
        let account = match self.reached(&row)? {
            Some(account) => account,
            None if row.applied => return Ok(None),
            None => return Ok(self.cancel(vec![row])?.pop()),
        };
        self.refuse_writes()?;
        let silent = self.is_silent(&row);
        if row.is_mark() {
            // What it is at still would undo this.
            if silent {
                return Err(ServerError::STILL_AT_IT.into());
            }
            self.unless_silent(slice::from_ref(&row), self.server.unmark(&row, &account))?;
            return Ok(self.cancel(vec![row])?.pop());
        }
        let note = |name, landing| self.note(&row, name, landing);
        let asked = self.server.bring_back(&row, &account, silent, &note);
        let Some(back) = self.unless_silent(slice::from_ref(&row), asked)? else {
            if !row.applied {
                self.settle(&row, &ServerAnswer::default())?;
            }
            return Ok(None);
        };
        let (followed, undo_gone) = command_ports::write(&*self.store, |tx| self.came_back(tx, &row, &back))?;
        undo::tell_gone(&*self.events, undo_gone);
        self.kick();
        Ok(Some(TakenBack::of(&row, &back, followed)))
    }

    /// The account whose server the change `row` may have reached: a try at it had a session. None for one never begun,
    /// for one whose account is gone, and for one given up on, which gave its message back as the server had it then:
    /// it may have been filed again since, and nothing of what the server holds now is its to put back.
    fn reached(&self, row: &Command) -> Result<Option<MoveAccount>, Fault> {
        if row.may_be_held() { self.accounts.move_account(&row.account) } else { Ok(None) }
    }

    /// Each change of `rows` is as if it was never asked: its message is listed again, or has the marks it had. What
    /// came of each, in their order.
    pub(super) fn cancel(&self, rows: Vec<Command>) -> Result<Vec<TakenBack>, Fault> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let (cancelled, undo_gone) = command_ports::write(&*self.store, |tx| {
            let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
            let undo_gone = undo::forget_each(tx, &ids)?;
            let cancelled = rows.iter().map(|row| Self::cancelled(tx, row)).collect::<Result<Vec<_>, _>>()?;
            Ok((cancelled, undo_gone))
        })?;
        undo::tell_gone(&*self.events, undo_gone);
        Ok(cancelled)
    }

    fn cancelled(tx: &dyn Tx, row: &Command) -> Result<TakenBack, Fault> {
        // A newer mark may have taken its place meanwhile, or some of its flags.
        let Some(now) = tx.command(row.id)? else { return Ok(TakenBack::default()) };
        let listed = if now.state == "error" {
            // It was given back then, and its message may have been marked or filed again since.
            true
        } else if now.is_mark() {
            Self::show(tx, &now, &now.was())?;
            true
        } else {
            tx.restore_pending(now.id)? > 0
        };
        tx.cancel_unapplied(now.id)?;
        Ok(TakenBack { to_read: (!listed).then(|| ToRead::of(&now, None)) })
    }

    /// The message of the move `row` is where it was, and so are its rows here and what is still to come of it: whether
    /// a row of it stands there, and the undo group that has nothing left without it (`undo::forget`).
    pub(super) fn came_back(&self, tx: &dyn Tx, row: &Command, back: &Back) -> Result<(bool, Option<String>), Fault> {
        let Hidden { here: mut rows, elsewhere } = Hidden::by(tx, row)?;
        if back.had_left {
            rows.extend(elsewhere);
        } else {
            // It is under its other labels as it was.
            tx.restore_pending(row.id)?;
        }
        if let Some(from) = &back.from {
            rows.extend(Self::row_at(tx, row, from.at())?);
        }
        if let Some(to) = &back.to {
            Self::aim(tx, row, row.at(), to)?;
            if let Some(from) = &back.from {
                Self::aim(tx, row, from.at(), to)?;
            }
        }
        let followed = self.follow(tx, row, rows, back.to.as_ref())?;
        if row.applied {
            // What counts a person's week leaves it out from now on.
            tx.mark_reversed(row.id)?;
            return Ok((followed, None));
        }
        let undo_gone = undo::forget(tx, row.id)?;
        tx.cancel_unapplied(row.id)?;
        Ok((followed, undo_gone))
    }
}

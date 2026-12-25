//! A try at a change on its account's gate, and what it comes to: settled with its local rows, back in the queue for
//! the worker, or given back as its server has it.

use std::slice;
use std::time::Duration;

use mm_kernel::errors::{Fault, caught};
use mm_kernel::log::{self, Field};
use serde_json::json;

use super::{Hidden, MailCommands, TAG, TryFailed, given_back};
use crate::command::{self, Accepted, At, Command, Landing, Outcome, ServerAnswer, ServerCopy};
use crate::command_ports::{self, Tx};
use crate::gates::{Priority, Refused, Wait, on_gate_yielding};
use crate::session::ServerError;
use crate::undo;

/// Who hears what became of a try: the person waiting on the answer (`submit`), or no one, since they were answered
/// once the change was accepted (`submit_after_answer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    Now,
    Later,
}

impl MailCommands {
    /// A try now, for the person waiting: what became of the command. It waits for the gate only FILE_WAIT, and for
    /// each answer only TRY_TIMEOUT, and a server that can't be reached leaves the command for the worker. A change
    /// that won't happen leaves nothing behind, since whoever is waiting hears of it now.
    pub fn submit(&self, accepted: &Accepted) -> Result<Outcome, Fault> {
        self.try_accepted(accepted, Told::Now, Duration::ZERO)
    }

    /// A try at a change whose asker was answered once it was accepted, as `submit` tries one, but behind what a
    /// person waits for on the gate (`Priority::AfterUser`), and only once it has left the gate `first` to any job
    /// that asks for it (`Gates::run_yielding`): a body read already waiting for the gate goes first, and so does one
    /// asked a moment after the answer, which would otherwise wait for this try's whole exchange with the server.
    /// `first` is `YIELD` for a request's first try and nothing for the rest, which come after it. No one hears what
    /// became of it from here, so a change that won't happen goes to the tray as the worker's do (`restore`), and is
    /// told (`MailboxEvent::Restored`). One with no folder to go to (`no_folder`) is told and then forgotten, as when
    /// someone waits, since no Retry would find one.
    pub fn submit_after_answer(&self, accepted: &Accepted, first: Duration) -> Result<Outcome, Fault> {
        self.try_accepted(accepted, Told::Later, first)
    }

    fn try_accepted(&self, accepted: &Accepted, told: Told, first: Duration) -> Result<Outcome, Fault> {
        let Some(row) = &accepted.claimed else { return Ok(Outcome::Queued) };
        let tried = self.for_a_person(&row.account, &[row.id], told, first, || {
            self.conclude(row, told, self.try_now(row.id, Some(Self::TRY_TIMEOUT)))
        })?;
        Ok(tried.unwrap_or(Outcome::Queued))
    }

    /// `job`, a person's try at the changes `ids`, on `account`'s gate, behind what they wait for where they were
    /// answered already. None where the gate stayed held: the changes are back in the queue, for the worker.
    pub(super) fn for_a_person<T>(
        &self,
        account: &str,
        ids: &[i64],
        told: Told,
        first: Duration,
        job: impl FnOnce() -> Result<T, Fault>,
    ) -> Result<Option<T>, Fault> {
        let priority = match told {
            Told::Now => Priority::Interactive,
            Told::Later => Priority::AfterUser,
        };
        match on_gate_yielding(&*self.gates, account, priority, Wait::For(Self::FILE_WAIT), first, job) {
            Ok(came_to) => came_to.map(Some),
            Err(refused) => {
                self.put_back(ids, 0)?;
                match refused {
                    Refused::Busy => Ok(None),
                    Refused::Nested => Err(Fault::new("NestedGate")),
                }
            }
        }
    }

    /// The changes `ids`, claimed for a try, back in the queue, due at `due`, for the worker.
    fn put_back(&self, ids: &[i64], due: i64) -> Result<(), Fault> {
        command_ports::write(&*self.store, |tx| ids.iter().try_for_each(|id| tx.put_back(*id, due)))
    }

    /// The changes `ids`, whose try came to nothing, back in the queue: they reach their server another time, or the
    /// fault it met, with no answer to give. One settled before it panicked is no longer running, and stays as it is.
    pub(super) fn back_in_the_queue(&self, ids: &[i64], failed: TryFailed) -> Result<(), Fault> {
        self.put_back(ids, if failed.is_silence() { self.now() + Self::AFTER_SILENCE } else { 0 })?;
        match failed {
            TryFailed::Server(ServerError::Unreachable(_)) => Ok(()),
            // A hidden message mustn't wait for a restart.
            _ => Err(Fault::new(failed.class())),
        }
    }

    /// What a person's try at `row` came to, written on the gate: a change that didn't reach its server goes back to
    /// the queue, for the worker, and one that won't happen is given back.
    fn conclude(&self, row: &Command, told: Told, tried: Result<Outcome, TryFailed>) -> Result<Outcome, Fault> {
        match tried {
            Ok(outcome) if outcome.wont_happen() => {
                match told {
                    Told::Now => drop(command_ports::write(&*self.store, |tx| Self::forget(tx, row.id))?),
                    Told::Later => self.wont_happen(row, outcome)?,
                }
                Ok(outcome)
            }
            Ok(Outcome::Queued) => self.put_back(&[row.id], 0).map(|()| Outcome::Queued),
            Ok(outcome) => Ok(outcome),
            Err(failed) => self.back_in_the_queue(&[row.id], failed).map(|()| Outcome::Queued),
        }
    }

    /// The change `id` carried to its server and settled, on the gate its caller holds, each answer waited for as long
    /// as `timeout` says. The row is read again here, since an Undo or a Discard may have deleted it while this waited,
    /// or a newer mark taken its place. One that has to wait still is `Queued`, with nothing asked of its server.
    pub(super) fn try_now(&self, id: i64, timeout: Option<u64>) -> Result<Outcome, TryFailed> {
        let tried = || -> Result<Outcome, TryFailed> {
            let read = command_ports::read(&*self.store, |tx| {
                let row = tx.command(id)?;
                let waits = row.as_ref().map_or(Ok(false), |row| Self::waits_for_a_move(tx, row))?;
                Ok(row.map(|row| (row, waits)))
            })?;
            let Some((row, waits)) = read else { return Ok(Outcome::Cancelled) };
            if waits || self.is_silent(&row) {
                return Ok(Outcome::Queued);
            }
            let Some(account) = self.accounts.move_account(&row.account)? else { return Ok(Outcome::Removed) };
            let note = |name, landing| self.note(&row, name, landing);
            let begin = || Ok(self.begin(&[id])?.pop());
            let said = self.server.apply(&account, timeout, &begin, &note);
            let answer = self.unless_silent(slice::from_ref(&row), said)?;
            match answer.wont {
                Some(wont) => Ok(wont),
                None => Ok(self.settle(&row, &answer)?),
            }
        };
        caught(tried).unwrap_or_else(|panic| Err(panic.into()))
    }

    /// Whether the change `row` is a mark whose message is on its way out by a move that has begun: where it is isn't
    /// known until that move's end is.
    fn waits_for_a_move(tx: &dyn Tx, row: &Command) -> Result<bool, Fault> {
        if !row.is_mark() {
            return Ok(false);
        }
        let open = tx.open_changes_of(&row.account, &row.message_id)?;
        let going = |other: &Command| !other.is_mark() && other.may_be_held();
        Ok(open.iter().any(|other| going(other) && other.at().may_be(row.at())))
    }

    /// Whether its server may be at the change still, having said nothing to the last try: a copy still being made,
    /// asked for again, would be made twice. Never for longer than a silence lasts, though the clock was set back
    /// since.
    pub(super) fn is_silent(&self, row: &Command) -> bool {
        (1..=Self::AFTER_SILENCE).contains(&(row.silent_until - self.now()))
    }

    /// What a server said to what it was asked for `rows`. Where it said nothing, that is written down, and each is
    /// left alone until it can't be at it any more: with the mark that took a mark's place meanwhile, which would else
    /// be done, and then undone by what the server is at.
    pub(super) fn unless_silent<T>(&self, rows: &[Command], said: Result<T, ServerError>) -> Result<T, TryFailed> {
        if said.as_ref().is_err_and(|error| *error == ServerError::SILENCE) {
            let until = self.now() + Self::AFTER_SILENCE;
            command_ports::write(&*self.store, |tx| {
                rows.iter().try_for_each(|row| tx.set_silent(row.id, until))?;
                for row in rows.iter().filter(|row| row.is_mark()) {
                    let since = tx.open_changes_of(&row.account, &row.message_id)?;
                    let newer = since.iter().filter(|mark| mark.is_mark() && mark.at().may_be(row.at()));
                    newer.into_iter().try_for_each(|mark| tx.set_silent(mark.id, until))?;
                }
                Ok(())
            })?;
        }
        Ok(said?)
    }

    /// The changes `ids` as a try of them begins, its session open: from now on their server may hold some of each
    /// (`begun`), so a newer mark that takes the place of one knows. One whose place was taken as the session opened,
    /// or that was dropped, leaves nothing to ask, and isn't among them.
    pub(super) fn begin(&self, ids: &[i64]) -> Result<Vec<Command>, ServerError> {
        let begun = command_ports::write(&*self.store, |tx| {
            let rows = ids.iter().filter_map(|id| tx.command(*id).transpose()).collect::<Result<Vec<_>, _>>()?;
            rows.iter().filter(|row| !row.begun).try_for_each(|row| tx.set_begun(row.id))?;
            Ok(rows)
        });
        begun.map_err(ServerError::Failed)
    }

    /// Where a copy a try at `row` is about to ask for is going to land, written down under `name` (`Notes`).
    pub(super) fn note(&self, row: &Command, name: &str, landing: Landing) -> Result<(), ServerError> {
        self.note_each([row], name, landing)
    }

    /// The same of each of `rows`, which land in one folder. Two copies of one message on their way at once can't be
    /// told apart by that, so the last to be noted is the one that counts.
    pub(super) fn note_each<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a Command>,
        name: &str,
        landing: Landing,
    ) -> Result<(), ServerError> {
        let written = command_ports::write(&*self.store, |tx| {
            for row in rows {
                tx.forget_landings(&row.account, &row.message_id, row.id)?;
                let mut params = row.params.clone();
                params[name] = landing.stored();
                tx.set_params(row.id, &params)?;
            }
            Ok(())
        });
        written.map_err(ServerError::Failed)
    }

    /// The server holds the change: `applied`, what its answer left and the local rows, in one transaction, while the
    /// gate still keeps out a cancel.
    pub(super) fn settle(&self, row: &Command, answer: &ServerAnswer) -> Result<Outcome, Fault> {
        let at = self.now_iso();
        let settled = command_ports::write(&*self.store, |tx| self.settle_within(tx, row, answer, &at))?;
        // What was asked of its message since a try of it began waits no more.
        if settled == Outcome::Applied && !row.is_mark() && row.begun {
            self.kick();
        }
        Ok(settled)
    }

    /// The same in the caller's block, as of `at`.
    pub(super) fn settle_within(
        &self,
        tx: &dyn Tx,
        row: &Command,
        answer: &ServerAnswer,
        at: &str,
    ) -> Result<Outcome, Fault> {
        // A newer change may have taken this one's place while it was at the server, or some of a mark's flags. A
        // move goes on from where this one left the message.
        let Some(row) = tx.command(row.id)? else {
            if !row.is_mark() {
                self.move_rows(tx, row, answer)?;
            }
            return Ok(Outcome::Cancelled);
        };
        tx.mark_applied(row.id)?;
        let mut left = json!({});
        for (name, done) in [("unseen", answer.unseen), ("unlabelled", answer.unlabelled)] {
            if done {
                left[name] = json!(true);
            }
        }
        if let Some(copy) = &answer.copy {
            left["copy"] = copy.stored();
        }
        tx.record(row.id, answer.dest.as_deref(), &left)?;
        if row.is_mark() {
            Self::show(tx, &row, &row.flags())?;
        } else {
            self.move_rows(tx, &row, answer)?;
        }
        tx.finish(row.id, at)?;
        Ok(Outcome::Applied)
    }

    /// The local rows of the move `row`, as its server has the message now: the rows it hid, or where there are none in
    /// the folder it was in its row there, follow it, and what is still to come of it goes with it. Where the server
    /// doesn't say where it is, they have nothing more to go on. Those under other labels go only as the move took it
    /// out of them: they are listed again where it had left by another's doing.
    fn move_rows(&self, tx: &dyn Tx, row: &Command, answer: &ServerAnswer) -> Result<(), Fault> {
        let Hidden { here: mut rows, elsewhere } = Hidden::by(tx, row)?;
        if rows.is_empty() {
            rows.extend(Self::row_in_folder(tx, row)?.map(|message| message.pk));
        }
        if let Some(copy) = &answer.copy {
            Self::aim(tx, row, row.at(), copy)?;
        }
        if answer.went && answer.copy.is_some() {
            rows.extend(elsewhere);
        } else {
            tx.restore_pending(row.id)?;
        }
        self.follow(tx, row, rows, answer.copy.as_ref()).map(drop)
    }

    /// The `rows` that stood for the message of the move `row` follow it to `copy`: the first is listed and searchable
    /// there at once, unless a change asked since is to take it on from there. The rest go, as another row holds that
    /// place then, and all go where the server didn't say where it is. Whether one followed.
    pub(super) fn follow(
        &self,
        tx: &dyn Tx,
        row: &Command,
        rows: Vec<i64>,
        copy: Option<&ServerCopy>,
    ) -> Result<bool, Fault> {
        let now = self.now();
        let mut followed = false;
        for pk in rows {
            match copy {
                Some(copy) if tx.relocate(pk, copy, row.id)? => followed = true,
                _ => tx.delete_message(pk, now)?,
            }
        }
        Ok(followed)
    }

    /// What is still to come of the copy of `row`'s message that was at `left` is of `copy` now: a mark, or a move
    /// asked as `row` was at the server, would else be asked where nothing is any more.
    pub(super) fn aim(tx: &dyn Tx, row: &Command, left: At<'_>, copy: &ServerCopy) -> Result<(), Fault> {
        let epoch = match copy.uidvalidity {
            Some(said) => Some(said),
            None => tx.uidvalidity(&row.account, &copy.folder)?,
        };
        for change in tx.open_changes_of(&row.account, &row.message_id)? {
            if change.id != row.id && change.state != "error" && change.at().may_be(left) {
                let mut params = change.params;
                params["uid"] = json!(copy.uid);
                params["epoch"] = json!(epoch);
                tx.aim(change.id, &copy.folder, &params)?;
            }
        }
        Ok(())
    }

    /// Flags of the mark `row`, on its message's row in the folder it was asked in.
    pub(super) fn show(tx: &dyn Tx, row: &Command, flags: &[(String, bool)]) -> Result<(), Fault> {
        match Self::row_in_folder(tx, row)? {
            Some(message) => tx.set_local_flags(message.pk, flags),
            None => Ok(()),
        }
    }

    // ── a change that won't happen ──

    /// The change `row` won't happen, as its try came to say, with no one waiting to hear: given up on, and kept in the
    /// tray for a Retry but where the account has no folder for it, which none finds.
    pub(super) fn wont_happen(&self, row: &Command, outcome: Outcome) -> Result<(), Fault> {
        self.give_up(row, command::why_given_up(outcome), outcome != Outcome::NoFolder)
    }

    /// The change `row` won't happen, and why, with no one waiting to hear: given back, `kept` in the tray for a Retry,
    /// and told to the clients and the log.
    pub(super) fn give_up(&self, row: &Command, why: &str, kept: bool) -> Result<(), Fault> {
        let undo_gone = command_ports::write(&*self.store, |tx| {
            if kept { Self::restore(tx, row.id, why) } else { Self::forget(tx, row.id) }
        })?;
        self.events.publish(given_back(row, why));
        undo::tell_gone(&*self.events, undo_gone);
        log::warning(
            TAG,
            "#%(id)s won't apply (%(why)s); its message is listed again",
            &[(Field::Id, &row.id.to_string()), (Field::Why, why)],
            None,
        );
        Ok(())
    }

    /// The moves `ids`, which another of the same verb on their account found had nowhere to go (`Outcome::NoFolder`),
    /// and said so: forgotten as that one was, with no server asked and nothing more said of them.
    pub fn forgo(&self, ids: &[i64]) -> Result<(), Fault> {
        if ids.is_empty() {
            return Ok(());
        }
        let undo_gone = command_ports::write(&*self.store, |tx| {
            for id in ids {
                tx.restore_pending(*id)?;
                tx.cancel_unapplied(*id)?;
            }
            undo::forget_each(tx, ids)
        })?;
        undo::tell_gone(&*self.events, undo_gone);
        Ok(())
    }

    /// The change `id` won't happen: its message is as the server has it, and it goes to error, for the tray, but for
    /// one nobody asked for, which no one is to look after. The undo group that has nothing left without it
    /// (`undo::forget`).
    pub(crate) fn restore(tx: &dyn Tx, id: i64, why: &str) -> Result<Option<String>, Fault> {
        let (row, undo_gone) = Self::give_back(tx, id)?;
        match row {
            Some(row) if row.is_by_itself() => drop(tx.cancel_unapplied(id)?),
            Some(row) => tx.attempt_failed(id, true, row.attempts + 1, 0, why)?,
            None => {}
        }
        Ok(undo_gone)
    }

    /// The change `id` won't happen, and is as if it was never asked. The undo group that has nothing left without it.
    fn forget(tx: &dyn Tx, id: i64) -> Result<Option<String>, Fault> {
        let (_, undo_gone) = Self::give_back(tx, id)?;
        tx.cancel_unapplied(id)?;
        Ok(undo_gone)
    }

    /// The change `id` won't happen: a move's message is listed again, with nothing for an Undo to reverse, and a
    /// mark's gets back the flags it had. Its row, as it is now, or None once it is gone, and the undo group that has
    /// nothing left without it.
    fn give_back(tx: &dyn Tx, id: i64) -> Result<(Option<Command>, Option<String>), Fault> {
        let row = tx.command(id)?;
        let undo_gone = match &row {
            Some(mark) if mark.is_mark() => {
                Self::show(tx, mark, &mark.was())?;
                None
            }
            _ => {
                tx.restore_pending(id)?;
                undo::forget(tx, id)?
            }
        };
        Ok((row, undo_gone))
    }
}

//! The change queue as its worker drains it (`workers::run_forever`): whenever kicked, when the next row comes due, and
//! at least every `POLL`. An account's server that answers again (`release`) lets go of the waits of its changes
//! backing off, so they go now rather than minutes on. A try that panics is an attempt that failed (`Panic`), as one
//! that lost its connection is: it backs off, and its message is listed again at the last.

use std::collections::BTreeMap;
use std::slice;
use std::sync::Arc;

use mm_kernel::errors::Fault;
use mm_kernel::log::{self, Field};

use super::{MailCommands, TAG, TryFailed};
use crate::command::{self, Command, Outcome};
use crate::command_ports;
use crate::gates::{Priority, Refused, Wait, on_gate};
use crate::sync_ports::MailboxEvent;
use crate::workers::{self, Kick, Lanes, Queue, Run};

impl MailCommands {
    /// One queued command, tried as the worker tries it. What became of it is told once it is written, with the gate
    /// still held.
    pub fn apply_one(&self, id: i64) -> Result<(), Fault> {
        let Some(row) = command_ports::write(&*self.store, |tx| tx.claim(id))? else {
            // Lost the claim: cancelled, or another worker has it.
            return Ok(());
        };
        let ran = on_gate(&*self.gates, &row.account, Priority::AfterUser, Wait::Ever, || {
            self.conclude_worked(&row, self.try_now(id, None))
        });
        match ran {
            Ok(done) => done,
            Err(Refused::Busy) => self.attempts_failed(slice::from_ref(&row), "Busy"),
            Err(Refused::Nested) => self.attempts_failed(slice::from_ref(&row), "NestedGate"),
        }
    }

    /// What the worker's try at `row` came to, written on the gate.
    fn conclude_worked(&self, row: &Command, tried: Result<Outcome, TryFailed>) -> Result<(), Fault> {
        match tried {
            Ok(Outcome::Applied) => {
                self.events.publish(MailboxEvent::Applied { ids: vec![row.id], account: row.account.clone() });
                let told = [(Field::Id, &*row.id.to_string()), (Field::What, &*row.kind)];
                log::info(TAG, "applied #%(id)s %(what)s", &told);
                Ok(())
            }
            Ok(outcome) if outcome.wont_happen() => self.wont_happen(row, outcome),
            // No attempt at it.
            Ok(Outcome::Queued) => command_ports::write(&*self.store, |tx| tx.put_back(row.id, 0)),
            // An Undo, a Discard or a newer mark got there first.
            Ok(_) => Ok(()),
            Err(failed) => self.attempts_failed(slice::from_ref(row), failed.class()),
        }
    }

    /// Seconds to wait after the `attempts`-th attempt failed.
    fn backoff(attempts: i64) -> i64 {
        let doubled = 2_i64.checked_pow(u32::try_from(attempts.max(1) - 1).unwrap_or(u32::MAX)).unwrap_or(i64::MAX);
        Self::BACKOFF_CAP.min(Self::BACKOFF_BASE.saturating_mul(doubled))
    }

    /// The worker's attempt at `rows` failed, and why (a lost connection, a panic or anything else): another at each
    /// follows after its back-off, since a hidden message can't wait for a restart, or after the last it is given up
    /// on.
    pub(super) fn attempts_failed(&self, rows: &[Command], why: &str) -> Result<(), Fault> {
        let (last, again): (Vec<&Command>, _) = rows.iter().partition(|row| row.attempts + 1 >= Self::MAX_ATTEMPTS);
        last.into_iter().try_for_each(|row| self.give_up(row, why, true))?;
        let Some(first) = again.first() else { return Ok(()) };
        let now = self.now();
        command_ports::write(&*self.store, |tx| {
            again.iter().try_for_each(|row| {
                let attempts = row.attempts + 1;
                tx.attempt_failed(row.id, false, attempts, now + Self::backoff(attempts), why)
            })
        })?;
        let id = (Field::Id, &*first.id.to_string());
        if again.len() > 1 {
            let told = [id, (Field::Why, why), (Field::Count, &*(again.len() - 1).to_string())];
            log::warning(TAG, "#%(id)s and %(count)s with it unreachable (%(why)s)", &told, None);
        } else {
            let told = [id, (Field::Why, why), (Field::Count, &*Self::backoff(first.attempts + 1).to_string())];
            log::warning(TAG, "#%(id)s unreachable (%(why)s); retry %(count)ss", &told, None);
        }
        Ok(())
    }

    /// One pass over the changes that are due, every account's to its end (`workers::drain`).
    pub fn drain(&self) -> Result<(), Fault> {
        workers::drain(self)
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
}

impl Queue for MailCommands {
    fn tag(&self) -> &'static str {
        TAG
    }

    fn kicked(&self) -> Arc<Kick> {
        self.kicked.clone()
    }

    /// At boot: rows a crash left running go back to the queue. The server of one whose try had begun may be at it
    /// still, so it is left alone for as long as after a silence.
    fn recover(&self) -> Result<(), Fault> {
        let until = MailCommands::now(self) + Self::AFTER_SILENCE;
        command_ports::write(&*self.store, |tx| tx.reset_running(until))
    }

    fn now(&self) -> i64 {
        MailCommands::now(self)
    }

    /// Seconds from now until the next queued row comes due, at most POLL, and none if one has come due since the
    /// last look (`looked`): that look may have missed it, and no kick is coming. A row due before it looked isn't
    /// waited for: a kick brings the look that takes it, and a read-only process's poll.
    fn until_due(&self, looked: i64) -> i64 {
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

    /// Each queued command that is due, in its account's lane, the moves alike of it together (`command::runs`). A
    /// read-only process queued none, and leaves what a full run queued for the next.
    fn due(&self) -> Result<Lanes, Fault> {
        if self.read_only {
            return Ok(Lanes::default());
        }
        let now = self.now();
        let due = command_ports::read(&*self.store, |tx| tx.due(now, Self::AFTER_SILENCE))?;
        let mut lanes: BTreeMap<String, Vec<Command>> = BTreeMap::new();
        for row in due {
            lanes.entry(row.account.clone()).or_default().push(row);
        }
        Ok(lanes.into_iter().map(|(account, rows)| (account, command::runs(&rows))).collect())
    }

    fn take(&self, run: &[i64]) -> Result<Run, Fault> {
        match run {
            [id] => self.apply_one(*id).map(|()| Run::new()),
            run => self.apply_together(run),
        }
    }
}

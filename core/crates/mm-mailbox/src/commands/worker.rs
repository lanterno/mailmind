//! The change queue as its worker drains it (`workers::run_forever`): whenever kicked, when the next row comes due, and
//! at least every `POLL`. An account's server that answers again (`release`) lets go of the waits of its changes
//! backing off, so they go now rather than minutes on. A try that panics is an attempt that failed (`Panic`), as one
//! that lost its connection is: it backs off, and its message is listed again at the last.

use std::sync::Arc;

use mm_kernel::errors::Fault;
use mm_kernel::log::{self, Field};

use super::{MailCommands, TAG, TryFailed, given_back};
use crate::command::{self, Command, Outcome};
use crate::command_ports;
use crate::gates::{Priority, Refused, Wait, on_gate};
use crate::sync_ports::MailboxEvent;
use crate::workers::{self, Kick, Lanes, Queue};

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
    /// It waits still, or an Undo, a Discard or a newer mark got there first.
    Nothing,
}

impl MailCommands {
    /// One queued command, tried as the worker tries it.
    pub fn apply_one(&self, id: i64) -> Result<(), Fault> {
        let Some(row) = command_ports::write(&*self.store, |tx| tx.claim(id))? else {
            // Lost the claim: cancelled, or another worker has it.
            return Ok(());
        };
        let ran = on_gate(&*self.gates, &row.account, Priority::AfterUser, Wait::Ever, || {
            self.conclude_worked(&row, self.try_now(id, None))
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
    fn conclude_worked(&self, row: &Command, tried: Result<Outcome, TryFailed>) -> Result<Worked, Fault> {
        match tried {
            Ok(Outcome::Applied) => Ok(Worked::Applied),
            Ok(outcome) if outcome.wont_happen() => {
                let why = command::why_given_up(outcome);
                command_ports::write(&*self.store, |tx| Self::restore(tx, row.id, why))?;
                Ok(Worked::Refused(why))
            }
            // No attempt at it.
            Ok(Outcome::Queued) => {
                command_ports::write(&*self.store, |tx| tx.put_back(row.id, 0))?;
                Ok(Worked::Nothing)
            }
            Ok(_) => Ok(Worked::Nothing),
            Err(failed) => self.attempt_failed(row, failed.class()),
        }
    }

    /// Seconds to wait after the `attempts`-th attempt failed.
    fn backoff(attempts: i64) -> i64 {
        let doubled = 2_i64.checked_pow(u32::try_from(attempts.max(1) - 1).unwrap_or(u32::MAX)).unwrap_or(i64::MAX);
        Self::BACKOFF_CAP.min(Self::BACKOFF_BASE.saturating_mul(doubled))
    }

    /// The worker's attempt at `row` failed, and why (a lost connection, a panic or anything else): another follows
    /// after its back-off, since a hidden message can't wait for a restart, or after the last its message is listed
    /// again.
    fn attempt_failed(&self, row: &Command, why: &'static str) -> Result<Worked, Fault> {
        let attempts = row.attempts + 1;
        if attempts >= Self::MAX_ATTEMPTS {
            command_ports::write(&*self.store, |tx| Self::restore(tx, row.id, why))?;
            return Ok(Worked::GaveUp(why));
        }
        let delay = Self::backoff(attempts);
        let due = self.now() + delay;
        command_ports::write(&*self.store, |tx| tx.attempt_failed(row.id, false, attempts, due, why))?;
        Ok(Worked::Failed(why, delay))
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

    /// At boot: rows a crash left running go back to the queue.
    fn recover(&self) -> Result<(), Fault> {
        command_ports::write(&*self.store, |tx| tx.reset_running())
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

    /// Each queued command that is due, in its account's lane. A read-only process queued none, and leaves what a full
    /// run queued for the next.
    fn due(&self) -> Result<Lanes, Fault> {
        if self.read_only {
            return Ok(Lanes::default());
        }
        let now = self.now();
        let due = command_ports::read(&*self.store, |tx| tx.due(now, Self::AFTER_SILENCE))?;
        Ok(workers::lanes(due))
    }

    fn take(&self, id: i64) -> Result<(), Fault> {
        self.apply_one(id)
    }
}

//! Moves alike, tried and taken back together: one session and one MOVE for as many as `command::TOGETHER`, and one
//! transaction for what came of them, where one at a time each takes its own. What can't go so goes alone, after them,
//! at a turn of its own at the gate, by the path that asks first what became of it (`tries`, `taking_back`).

use std::collections::BTreeMap;
use std::time::Duration;

use mm_kernel::errors::{Fault, caught};
use mm_kernel::log::{self, Field};

use super::taking_back::Taken;
use super::{MailCommands, TAG, TakenBack, Told, TryFailed};
use crate::command::{Command, Outcome, RETURNING};
use crate::command_ports;
use crate::gates::{Priority, Refused, Wait, on_gate};
use crate::sync_ports::MailboxEvent;
use crate::workers::Run;

/// What moves tried together came to, each by its number. One that isn't here has to go alone.
pub type CameTo = BTreeMap<i64, Outcome>;

impl MailCommands {
    /// The moves alike `ids` (`command::runs`) carried to their server together and settled, as `try_now` does one.
    fn try_together(&self, ids: &[i64], timeout: Option<u64>) -> Result<CameTo, TryFailed> {
        let tried = || -> Result<CameTo, TryFailed> {
            let mut came_to = CameTo::new();
            let rows = command_ports::read(&*self.store, |tx| {
                let mut rows: Vec<Command> = Vec::with_capacity(ids.len());
                for id in ids {
                    let Some(row) = tx.command(*id)? else {
                        came_to.insert(*id, Outcome::Cancelled);
                        continue;
                    };
                    // Aimed at another folder since they were put together, as an Undo took its message there, its UID
                    // is another message's in theirs; and one begun since asks first what became of it.
                    let alike = row.alike();
                    if alike.is_some() && rows.first().is_none_or(|first| first.alike() == alike) {
                        rows.push(row);
                    }
                }
                Ok(rows)
            })?;
            let Some(first) = rows.first() else { return Ok(came_to) };
            let Some(account) = self.accounts.move_account(&first.account)? else { return Ok(came_to) };
            let begin = |ids: &[i64]| Ok(self.begin(ids)?.into_iter().map(|row| row.id).collect());
            let said = self.server.apply_together(&account, timeout, &rows, &begin);
            let answers = self.unless_silent(&rows, said)?;
            let at = self.now_iso();
            command_ports::write(&*self.store, |tx| {
                for (row, answer) in rows.iter().zip(&answers) {
                    let Some(answer) = answer else { continue };
                    let settled = || self.settle_within(tx, row, answer, &at);
                    came_to.insert(row.id, answer.wont.map_or_else(settled, Ok)?);
                }
                Ok(())
            })?;
            Ok(came_to)
        };
        caught(tried).unwrap_or_else(|panic| Err(panic.into()))
    }

    /// A try at the moves alike `run`, all claimed, as `submit` and `submit_after_answer` try one: what became of each.
    /// One that isn't said is claimed still, and is for its asker to try alone.
    pub fn submit_together(&self, run: &[&Command], told: Told, first: Duration) -> Result<CameTo, Fault> {
        let Some(account) = run.first().map(|row| &row.account) else { return Ok(CameTo::new()) };
        let ids: Vec<i64> = run.iter().map(|row| row.id).collect();
        let tried =
            self.for_a_person(account, &ids, told, first, || match self.try_together(&ids, Some(Self::TRY_TIMEOUT)) {
                Ok(came_to) => {
                    self.without_a_folder(run.iter().copied(), &came_to, told)?;
                    Ok(Some(came_to))
                }
                Err(failed) => self.back_in_the_queue(&ids, failed).map(|()| None),
            })?;
        Ok(tried.flatten().unwrap_or_else(|| ids.iter().map(|id| (*id, Outcome::Queued)).collect()))
    }

    /// The moves alike `run` tried as the worker tries one (`apply_one`): those that have to go alone, queued again.
    pub(super) fn apply_together(&self, run: &[i64]) -> Result<Run, Fault> {
        let rows = command_ports::write(&*self.store, |tx| {
            run.iter().filter_map(|id| tx.claim(*id).transpose()).collect::<Result<Vec<_>, _>>()
        })?;
        let Some(account) = rows.first().map(|row| &row.account) else { return Ok(Run::new()) };
        let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
        let ran =
            on_gate(&*self.gates, account, Priority::AfterUser, Wait::Ever, || match self.try_together(&ids, None) {
                Ok(came_to) => self.conclude_together(&rows, &came_to),
                Err(failed) => self.attempts_failed(&rows, failed.class()).map(|()| Run::new()),
            });
        let refused = |why| self.attempts_failed(&rows, why).map(|()| Run::new());
        match ran {
            Ok(alone) => alone,
            Err(Refused::Busy) => refused("Busy"),
            Err(Refused::Nested) => refused("NestedGate"),
        }
    }

    /// What the worker's try at `rows` came to, written on the gate and told once for them all: those that have to go
    /// alone, back in the queue.
    fn conclude_together(&self, rows: &[Command], came_to: &CameTo) -> Result<Run, Fault> {
        self.without_a_folder(rows, came_to, Told::Later)?;
        let applied: Vec<&Command> =
            rows.iter().filter(|row| came_to.get(&row.id) == Some(&Outcome::Applied)).collect();
        if let Some(first) = applied.first() {
            let ids = applied.iter().map(|row| row.id).collect();
            self.events.publish(MailboxEvent::Applied { ids, account: first.account.clone() });
            let told = [
                (Field::Count, &*applied.len().to_string()),
                (Field::What, &*first.kind),
                (Field::Id, &*first.id.to_string()),
            ];
            log::info(TAG, "applied %(count)s %(what)s together, from #%(id)s", &told);
        }
        let alone: Run = rows.iter().map(|row| row.id).filter(|id| !came_to.contains_key(id)).collect();
        if !alone.is_empty() {
            command_ports::write(&*self.store, |tx| alone.iter().try_for_each(|id| tx.put_back(*id, 0)))?;
        }
        Ok(alone)
    }

    /// Those of `rows` that found no folder to go to, given back: the first is told of, where no one waits to hear, and
    /// the rest are forgotten with nothing more said, as each would say the same.
    fn without_a_folder<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a Command>,
        came_to: &CameTo,
        told: Told,
    ) -> Result<(), Fault> {
        let nowhere: Vec<&Command> =
            rows.into_iter().filter(|row| came_to.get(&row.id) == Some(&Outcome::NoFolder)).collect();
        let (told_of, rest) = nowhere.split_at(usize::from(told == Told::Later).min(nowhere.len()));
        // The clients read their lists again as they hear of the first, so the rest are listed by then.
        self.forgo(&rest.iter().map(|row| row.id).collect::<Vec<_>>())?;
        told_of.iter().try_for_each(|first| self.wont_happen(first, Outcome::NoFolder))
    }

    /// Take back the moves `ids`, all of one account's, at one turn of its gate, which the caller holds: what became of
    /// each as `take_back` says it, in their order. None for one that has to go back alone, at a turn of its own.
    pub fn take_back_together(&self, ids: &[i64]) -> Result<Vec<Option<Taken>>, Fault> {
        let rows = command_ports::read(&*self.store, |tx| {
            ids.iter().map(|id| tx.command(*id)).collect::<Result<Vec<_>, _>>()
        })?;
        let mut taken: Vec<Option<Taken>> = vec![None; ids.len()];
        let mut never_asked: Vec<(usize, Command)> = Vec::new();
        // Those that landed, by where from, where to and their verb.
        let mut landed: BTreeMap<[String; 3], Vec<(usize, Command)>> = BTreeMap::new();
        for (at, row) in rows.into_iter().enumerate() {
            let Some(row) = row else {
                // Given up on, or dropped: its message came back as it went.
                taken[at] = Some(Ok(Some(TakenBack::default())));
                continue;
            };
            if !row.applied && !row.may_be_held() {
                never_asked.push((at, row));
            } else if let Some(copy) = row.landed()
                && row.applied
                && row.landing(RETURNING).is_none()
                && !self.is_silent(&row)
            {
                landed.entry([row.src_folder.clone(), copy.folder, row.kind.clone()]).or_default().push((at, row));
            }
        }
        let (ats, rows): (Vec<_>, Vec<_>) = never_asked.into_iter().unzip();
        for (at, back) in ats.into_iter().zip(self.cancel(rows)?) {
            taken[at] = Some(Ok(Some(back)));
        }
        for (ats, rows) in landed.into_values().map(|landed| landed.into_iter().unzip::<_, _, Vec<_>, Vec<_>>()) {
            for (at, back) in ats.into_iter().zip(self.returned(&rows)?) {
                taken[at] = back;
            }
        }
        Ok(taken)
    }

    /// The moves of `rows`, whose messages all landed in one folder, taken back from there, as `back` does one.
    fn returned(&self, rows: &[Command]) -> Result<Vec<Option<Taken>>, Fault> {
        let all = |of: Taken| Ok(vec![Some(of); rows.len()]);
        let Some(first) = rows.first() else { return Ok(Vec::new()) };
        let Some(account) = self.accounts.move_account(&first.account)? else { return all(Ok(None)) };
        if let Err(refused) = self.refuse_writes() {
            return all(Err(refused.into()));
        }
        let note =
            |ids: &[i64], landing| self.note_each(rows.iter().filter(|row| ids.contains(&row.id)), RETURNING, landing);
        let backs = match self.unless_silent(rows, self.server.bring_back_together(rows, &account, &note)) {
            Ok(backs) => backs,
            Err(failed) => return all(Err(failed)),
        };
        let taken = command_ports::write(&*self.store, |tx| {
            let came_back = |(row, back): (&Command, &Option<_>)| {
                let Some(back) = back else { return Ok(None) };
                let (followed, _) = self.came_back(tx, row, back)?;
                Ok(Some(Ok(Some(TakenBack::of(row, back, followed)))))
            };
            rows.iter().zip(&backs).map(came_back).collect::<Result<Vec<Option<Taken>>, Fault>>()
        })?;
        if taken.iter().any(Option::is_some) {
            self.kick();
        }
        Ok(taken)
    }
}

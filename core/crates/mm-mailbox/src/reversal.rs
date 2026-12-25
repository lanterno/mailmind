//! What reverses a move: the Mailbox's kinds of undo entry. A command's goes back by its command, whether it has landed
//! or not (`MailCommands::take_back`), and many at a turn (`take_back_together`). A sweep's ways back (`SWEEP_BACK`), which no command made, go together, an
//! account's on one session. A read-only process cancels one no server has heard of as ever, and refuses any other
//! (`READ_ONLY`) before a server is asked.

use std::slice;
use std::sync::Arc;

use mm_kernel::errors::Fault;
use serde_json::Value;

use crate::command::{MOVE_BACK, TOGETHER, reversed_by};
use crate::commands::{MailCommands, Taken, TakenBack, TryFailed};
use crate::read_back::ReadsBack;
use crate::session::ServerError;
use crate::undo::{NotReversed, Reverser, Went};

/// What a sweep's way back is: a message it moved from the INBOX to Trash, which no command moved.
const SWEEP_BACK: &str = "sweep_back";

#[derive(Debug)]
pub struct Reversals {
    commands: Arc<MailCommands>,
    reads_back: Arc<ReadsBack>,
}

fn text<'a>(entry: &'a Value, name: &str) -> &'a str {
    entry.get(name).and_then(Value::as_str).unwrap_or_default()
}

/// What its server said, or didn't, as Undo hears it.
fn not_reversed(error: ServerError) -> NotReversed {
    let fault = Fault::new(error.class());
    match error {
        // One still at what it was asked before is asked nothing more yet: the next would hear the same.
        ServerError::SILENCE | ServerError::STILL_AT_IT => NotReversed::Silence(fault),
        ServerError::Unreachable(_) => NotReversed::Unreached(fault),
        ServerError::Refused(_) | ServerError::Failed(_) => NotReversed::Fault(fault),
    }
}

/// What taking a move back came to, as Undo hears it, and what is to be read again of it.
fn went(taken: Taken) -> (Went, Option<TakenBack>) {
    match taken {
        Ok(Some(back)) => (Ok(true), Some(back)),
        // Where it is no one here knows, or its server wouldn't put it back.
        Ok(None) | Err(TryFailed::Server(ServerError::Refused(_))) => (Ok(false), None),
        Err(TryFailed::Server(error)) => (Err(not_reversed(error)), None),
        Err(TryFailed::Fault(fault)) => (Err(fault.into()), None),
    }
}

/// Whether an entry is a sweep's way back.
fn is_sweep(entry: &Value) -> bool {
    entry.get("kind").and_then(Value::as_str) == Some(SWEEP_BACK)
}

impl Reversals {
    pub fn new(commands: Arc<MailCommands>, reads_back: Arc<ReadsBack>) -> Reversals {
        Reversals { commands, reads_back }
    }

    /// The move a command made, taken back.
    fn move_back(&self, entry: &Value) -> Went {
        let Some(id) = reversed_by(entry) else { return Ok(false) };
        let (went, back) = went(self.commands.take_back(id));
        self.reads_back.taken_back(back);
        went
    }

    /// The moves that many commands of one account made, taken back at one turn of its gate.
    fn moves_back(&self, entries: &[Value]) -> Vec<Option<Went>> {
        let alone = || vec![None; entries.len()];
        let Some(ids) = entries.iter().map(reversed_by).collect::<Option<Vec<i64>>>() else { return alone() };
        let taken = match self.commands.take_back_together(&ids) {
            Ok(taken) => taken,
            Err(fault) => return vec![Some(Err(fault.into())); entries.len()],
        };
        let mut backs = Vec::new();
        let came_to = taken.into_iter().map(|taken| {
            let (went, back) = went(taken?);
            backs.extend(back);
            Some(went)
        });
        let came_to = came_to.collect();
        self.reads_back.taken_back(backs);
        came_to
    }

    /// A sweep's ways back, one account's, at once: on one session each message found in the Trash it went to by its
    /// Message-ID moves back to where it was, then one more session reads them all in. One still where it was, which
    /// the sweep never moved, is back.
    fn swept_back(&self, entries: &[Value]) -> Result<Vec<bool>, NotReversed> {
        self.commands.refuse_writes()?;
        // Where each went from and to: (its account, its Trash, where it was).
        let places: Vec<(&str, &str, &str)> = entries
            .iter()
            .map(|e| match text(e, "src_folder") {
                "" => (text(e, "account"), text(e, "dest_folder"), "INBOX"),
                src => (text(e, "account"), text(e, "dest_folder"), src),
            })
            .collect();
        let mut went = vec![false; entries.len()];
        let mut asked: Vec<(&str, &str, &str)> = Vec::new();
        for (k, place) in places.iter().enumerate() {
            if asked.contains(place) || text(&entries[k], "message_id").is_empty() {
                continue;
            }
            asked.push(*place);
            let (account, trash, to) = *place;
            let at: Vec<usize> = (k..entries.len())
                .filter(|j| places[*j] == *place && !text(&entries[*j], "message_id").is_empty())
                .collect();
            let mids: Vec<String> = at.iter().map(|j| text(&entries[*j], "message_id").to_owned()).collect();
            let back = self.commands.server().move_back_many(account, trash, to, &mids).map_err(not_reversed)?;
            let mut read = Vec::new();
            for ((j, mid), back) in at.iter().zip(mids).zip(back) {
                went[*j] = back;
                if back {
                    read.push(mid);
                }
            }
            self.reads_back.read(account, to, &read);
        }
        Ok(went)
    }
}

impl Reverser for Reversals {
    fn reverses(&self, kind: &str) -> bool {
        // The day after an upgrade the stack may hold a Gmail archive under the name it had before.
        matches!(kind, MOVE_BACK | "gmail_archive" | SWEEP_BACK)
    }

    fn reverse(&self, entry: &Value) -> Went {
        if is_sweep(entry) { Ok(self.swept_back(slice::from_ref(entry))? == [true]) } else { self.move_back(entry) }
    }

    fn at_once(&self, kind: &str) -> usize {
        // A sweep is never of more than whoever waits for the gate can.
        if kind == SWEEP_BACK { usize::MAX } else { TOGETHER }
    }

    fn reverse_together(&self, entries: &[Value]) -> Vec<Option<Went>> {
        if !entries.iter().all(is_sweep) {
            return self.moves_back(entries);
        }
        match self.swept_back(entries) {
            Ok(went) => went.into_iter().map(|went| Some(Ok(went))).collect(),
            Err(why) => vec![Some(Err(why)); entries.len()],
        }
    }
}

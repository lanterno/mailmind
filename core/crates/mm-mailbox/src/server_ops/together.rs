//! Moves alike asked of their server together, and taken back so: one MOVE on one session for them all, where the
//! server offers it and says where each message lands (UIDPLUS), rather than a session and a dozen exchanges each.
//!
//! Only what is plain goes so: a message at the UID its change names, or where the server said its move left it.
//! Whatever is anything else (it has left, its folder is numbered afresh, an earlier try may have taken it, its server
//! refused the MOVE) goes alone, which asks what became of it first. So a MOVE the server did part of, or whose answer
//! was lost, is found out about a message at a time, as any other change's is.

use std::cell::Cell;
use std::collections::BTreeSet;

use super::{Back, READ_ONLY, SESSION_TIMEOUT, ServerOps, held, in_inbox, newest_of_each, place_of, undelete};
use crate::command::{Command, Landing, Outcome, ServerAnswer, ServerCopy};
use crate::command_ports::MoveAccount;
use crate::session::{MailServer, ServerError, let_be, offers_move};
use mm_kernel::parsed::truthy;

/// Of the moves a try is about to ask together, by their numbers, those still to be asked: from then on their server
/// may hold any of them. One dropped meanwhile isn't.
pub type BeginEach<'a> = &'a dyn Fn(&[i64]) -> Result<BTreeSet<i64>, ServerError>;

/// Writes down where the messages of these moves are going to land as they come back, before that is asked
/// (`RETURNING`), for the next way back to go by should the answer be lost.
pub type NoteEach<'a> = &'a dyn Fn(&[i64], Landing) -> Result<(), ServerError>;

/// A move that goes with the others, by its place among them, and the UID its message is at.
#[derive(Clone, Copy, Debug)]
struct Going {
    at: usize,
    uid: u32,
}

/// Those of `rows` whose message is at the UID `at` answers, in the order their folder has them, which is the order
/// they land in where they go.
fn going(rows: &[Command], at: impl Fn(&Command) -> Option<u32>) -> Vec<Going> {
    let mut going: Vec<Going> =
        rows.iter().enumerate().filter_map(|(place, row)| Some(Going { at: place, uid: at(row)? })).collect();
    going.sort_unstable_by_key(|one| one.uid);
    going
}

fn uids(going: &[Going]) -> Vec<u32> {
    going.iter().map(|one| one.uid).collect()
}

/// Whether the server moves many messages at once and says where each landed.
fn moves_many(s: &mut dyn MailServer) -> bool {
    let capabilities = s.capabilities();
    offers_move(&capabilities) && capabilities.iter().any(|c| c == "UIDPLUS")
}

/// A refusal of any step leaves all of them to go alone.
fn or_alone<T>(asked: Result<Vec<Option<T>>, ServerError>, many: usize) -> Result<Vec<Option<T>>, ServerError> {
    match asked {
        Err(ServerError::Refused(_)) => Ok(alone(many)),
        other => other,
    }
}

fn alone<T>(many: usize) -> Vec<Option<T>> {
    std::iter::repeat_with(|| None).take(many).collect()
}

/// `rows`, moves alike whose tries haven't begun, asked in the session `s`: what the server left of each, None for one
/// that has to go alone.
fn file(
    s: &mut dyn MailServer,
    rows: &[Command],
    account: &MoveAccount,
    begin: BeginEach<'_>,
) -> Result<Vec<Option<ServerAnswer>>, ServerError> {
    let mut answers = alone(rows.len());
    let Some(first) = rows.first().filter(|_| moves_many(s)) else { return Ok(answers) };
    let was_in = s.select(&first.src_folder, false)?;
    let mut going = going(rows, |row| row.at().uid_now(was_in.uidvalidity));
    let held = held(s, &uids(&going))?;
    going.retain(|one| held.contains_key(&one.uid));
    let place = place_of(s, first, account)?;
    if place.folder.is_none() && !place.drop_inbox_label {
        // Nor has any other of them.
        return Ok(vec![Some(ServerAnswer::wont(Outcome::NoFolder)); rows.len()]);
    }
    let from_the_inbox = first.src_folder == "INBOX";
    let Some(to) = (if place.drop_inbox_label { super::find_role(s, &["all"])? } else { place.folder.clone() })
        .filter(|to| *to != first.src_folder && (from_the_inbox || !place.drop_inbox_label))
    else {
        return Ok(answers);
    };
    // Asked of them under another label, they may be in the Inbox too, which they leave as well.
    let unlabelled =
        if place.drops_every_label && !from_the_inbox { in_inbox(s, &uids(&going))? } else { BTreeSet::new() };
    let still = begin(&going.iter().map(|one| rows[one.at].id).collect::<Vec<_>>())?;
    going.retain(|one| still.contains(&rows[one.at].id));
    if going.is_empty() {
        return Ok(answers);
    }
    // A server that has answered all this isn't hung, and many messages take it longer than one.
    s.set_timeout(SESSION_TIMEOUT);
    let copies: Vec<Option<ServerCopy>> = if place.drop_inbox_label {
        s.store_labels(&uids(&going), false, &["\\Inbox"])?;
        let mids: Vec<&str> = going.iter().map(|one| rows[one.at].message_id.trim()).collect();
        newest_of_each(s, &to, &mids)?
    } else {
        let landed = s.uid_move(&uids(&going), &to)?;
        going.retain(|one| landed.copy_of(one.uid, &to).is_some());
        going.iter().map(|one| landed.copy_of(one.uid, &to)).collect()
    };
    let mut flagged_deleted = Vec::new();
    for (one, copy) in going.into_iter().zip(copies) {
        let flags = &held[&one.uid];
        if flags.carry("\\Deleted", true) {
            flagged_deleted.extend(copy.as_ref().map(|copy| copy.uid));
        }
        answers[one.at] = Some(ServerAnswer {
            wont: None,
            dest: place.folder.clone(),
            unseen: place.marks_read && !rows[one.at].was_seen() && !flags.carry("\\Seen", false),
            unlabelled: unlabelled.contains(&one.uid),
            went: true,
            copy,
        });
    }
    undelete(s, &to, &flagged_deleted)?;
    Ok(answers)
}

/// The messages of `rows`, moves alike that all landed in one folder, moved back from there in the session `s`: where
/// each is now, None for one that has to go back alone. `asked` says that the MOVE was asked for.
fn returned(
    s: &mut dyn MailServer,
    rows: &[Command],
    account: &MoveAccount,
    note: NoteEach<'_>,
    asked: &Cell<bool>,
) -> Result<Vec<Option<Back>>, ServerError> {
    let mut backs = alone(rows.len());
    let Some((first, from)) = rows.first().and_then(|first| Some((first, first.landed()?.folder))) else {
        return Ok(backs);
    };
    let place = place_of(s, first, account)?;
    let src = first.src_folder.as_str();
    if from == src || !(place.drop_inbox_label || moves_many(s)) {
        return Ok(backs);
    }
    let landing = if place.drop_inbox_label { None } else { s.select(src, false)?.landing() };
    let there = s.select(&from, false)?;
    let mut going = going(rows, |row| row.landed().filter(|copy| copy.folder == from)?.at().uid_now(there.uidvalidity));
    let held = held(s, &uids(&going))?;
    going.retain(|one| held.get(&one.uid).is_some_and(|flags| !flags.carry("\\Deleted", false)));
    if place.drop_inbox_label {
        // One asked of it under another label left the Inbox only where that was said.
        going.retain(|one| src == "INBOX" || left_so(&rows[one.at], "unlabelled"));
    }
    if going.is_empty() {
        return Ok(backs);
    }
    if place.drop_inbox_label {
        s.store_labels(&uids(&going), true, &["\\Inbox"])?;
        for one in going {
            backs[one.at] = Some(Back { to: None, from: None, had_left: true });
        }
        return Ok(backs);
    }
    if let Some(landing) = landing {
        note(&going.iter().map(|one| rows[one.at].id).collect::<Vec<_>>(), landing)?;
    }
    asked.set(true);
    let landed = s.uid_move(&uids(&going), src)?;
    let (mut unseen, mut unlabelled) = (Vec::new(), Vec::new());
    for one in going {
        let row = &rows[one.at];
        let Some(to) = landed.copy_of(one.uid, src) else { continue };
        for (name, uids) in [("unseen", &mut unseen), ("unlabelled", &mut unlabelled)] {
            if left_so(row, name) {
                uids.push(to.uid);
            }
        }
        backs[one.at] = Some(Back { to: Some(to), from: row.landed(), had_left: true });
    }
    if !(unseen.is_empty() && unlabelled.is_empty()) {
        s.select(src, false)?;
        if !unseen.is_empty() {
            let_be(s.store_flags(&unseen, false, &["\\Seen"]))?;
        }
        if !unlabelled.is_empty() {
            s.store_labels(&unlabelled, true, &["\\Inbox"])?;
        }
    }
    Ok(backs)
}

/// Whether the move `row` left its message `so`, which taking it back puts right.
fn left_so(row: &Command, so: &str) -> bool {
    row.outcome.get(so).is_some_and(truthy)
}

impl ServerOps {
    /// One try at `rows`, moves alike whose tries haven't begun (`command::runs`), on `account`'s server, on its gate:
    /// what the server left of each, as `apply` says it, in their order. None for one that has to go alone. A
    /// connection that fails is an error, which any of those `begin` answered may have been done before.
    pub fn apply_together(
        &self,
        account: &MoveAccount,
        timeout: Option<u64>,
        rows: &[Command],
        begin: BeginEach<'_>,
    ) -> Result<Vec<Option<ServerAnswer>>, ServerError> {
        if self.read_only {
            return Err(READ_ONLY);
        }
        or_alone(self.on_server(&account.email, timeout, |s| file(s, rows, account, begin)), rows.len())
    }

    /// The moves alike of `rows`, all of them landed in one folder, taken back on `account`'s server, on its gate:
    /// where each message is now, as `bring_back` says it, in their order. None for one that has to go back alone, and
    /// for all of them where the connection dropped with the MOVE asked: each then finds out what became of it. A
    /// server that said nothing to it may be at it still, and is an error.
    pub fn bring_back_together(
        &self,
        rows: &[Command],
        account: &MoveAccount,
        note: NoteEach<'_>,
    ) -> Result<Vec<Option<Back>>, ServerError> {
        if self.read_only {
            return Err(READ_ONLY);
        }
        let asked = Cell::new(false);
        let back = self.on_server(&account.email, None, |s| returned(s, rows, account, note, &asked));
        match back {
            Err(error) if asked.get() && error.is_unreachable() && error != ServerError::SILENCE => {
                Ok(alone(rows.len()))
            }
            other => or_alone(other, rows.len()),
        }
    }
}

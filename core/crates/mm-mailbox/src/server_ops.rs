//! What a change to the mail asks of the server: one command's try (`apply`), and one taken back (`bring_back`,
//! `unmark`). Trash is a move to the account's Trash folder, so it can be taken back. A connection that fails is
//! `ServerError::Unreachable`; a server's NO or BAD means the message is where it was.
//!
//! A try acts on the copy its command names, by its UID while its folder keeps its UIDVALIDITY, and asks after no
//! other: a Message-ID may be on two mails, or twice in one folder, so it finds a message only where no UID can, and
//! nothing is ever removed by it alone. What an earlier try got done, its answer lost, shows on the server. A MOVE
//! leaves nothing at the UID it took, so a move asks what is there before it asks anything else. A COPY leaves its
//! original there too, so where it is going to land is written down before it is asked (`Notes`), and only a copy that
//! came there since, and is what a COPY of the message would be, is taken for its own. Where that can't be told, the
//! message is copied again, and nothing removed: twice there, rather than nowhere.
//!
//! Each opens a session of its own and logs out after, or hangs up with no LOGOUT once the connection failed: a
//! server that didn't answer the last command won't answer that one, and waiting to hear so is a second timeout.

mod together;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::command::{Command, LANDING, Landing, Outcome, RETURNING, ServerAnswer, ServerCopy};
use crate::command_ports::MoveAccount;
use crate::destination::{self, Destination};
use crate::session::{
    KEEPS_ITS_MAIL, MailServer, MailServers, Search, Selected, ServerError, find_role, find_trash, found_by_message_id,
    let_be, move_to, offers_move, remove, uid_now,
};
use crate::sync_plan::{COLUMNS, IMAP_NAMES};
use mm_kernel::parsed::truthy;

pub use together::{BeginEach, NoteEach};

/// Seconds each step waits for the server when no one waits on the answer.
const SESSION_TIMEOUT: u64 = 60;
/// A read-only process refuses a change before it is queued and drains no queue. A try that gets this far anyway is
/// refused before any connection, as unreachable, so what a full run queued waits for the next.
const READ_ONLY: ServerError = ServerError::Unreachable("ReadOnlyError");
/// UIDs to one MOVE of many messages back, so no command line grows too long.
const BACK_BATCH: usize = 200;

/// The change a try is to ask, as it is once its session is open: from then on its server may hold some of it. None
/// where there is nothing left to ask, a newer mark having taken its place meanwhile.
pub type Begin<'a> = &'a dyn Fn() -> Result<Option<Command>, ServerError>;

/// Writes down where a copy is going to land, before it is asked, for the next try to go by should the answer be lost:
/// as `LANDING` where the message goes, and as `RETURNING` in the folder it comes back to.
pub type Notes<'a> = &'a dyn Fn(&'static str, Landing) -> Result<(), ServerError>;

/// Where a move taken back left its message: in the folder it was in, again or still.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Back {
    /// Its copy there, None where the server didn't say which.
    pub to: Option<ServerCopy>,
    /// The copy that went from where the move had put it, None where none did, or none was known.
    pub from: Option<ServerCopy>,
    /// Whether it had left at all: its copy is a new one then.
    pub had_left: bool,
}

#[derive(Debug)]
pub struct ServerOps {
    servers: Arc<dyn MailServers>,
    read_only: bool,
}

/// What a server says when it refuses is as if it had said nothing; a lost connection still fails.
fn if_said<T>(asked: Result<T, ServerError>) -> Result<Option<T>, ServerError> {
    match asked {
        Ok(said) => Ok(Some(said)),
        Err(ServerError::Refused(_)) => Ok(None),
        Err(other) => Err(other),
    }
}

/// A message's flags as its server says them now, None where it won't.
#[derive(Clone, Debug)]
struct Flags(Option<Vec<String>>);

impl Flags {
    /// Whether it carries `flag`, in whatever case the server wrote it; `unsaid` where the server won't say.
    fn carry(&self, flag: &str, unsaid: bool) -> bool {
        self.0.as_ref().map_or(unsaid, |flags| flags.iter().any(|f| f.eq_ignore_ascii_case(flag)))
    }
}

/// The flags of what the selected folder holds at each of `uids`, none where it holds nothing there. A server that
/// won't say is taken to hold them all: what it is then asked of a UID nothing has does nothing.
fn held(s: &mut dyn MailServer, uids: &[u32]) -> Result<BTreeMap<u32, Flags>, ServerError> {
    if uids.is_empty() {
        return Ok(BTreeMap::new());
    }
    Ok(match if_said(s.flags(uids))? {
        Some(said) => said.into_iter().map(|(uid, flags)| (uid, Flags(Some(flags)))).collect(),
        None => uids.iter().map(|uid| (*uid, Flags(None))).collect(),
    })
}

/// The same of one.
fn held_at(s: &mut dyn MailServer, uid: u32) -> Result<Option<Flags>, ServerError> {
    Ok(held(s, &[uid])?.remove(&uid))
}

/// The newest copy in the selected folder with Message-ID `mid` that isn't flagged \Deleted, as one on its way out is.
/// None where the message has no Message-ID, or the server won't search.
fn found_live(s: &mut dyn MailServer, mid: &str) -> Result<Option<u32>, ServerError> {
    if mid.is_empty() {
        return Ok(None);
    }
    Ok(if_said(s.search(Search::UndeletedMessageId(mid)))?.and_then(|found| found.into_iter().max()))
}

/// The copies of the message with Message-ID `mid` that came to `folder`, selected here, from `landing` on, as the one
/// a COPY asked then left there did. One flagged \Deleted is on its way out, a way back cut short having begun to
/// remove it, and stands for no message.
fn came_since(
    s: &mut dyn MailServer,
    folder: &str,
    mid: &str,
    landing: Landing,
) -> Result<Vec<ServerCopy>, ServerError> {
    let there = if_said(s.select(folder, true))?.unwrap_or_default();
    if mid.is_empty() || there.uidvalidity != Some(landing.uidvalidity) {
        return Ok(Vec::new());
    }
    let found = if_said(s.search(Search::UndeletedMessageId(mid)))?.unwrap_or_default();
    Ok(found.into_iter().filter(|uid| *uid >= landing.next).map(|uid| there.copy(folder, uid)).collect())
}

/// When a message arrived and how long it is: a COPY keeps both, and another mail under its Message-ID (a list's copy
/// beside one's own) seldom has the two.
type Stamp = (i64, u32);

/// The stamp of each of `uids` in the selected folder, as far as the server says it.
fn stamps(s: &mut dyn MailServer, uids: &[u32]) -> Result<BTreeMap<u32, Stamp>, ServerError> {
    let arrived = if_said(s.arrivals(uids))?.unwrap_or_default();
    let openings = s.openings(uids, 1)?;
    Ok(arrived.into_iter().filter_map(|(uid, at)| Some((uid, (at, openings.get(&uid)?.size?)))).collect())
}

/// Of the copies that came to `folder`, selected here, from `landing` on (`came_since`), the one a COPY of the message
/// at `uid` of the folder selected until now left. Another client may have filed another mail under its Message-ID
/// there meanwhile, so None where that can't be told: where none has its stamp, or more than one does.
fn own_since(
    s: &mut dyn MailServer,
    uid: u32,
    folder: &str,
    mid: &str,
    landing: Landing,
) -> Result<Option<ServerCopy>, ServerError> {
    let Some(stamp) = stamps(s, &[uid])?.remove(&uid) else { return Ok(None) };
    let mut came = came_since(s, folder, mid, landing)?;
    if !came.is_empty() {
        let theirs = stamps(s, &came.iter().map(|copy| copy.uid).collect::<Vec<_>>())?;
        came.retain(|copy| theirs.get(&copy.uid) == Some(&stamp));
    }
    Ok(if came.len() == 1 { came.pop() } else { None })
}

/// Which of the messages at `uids` of the selected folder are in the Inbox too, by their labels (Gmail).
fn in_inbox(s: &mut dyn MailServer, uids: &[u32]) -> Result<BTreeSet<u32>, ServerError> {
    if uids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let said = if_said(s.headers(uids, &["MESSAGE-ID"], true))?.unwrap_or_default();
    let there = |labels: &Vec<String>| labels.iter().any(|label| label == "\\Inbox");
    Ok(said.into_iter().filter(|message| message.gmail_labels.as_ref().is_some_and(there)).map(|m| m.uid).collect())
}

/// Where the move `row` sends its message on `account`'s server, as a try finds it.
fn place_of(s: &mut dyn MailServer, row: &Command, account: &MoveAccount) -> Result<Destination, ServerError> {
    let (kind, from, provider) = (row.kind.as_str(), row.src_folder.as_str(), &account.provider);
    // Trash as the server lists it, where this move goes there and no folder is named yet, or may come from there.
    let goes_there = kind == "trash" && row.dest.as_deref().is_none_or(str::is_empty);
    let comes_from_there = kind == "archive" && provider.archive_is_label_removal && from != "INBOX";
    let trash =
        if goes_there || comes_from_there { find_trash(&mut *s, &account.trash)? } else { account.trash.clone() };
    destination::resolve(kind, from, row.dest.as_deref(), provider, Some(&trash), |roles| find_role(s, roles))
}

/// The \Deleted a server carried over from an original that had it (Dovecot keeps every flag through COPY and MOVE)
/// comes off its copy, so the folder's next expunge doesn't take that: off each of `uids` in `folder`.
fn undelete(s: &mut dyn MailServer, folder: &str, uids: &[u32]) -> Result<(), ServerError> {
    if uids.is_empty() {
        return Ok(());
    }
    let_be(s.select(folder, false).and_then(|_| s.store_flags(uids, false, &["\\Deleted"])))
}

/// Where the message with Message-ID `mid` is in the folder it went to, selected here, where the server didn't say as
/// it put it there: the newest copy, of those that came from `landing` on where that is known. None when it has no
/// Message-ID, or the server won't select the folder or search it.
fn copy_in(
    s: &mut dyn MailServer,
    folder: &str,
    mid: &str,
    landing: Option<Landing>,
) -> Result<Option<ServerCopy>, ServerError> {
    let Some(there) = if_said(s.select(folder, true))? else { return Ok(None) };
    let noted = landing.filter(|landing| there.uidvalidity == Some(landing.uidvalidity));
    let since = noted.map_or(0, |landing| landing.next);
    let newest = found_by_message_id(s, mid)?.filter(|uid| *uid >= since);
    Ok(newest.map(|uid| there.copy(folder, uid)))
}

/// Where each message is in `folder`, selected here, by its Message-ID: the newest copy, as `copy_in` finds one.
fn newest_of_each(s: &mut dyn MailServer, folder: &str, mids: &[&str]) -> Result<Vec<Option<ServerCopy>>, ServerError> {
    let Some(there) = if_said(s.select(folder, true))? else { return Ok(vec![None; mids.len()]) };
    let newest = |mid: &&str| Ok(found_by_message_id(s, mid)?.map(|uid| there.copy(folder, uid)));
    mids.iter().map(newest).collect()
}

/// The UID a change acts on in the folder it was asked in, just selected.
fn uid_of(s: &mut dyn MailServer, row: &Command, selected: &Selected) -> Result<Option<u32>, ServerError> {
    uid_now(s, selected, row.at(), &row.message_id)
}

/// These flags, each by its column, on the message at `uid` of the selected folder.
fn mark(s: &mut dyn MailServer, uid: u32, flags: &[(String, bool)]) -> Result<(), ServerError> {
    for (name, on) in flags {
        if let Some(i) = COLUMNS.iter().position(|c| c == name) {
            s.store_flags(&[uid], *on, &[IMAP_NAMES[i]])?;
        }
    }
    Ok(())
}

/// A message on its way to another folder: where it is, its Message-ID, and where an earlier COPY of it was going to
/// land, once one was asked.
struct Moving<'a> {
    from: &'a str,
    uid: u32,
    mid: &'a str,
    landing: Option<Landing>,
}

/// Move it from the folder selected to `to`, and where its copy is there: by MOVE where the server offers it, by COPY
/// where it doesn't or refuses it. A MOVE is asked again as if for the first time, as one that ran would have left
/// nothing here. Where a COPY is going to land is said (`copying`) before the first is asked, and once one has landed
/// only the original is left to remove.
fn move_over(
    s: &mut dyn MailServer,
    Moving { from, uid, mid, landing }: Moving<'_>,
    to: &str,
    copying: &dyn Fn(Landing) -> Result<(), ServerError>,
) -> Result<Option<ServerCopy>, ServerError> {
    if offers_move(&s.capabilities())
        && let Some(landed) = if_said(s.uid_move(&[uid], to))?
    {
        return landed.copy_of(uid, to).map_or_else(|| copy_in(s, to, mid, None), |copy| Ok(Some(copy)));
    }
    if !s.lets_go() {
        return Err(KEEPS_ITS_MAIL);
    }
    let (came, landing) = match landing {
        Some(landing) => (own_since(s, uid, to, mid, landing)?, Some(landing)),
        None => {
            // A folder it won't select takes no COPY either, and the COPY says so.
            let landing = if_said(s.select(to, true))?.and_then(|there| there.landing());
            landing.map_or(Ok(()), copying)?;
            (None, landing)
        }
    };
    s.select(from, false)?;
    let copy = match came {
        Some(copy) => Some(copy),
        None => s.copy(&[uid], to)?.copy_of(uid, to),
    };
    remove(s, &[uid])?;
    copy.map_or_else(|| copy_in(s, to, mid, landing), |copy| Ok(Some(copy)))
}

/// A try at the move `row`, with the folder its message was in selected (`was_in`). One that isn't there any more is
/// done: an earlier try took it, or it left by no doing of ours. Either way it says where the message is now.
fn file(
    s: &mut dyn MailServer,
    row: &Command,
    account: &MoveAccount,
    was_in: &Selected,
    note: Notes<'_>,
) -> Result<ServerAnswer, ServerError> {
    let (mid, landing) = (row.message_id.trim(), row.landing(LANDING));
    let here = match uid_of(s, row, was_in)? {
        Some(uid) => held_at(s, uid)?.map(|flags| (uid, flags)),
        None => None,
    };
    let place = place_of(s, row, account)?;
    // Gmail's archive goes nowhere: out of the Inbox, the message is in All Mail still, found as it is anywhere else.
    let folder = if place.drop_inbox_label { find_role(s, &["all"])? } else { place.folder.clone() };
    let now_in = |s: &mut dyn MailServer| match &folder {
        Some(folder) => copy_in(s, folder, mid, landing),
        None => Ok(None),
    };
    let Some((uid, flags)) = here else {
        let mut copy = now_in(s)?;
        if let Some(there) = &copy
            && held_at(s, there.uid)?.is_some_and(|flags| flags.carry("\\Deleted", false))
        {
            // An earlier try took it there with the \Deleted it had, by MOVE or by a COPY, which is noted first. Else
            // this is one on its way out, and says nothing of where the message went.
            if row.begun && (offers_move(&s.capabilities()) || landing.is_some()) {
                undelete(s, &there.folder, &[there.uid])?;
            } else {
                copy = None;
            }
        }
        let unseen = place.marks_read && !row.was_seen();
        return Ok(ServerAnswer { dest: place.folder, unseen, went: row.begun, copy, ..ServerAnswer::default() });
    };
    // Asked of it under another label, it may be in the Inbox too, which it leaves as well.
    let labelled = row.src_folder != "INBOX" && (place.drop_inbox_label || place.drops_every_label);
    let unlabelled = labelled && !in_inbox(s, &[uid])?.is_empty();
    let copy = if place.drop_inbox_label {
        s.store_labels(&[uid], false, &["\\Inbox"])?;
        if labelled { Some(was_in.copy(&row.src_folder, uid)) } else { now_in(s)? }
    } else if folder.as_ref() == Some(&row.src_folder) {
        // An Undo took it, as this was asked, where it was to go.
        Some(was_in.copy(&row.src_folder, uid))
    } else {
        let Some(to) = &folder else { return Ok(ServerAnswer::wont(Outcome::NoFolder)) };
        // Noted of the message at its UID, and saying nothing of one found by its Message-ID.
        let landing = landing.filter(|_| row.at().uid_now(was_in.uidvalidity).is_some());
        let moving = Moving { from: &row.src_folder, uid, mid, landing };
        move_over(s, moving, to, &|landing| note(LANDING, landing))?
    };
    if let Some(copy) = &copy
        && flags.carry("\\Deleted", true)
    {
        undelete(s, &copy.folder, &[copy.uid])?;
    }
    // Whether the server, which marks what it trashes read, did so just now: one marked read here that it hasn't heard
    // of yet was read all the same.
    let unseen = place.marks_read && !row.was_seen() && !flags.carry("\\Seen", false);
    Ok(ServerAnswer { wont: None, dest: place.folder, unseen, unlabelled, went: true, copy })
}

/// The copy a move left in `folder`, selected here: where the server said it landed, while it is there still and not on
/// its way out. None where the server said nothing, or it has left since.
fn landed_in(s: &mut dyn MailServer, row: &Command, folder: &str) -> Result<Option<ServerCopy>, ServerError> {
    let selected = s.select(folder, false)?;
    let known = |copy: &ServerCopy| copy.folder == folder && copy.at().uid_now(selected.uidvalidity).is_some();
    let Some(copy) = row.landed().filter(known) else { return Ok(None) };
    let live = held_at(s, copy.uid)?.is_some_and(|flags| !flags.carry("\\Deleted", false));
    Ok(live.then_some(copy))
}

/// The newest copy of the message with Message-ID `mid` in `folder`, selected here, that isn't on its way out.
fn newest_in(s: &mut dyn MailServer, folder: &str, mid: &str) -> Result<Option<ServerCopy>, ServerError> {
    let there = s.select(folder, false)?;
    Ok(found_live(s, mid)?.map(|uid| there.copy(folder, uid)))
}

/// The message of the move `row` in `folder`, where that sent it, selected here: as the server said it landed or, where
/// it said nothing, the newest under its Message-ID.
fn sent_to(s: &mut dyn MailServer, row: &Command, folder: &str) -> Result<Option<ServerCopy>, ServerError> {
    match landed_in(s, row, folder)? {
        Some(copy) => Ok(Some(copy)),
        None => newest_in(s, folder, row.message_id.trim()),
    }
}

/// The message of the move `row` in the folder it was in, selected here, where an earlier way back took it, its answer
/// lost: one that came there from `landing` on or, as Gmail gives a message the UID it had, at that one.
fn back_already(s: &mut dyn MailServer, row: &Command, landing: Landing) -> Result<Option<ServerCopy>, ServerError> {
    let src = row.src_folder.as_str();
    if let Some(copy) = came_since(s, src, row.message_id.trim(), landing)?.pop() {
        return Ok(Some(copy));
    }
    let there = s.select(src, true)?;
    let Some(uid) = row.at().uid_now(there.uidvalidity) else { return Ok(None) };
    let live = held_at(s, uid)?.is_some_and(|flags| !flags.carry("\\Deleted", true));
    Ok(live.then(|| there.copy(src, uid)))
}

/// The move `row` taken back from `folder`, where it sent its message: that goes back to the folder it was in, as that
/// stood just before (`was_in`). Where it is going to land is noted first, whichever way it goes: where the message
/// isn't in `folder` any more, that tells whether an earlier way back took it, its answer lost. While the server may be
/// at that one still (`silent`), it isn't asked for another.
fn returned(
    s: &mut dyn MailServer,
    row: &Command,
    folder: &str,
    was_in: &Selected,
    silent: bool,
    note: Notes<'_>,
) -> Result<Option<Back>, ServerError> {
    let (src, mid) = (row.src_folder.as_str(), row.message_id.trim());
    let earlier = row.landing(RETURNING);
    if let (None, Some(landing)) = (earlier, was_in.landing()) {
        note(RETURNING, landing)?;
    }
    let from = match landed_in(s, row, folder)? {
        Some(landed) => landed,
        None => {
            if let Some(landing) = earlier
                && let Some(to) = back_already(s, row, landing)?
            {
                return Ok(Some(Back { to: Some(to), from: row.landed(), had_left: true }));
            }
            let Some(newest) = newest_in(s, folder, mid)? else { return Ok(None) };
            newest
        }
    };
    if silent && earlier.is_some() {
        return Err(ServerError::STILL_AT_IT);
    }
    let moving = Moving { from: folder, uid: from.uid, mid, landing: earlier };
    let to = move_over(s, moving, src, &|_| Ok(()))?;
    Ok(Some(Back { to, from: Some(from), had_left: true }))
}

/// The move `row` taken back where its message never left the folder it was in, now selected: it is `here`. A COPY of
/// it may have landed all the same: the \Deleted that followed comes off the original, and the copy goes, told from any
/// other there by where it was going to land.
fn stays(s: &mut dyn MailServer, row: &Command, account: &MoveAccount, here: ServerCopy) -> Result<Back, ServerError> {
    s.store_flags(&[here.uid], false, &["\\Deleted"])?;
    let landing = row.landing(LANDING);
    let folder = if landing.is_some() { place_of(s, row, account)?.folder } else { None };
    let from = match (landing, folder) {
        (Some(landing), Some(folder)) => own_since(s, here.uid, &folder, row.message_id.trim(), landing)?,
        _ => None,
    };
    if let Some(copy) = &from {
        s.select(&copy.folder, false)?;
        remove(s, &[copy.uid])?;
    }
    Ok(Back { to: Some(here), from, had_left: false })
}

/// Gmail's archive taken back: \Inbox goes back on the message in All Mail, where it stays too, unless it was asked of
/// it under another label and took none off.
fn relabelled(s: &mut dyn MailServer, row: &Command) -> Result<Option<Back>, ServerError> {
    if row.src_folder != "INBOX" && !row.outcome.get("unlabelled").is_some_and(truthy) {
        return Ok(Some(Back { to: None, from: None, had_left: false }));
    }
    let Some(all) = find_role(s, &["all"])? else { return Ok(None) };
    let Some(copy) = sent_to(s, row, &all)? else { return Ok(None) };
    s.store_labels(&[copy.uid], true, &["\\Inbox"])?;
    Ok(Some(Back { to: None, from: None, had_left: true }))
}

impl ServerOps {
    pub fn new(servers: Arc<dyn MailServers>, read_only: bool) -> ServerOps {
        ServerOps { servers, read_only }
    }

    /// Open a session on `account`'s server, run `work`, and log out; `timeout` is seconds for each step.
    pub(crate) fn on_server<T>(
        &self,
        account: &str,
        timeout: Option<u64>,
        work: impl FnOnce(&mut dyn MailServer) -> Result<T, ServerError>,
    ) -> Result<T, ServerError> {
        let mut s = self.servers.open(account, timeout.unwrap_or(SESSION_TIMEOUT))?;
        let answer = work(&mut *s);
        match answer {
            Err(ServerError::Unreachable(_)) => s.shutdown(),
            _ => s.logout(),
        }
        answer
    }

    /// One try at a change on `account`'s server, on its gate: the change `begin` says, asked once the session is open.
    /// An earlier one may have got part of the way (`Command::begun`), so it asks the server before it repeats
    /// anything. `timeout` is how long each step waits, when someone is waiting on the try. A connection that fails is
    /// an error, which the caller queues or backs off on, and one that never came to `begin` reached no server.
    pub fn apply(
        &self,
        account: &MoveAccount,
        timeout: Option<u64>,
        begin: Begin<'_>,
        note: Notes<'_>,
    ) -> Result<ServerAnswer, ServerError> {
        if self.read_only {
            return Err(READ_ONLY);
        }
        let run = |s: &mut dyn MailServer| -> Result<ServerAnswer, ServerError> {
            let Some(row) = begin()? else { return Ok(ServerAnswer::wont(Outcome::Cancelled)) };
            let selected = s.select(&row.src_folder, false)?;
            if !row.is_mark() {
                return file(s, &row, account, &selected, note);
            }
            // One whose message has left marks nothing: done, and never retried.
            if let Some(uid) = uid_of(s, &row, &selected)? {
                mark(s, uid, &row.flags())?;
            }
            Ok(ServerAnswer::default())
        };
        match self.on_server(&account.email, timeout, run) {
            // NO or BAD: it didn't happen, and won't.
            Err(ServerError::Refused(_)) => Ok(ServerAnswer::wont(Outcome::Refused)),
            other => other,
        }
    }

    /// The move `row` taken back on `account`'s server, an Undo's or a Discard's, on its gate, whatever its tries came
    /// to: its message stays where it was, or goes back there, unread again where a server marked it read on its way to
    /// Trash (Proton). None where it is in neither place: it left by no doing of ours. A server's NO or BAD means it
    /// couldn't be put back, and a lost connection fails, as any step's does: the next way back finds what this one
    /// got done by where it was going to land (`RETURNING`).
    ///
    /// A server that said nothing to the last thing asked of the message may be at it still (`silent`), so only what it
    /// has done for certain counts: a message found where it was may leave yet, and one found nowhere isn't lost.
    /// Either is `STILL_AT_IT`.
    pub fn bring_back(
        &self,
        row: &Command,
        account: &MoveAccount,
        silent: bool,
        note: Notes<'_>,
    ) -> Result<Option<Back>, ServerError> {
        if self.read_only {
            return Err(READ_ONLY);
        }
        let src = row.src_folder.as_str();
        self.on_server(&account.email, None, |s| {
            let was_in = s.select(src, false)?;
            // Once it has landed the copy is the message, marks made since and all, though its original may lie here
            // flagged \Deleted still.
            let here = if row.applied { None } else { uid_of(s, row, &was_in)? };
            if let Some(uid) = here
                && held_at(s, uid)?.is_some()
            {
                if silent {
                    return Err(ServerError::STILL_AT_IT);
                }
                return stays(s, row, account, was_in.copy(src, uid)).map(Some);
            }
            let place = place_of(s, row, account)?;
            if place.drop_inbox_label {
                return relabelled(s, row);
            }
            let Some(folder) = place.folder else { return Ok(None) };
            if folder == src {
                // It was there already as it was filed, junk in Spam say. A COPY of it there is no second one on Gmail,
                // and the original's removal would be the end of it.
                let there = sent_to(s, row, &folder)?;
                return Ok(there.map(|to| Back { to: Some(to), from: None, had_left: false }));
            }
            let back = returned(s, row, &folder, &was_in, silent, note)?;
            if silent && back.is_none() {
                return Err(ServerError::STILL_AT_IT);
            }
            let unseen = if row.applied {
                row.outcome.get("unseen").is_some_and(truthy)
            } else {
                place.marks_read && !row.was_seen()
            };
            let unlabelled = row.outcome.get("unlabelled").is_some_and(truthy);
            if let (true, Some(Back { to: Some(to), .. })) = (unseen || unlabelled, &back) {
                s.select(src, false)?;
                if unseen {
                    let_be(s.store_flags(&[to.uid], false, &["\\Seen"]))?;
                }
                if unlabelled {
                    s.store_labels(&[to.uid], true, &["\\Inbox"])?;
                }
            }
            Ok(back)
        })
    }

    /// The mark `row` dropped, which a try may have reached the server with: the flags it replaced go back on its
    /// message there, where that is where it was.
    pub fn unmark(&self, row: &Command, account: &MoveAccount) -> Result<(), ServerError> {
        if self.read_only {
            return Err(READ_ONLY);
        }
        self.on_server(&account.email, None, |s| {
            let selected = s.select(&row.src_folder, false)?;
            match uid_of(s, row, &selected)? {
                Some(uid) => mark(s, uid, &row.was()),
                None => Ok(()),
            }
        })
    }

    /// Undo's way back for many messages of one account at once, a sweep's: on one session, each message found by its
    /// exact Message-ID in `search_folder` (Trash), two under one as two, moves to `dest_folder` (the INBOX),
    /// `BACK_BATCH` at a time and a refused batch one at a time, so one the server won't move holds back no other.
    /// Whether each is in `dest_folder` now: one not found in `search_folder` is when `dest_folder` holds one more
    /// under its Message-ID than came back to it, as a message a sweep the server stopped part way never moved does,
    /// and otherwise isn't, never a guess.
    pub fn move_back_many(
        &self,
        account: &str,
        search_folder: &str,
        dest_folder: &str,
        message_ids: &[String],
    ) -> Result<Vec<bool>, ServerError> {
        self.on_server(account, None, |s| {
            s.select(search_folder, false)?;
            let mut found: Vec<Option<u32>> = Vec::with_capacity(message_ids.len());
            for mid in message_ids {
                // The newest of those under it that isn't another's here already, nor on its way out.
                let there = if_said(s.search(Search::UndeletedMessageId(mid)))?.unwrap_or_default();
                found.push(there.into_iter().filter(|uid| !found.contains(&Some(*uid))).max());
            }
            let mut back = vec![false; message_ids.len()];
            let at: Vec<(usize, u32)> = found.iter().enumerate().filter_map(|(k, uid)| Some((k, (*uid)?))).collect();
            for chunk in at.chunks(BACK_BATCH) {
                let uids: Vec<u32> = chunk.iter().map(|(_, uid)| *uid).collect();
                match move_to(s, &uids, dest_folder) {
                    Ok(_) => chunk.iter().for_each(|(k, _)| back[*k] = true),
                    Err(ServerError::Refused(_)) => {
                        for (k, uid) in chunk {
                            match move_to(s, &[*uid], dest_folder) {
                                Ok(_) => back[*k] = true,
                                Err(ServerError::Refused(_)) => {}
                                Err(other) => return Err(other),
                            }
                        }
                    }
                    Err(other) => return Err(other),
                }
            }
            let missing: Vec<usize> = (0..message_ids.len()).filter(|k| found[*k].is_none()).collect();
            if !missing.is_empty() {
                s.select(dest_folder, true)?;
                for k in missing {
                    let there =
                        if_said(s.search(Search::UndeletedMessageId(&message_ids[k])))?.unwrap_or_default().len();
                    let back_already = message_ids.iter().zip(&back).filter(|(mid, b)| **b && **mid == message_ids[k]);
                    back[k] = there > back_already.count();
                }
            }
            Ok(back)
        })
    }
}

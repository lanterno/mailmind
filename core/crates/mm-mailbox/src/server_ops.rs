//! What a change to the mail asks of the server: one command's try (`apply`) and the reversals. Trash is a move to the
//! account's Trash folder, so it can be reversed. A connection that fails is `ServerError::Unreachable`; a server's NO
//! or BAD means the message didn't move.
//!
//! Each opens a session of its own and logs out after, or hangs up with no LOGOUT once the connection failed: a
//! server that didn't answer the last command won't answer that one, and waiting to hear so is a second timeout.

use std::sync::Arc;

use serde_json::Value;

use crate::command::{self, Command, Outcome, ServerAnswer};
use crate::command_ports::MoveAccount;
use crate::destination::{self, Destination, Way};
use crate::session::{
    Landed, MailServer, MailServers, Search, ServerError, by_message_id, find_role, find_trash, found_by_message_id,
    move_to,
};
use crate::sync_plan::{COLUMNS, IMAP_NAMES};

/// Seconds each step waits for the server when no one waits on the answer.
const SESSION_TIMEOUT: u64 = 60;
/// A read-only process refuses a change before it is queued and drains no queue. A try that gets this far anyway is
/// refused before any connection, as unreachable, so what a full run queued waits for the next.
const READ_ONLY: ServerError = ServerError::Unreachable("ReadOnlyError");
/// UIDs to one MOVE of many messages back, so no command line grows too long.
const BACK_BATCH: usize = 200;

#[derive(Debug)]
pub struct ServerOps {
    servers: Arc<dyn MailServers>,
    read_only: bool,
}

/// The flags the selected folder's message `uid` carries, as the server says now: None when it won't say, or names
/// no such message.
fn flags_on_server(s: &mut dyn MailServer, uid: u32) -> Result<Option<Vec<String>>, ServerError> {
    match s.flags(&[uid]) {
        Ok(mut flags) => Ok(flags.remove(&uid)),
        Err(ServerError::Refused(_)) => Ok(None),
        Err(other) => Err(other),
    }
}

/// Whether `flags` holds `flag`, in whatever case the server wrote it.
fn carries(flags: &[String], flag: &str) -> bool {
    flags.iter().any(|f| f.eq_ignore_ascii_case(flag))
}

/// Whether the server says, with UIDPLUS, where a COPY or MOVE puts each copy (COPYUID).
fn says_where_copies_land(capabilities: &[String]) -> bool {
    capabilities.iter().any(|c| c.eq_ignore_ascii_case("UIDPLUS"))
}

/// Where the move of a message flagged \Deleted put its copy, at `uid` in `folder`: the mark goes, as the server
/// carried it over (Dovecot keeps every flag through COPY and MOVE), so the folder's next expunge doesn't remove it. A
/// server that refuses leaves it be.
fn undelete_copy(s: &mut dyn MailServer, folder: &str, uid: u32) -> Result<(), ServerError> {
    let cleared = s.select(folder, false).and_then(|_| s.store_flags(&[uid], false, &["\\Deleted"]));
    match cleared {
        Err(ServerError::Refused(_)) | Ok(()) => Ok(()),
        Err(other) => Err(other),
    }
}

/// The newest copy in the selected folder with Message-ID `mid` that isn't flagged \Deleted.
fn live_copy(s: &mut dyn MailServer, mid: &str) -> Result<Option<u32>, ServerError> {
    Ok(s.search(Search::UndeletedMessageId(mid))?.into_iter().max())
}

/// The same, a refused search finding nothing; a lost connection still fails.
fn found_live(s: &mut dyn MailServer, mid: &str) -> Result<Option<u32>, ServerError> {
    match live_copy(s, mid) {
        Err(ServerError::Refused(_)) => Ok(None),
        other => other,
    }
}

/// Where the move `row` sends its message on `account`'s server, as a try finds it.
fn place_of(
    s: &mut dyn MailServer,
    row: &Command,
    account: &MoveAccount,
) -> Result<(Destination, String), ServerError> {
    let kind = row.kind.as_str();
    // Trash as the server lists it, where this move goes there and no folder is named yet.
    let trash = if kind == "trash" && row.dest.as_deref().is_none_or(str::is_empty) {
        find_trash(&mut *s, &account.trash)?
    } else {
        account.trash.clone()
    };
    let place = destination::resolve(kind, row.dest.as_deref(), &account.provider, Some(trash.as_str()), |roles| {
        find_role(&mut *s, roles)
    })?;
    Ok((place, trash))
}

/// Where a move that may have reached the server, its answer lost, left its message once `ServerOps::put_back` has
/// put it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PutBack {
    /// Where it was, at the UID it had: the try never moved it, only its copy landed (which stays, as nothing tells
    /// it from one put there on purpose), or the original's \Deleted was taken off again and the try's copy went.
    Stayed,
    /// It had moved, and is back where it was at a UID of its own: its row is read again.
    Returned,
    /// Neither where it was nor where the move sends it: it left by no doing of ours.
    Gone,
}

/// Whether `folder` already holds a message with Message-ID `mid`, with `back_to` selected again after. A queued
/// move asks before it moves: on a server without MOVE, a connection that dropped after the COPY landed left the
/// original behind, and moving it again would copy twice. A copy flagged \Deleted doesn't count.
fn already_in(s: &mut dyn MailServer, folder: &str, mid: &str, back_to: &str) -> Result<bool, ServerError> {
    if mid.is_empty() {
        return Ok(false);
    }
    let found = match s.select(folder, false) {
        Err(ServerError::Refused(_)) => Ok(false),
        Err(other) => Err(other),
        Ok(_) => match s.search(Search::UndeletedMessageId(mid)) {
            Ok(uids) => Ok(!uids.is_empty()),
            Err(ServerError::Refused(_)) => Ok(false),
            Err(other) => Err(other),
        },
    };
    s.select(back_to, false)?;
    found
}

/// The UID the message with Message-ID `mid` has in `folder`, where a move just put it: the newest copy there not
/// flagged \Deleted, as the folder's next sync would store it, and whether it is only one flagged so, as a plain server
/// carries the mark over from an original that had it. None when it has no Message-ID, or the server won't select the
/// folder or search it; a lost connection still fails, as any step of a try does.
fn landed_in(s: &mut dyn MailServer, folder: &str, mid: &str) -> Result<Option<(u32, bool)>, ServerError> {
    if mid.is_empty() {
        return Ok(None);
    }
    match s.select(folder, true) {
        Ok(_) => {}
        Err(ServerError::Refused(_)) => return Ok(None),
        Err(other) => return Err(other),
    }
    if let Some(live) = found_live(s, mid)? {
        return Ok(Some((live, false)));
    }
    Ok(found_by_message_id(s, mid)?.map(|marked| (marked, true)))
}

/// The folder that holds every message, where a server has one and says so.
fn all_mail(s: &mut dyn MailServer) -> Result<Option<String>, ServerError> {
    match find_role(s, &["all"]) {
        Err(ServerError::Refused(_)) => Ok(None),
        found => found,
    }
}

/// Where an earlier try, its answer lost, left the message with Message-ID `mid` that it moved to `place`: its copy is
/// asked after as one that lands now is, and is none of what the folder's next expunge takes.
fn moved_before(s: &mut dyn MailServer, place: &Destination, mid: &str) -> Result<Option<(String, u32)>, ServerError> {
    let folder = if place.drop_inbox_label { all_mail(s)? } else { place.folder.clone() };
    let Some(folder) = folder else { return Ok(None) };
    let Some((uid, marked)) = landed_in(s, &folder, mid)? else { return Ok(None) };
    if marked {
        undelete_copy(s, &folder, uid)?;
    }
    Ok(Some((folder, uid)))
}

/// Select `src` and name the UID a try acts on, or None when the message has left it. A later try asks the server by
/// Message-ID, and acts on the UID the command was accepted on while that UID still holds it: a folder may hold two
/// copies, as a move by COPY stopped half way leaves, and only that one is the copy whose row the command hides.
fn target(s: &mut dyn MailServer, src: &str, mid: &str, row: &Command) -> Result<Option<u32>, ServerError> {
    let selected = s.select(src, false)?;
    let number = |name: &str| row.param(name).and_then(Value::as_i64);
    let aim = command::of_try(number("uid"), number("epoch"), selected.uidvalidity, !row.begun, !mid.is_empty());
    if aim.by_message_id {
        match s.search(Search::MessageId(mid)) {
            Ok(found) => return Ok(aim.uid.filter(|uid| found.contains(uid)).or_else(|| found.into_iter().max())),
            // It won't search: only the UID can say.
            Err(ServerError::Refused(_)) => {}
            Err(other) => return Err(other),
        }
    }
    Ok(aim.uid)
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
        self.once_open(account, timeout, || Ok(()), work)
    }

    /// As `on_server`, with `opened` run once the session is open, before `work` sends anything: what never runs is a
    /// try that reached no server.
    fn once_open<T>(
        &self,
        account: &str,
        timeout: Option<u64>,
        opened: impl FnOnce() -> Result<(), ServerError>,
        work: impl FnOnce(&mut dyn MailServer) -> Result<T, ServerError>,
    ) -> Result<T, ServerError> {
        let mut s = self.servers.open(account, timeout.unwrap_or(SESSION_TIMEOUT))?;
        let answer = opened().and_then(|()| work(&mut *s));
        match answer {
            Err(ServerError::Unreachable(_)) => s.shutdown(),
            _ => s.logout(),
        }
        answer
    }

    /// One try at the command `row` on `account`'s server, on its gate. Unless this is the first try
    /// (`Command::begun`), an earlier one may have got part of the way, so it asks the server before it repeats
    /// anything: exactly once, however many tries it takes. `timeout` is how long each step waits, when someone is
    /// waiting on the try. A connection that fails is an error, which the caller queues or backs off on. `opened` runs
    /// once a session is open, before anything is asked of it: a try that never got that far never reached the server.
    pub fn apply(
        &self,
        row: &Command,
        account: &MoveAccount,
        timeout: Option<u64>,
        opened: impl FnOnce() -> Result<(), ServerError>,
    ) -> Result<ServerAnswer, ServerError> {
        if self.read_only {
            return Err(READ_ONLY);
        }
        let (kind, src, mid) = (row.kind.as_str(), row.src_folder.as_str(), row.message_id.trim());
        let run = |s: &mut dyn MailServer| -> Result<ServerAnswer, ServerError> {
            let Some(uid) = target(s, src, mid, row)? else {
                // Already gone: done, and never retried.
                if kind == "flag" || !row.begun {
                    return Ok(ServerAnswer::default());
                }
                let (place, _) = place_of(s, row, account)?;
                let copy = moved_before(s, &place, mid)?;
                return Ok(ServerAnswer { dest: place.folder, copy, ..ServerAnswer::default() });
            };
            if kind == "flag" {
                for (name, on) in command::flags_of(row.param("flags")) {
                    if let Some(i) = COLUMNS.iter().position(|c| *c == name) {
                        s.store_flags(&[uid], on, &[IMAP_NAMES[i]])?;
                    }
                }
                return Ok(ServerAnswer::default());
            }
            let (place, trash) = place_of(s, row, account)?;
            let trash = Some(trash.as_str());
            let way = destination::choose(kind, &place, &s.capabilities(), account.provider.marks_trash_read, trash);
            if way.way == Way::Labels {
                s.store_labels(&[uid], false, &["\\Inbox"])?;
                // It stays in All Mail, where it is found as it is anywhere else.
                let copy = match all_mail(s)? {
                    Some(all) => landed_in(s, &all, mid)?.map(|(uid, _)| (all, uid)),
                    None => None,
                };
                return Ok(ServerAnswer { copy, ..ServerAnswer::default() });
            }
            let Some(folder) = place.folder else {
                return Ok(ServerAnswer::wont(Outcome::NoFolder));
            };
            let seen = row.param("seen").is_none_or(command::truthy);
            // Its flags, asked once before it moves: whether \Seen is on, where a server marks what it trashes read
            // (`read_seen_first`), and whether \Deleted is, which a plain server carries over to the copy. Where the
            // server says where the copy lands (COPYUID), that is all the folder need be asked of it after.
            let copyuid = says_where_copies_land(&s.capabilities());
            let flags = if way.read_seen_first || copyuid { flags_on_server(s, uid)? } else { None };
            let unseen = way.read_seen_first && !flags.as_deref().map_or(seen, |f| carries(f, "\\Seen"));
            let mut moved = Landed::default();
            if row.begun && already_in(s, &folder, mid, src)? {
                // An earlier try's COPY landed, then its connection dropped: only the original is left to remove.
                s.store_flags(&[uid], true, &["\\Deleted"])?;
                s.expunge(&[uid])?;
            } else {
                moved = move_to(s, &[uid], &folder)?;
            }
            let landed = match (moved.of(uid), flags) {
                (Some(copy), Some(flags)) => Some((copy, carries(&flags, "\\Deleted"))),
                // The server didn't say: the folder is asked by Message-ID.
                _ => landed_in(s, &folder, mid)?,
            };
            if let Some((copy, true)) = landed {
                // The original was flagged \Deleted, and the server carried the mark over.
                undelete_copy(s, &folder, copy)?;
            }
            let copy = landed.map(|(uid, _)| (folder.clone(), uid));
            Ok(ServerAnswer { wont: None, dest: Some(folder), unseen, copy })
        };
        match self.once_open(&account.email, timeout, opened, run) {
            // NO or BAD: it didn't happen, and won't.
            Err(ServerError::Refused(_)) => Ok(ServerAnswer::wont(Outcome::Refused)),
            other => other,
        }
    }

    /// A move `row` whose try may have reached the server, its answer lost (`begun`, not `applied`), taken back there
    /// before its message is listed again: an Undo's or a Discard's, on the account's gate. Where the message is, it
    /// says: still where it was (a copy the try landed stays, unless the original was flagged \Deleted on the way,
    /// which comes off again as that copy goes), moved and so moved back, or neither. A NO or BAD means it couldn't
    /// be put back, and a lost connection fails, as any step does: the caller changes nothing here then.
    pub fn put_back(&self, row: &Command, account: &MoveAccount) -> Result<PutBack, ServerError> {
        if self.read_only {
            return Err(READ_ONLY);
        }
        let (src, mid) = (row.src_folder.as_str(), row.message_id.trim());
        let run = |s: &mut dyn MailServer| -> Result<PutBack, ServerError> {
            s.select(src, false)?;
            if live_copy(s, mid)?.is_some() {
                return Ok(PutBack::Stayed);
            }
            // Only a copy flagged \Deleted, or none.
            let original = by_message_id(s, mid)?;
            let (place, _) = place_of(s, row, account)?;
            if place.drop_inbox_label {
                // Gmail's archive took \Inbox off it in All Mail: it goes back on.
                let Some(all) = find_role(&mut *s, &["all"])? else { return Ok(PutBack::Gone) };
                s.select(&all, false)?;
                let Some(uid) = found_by_message_id(s, mid)? else { return Ok(PutBack::Gone) };
                s.store_labels(&[uid], true, &["\\Inbox"])?;
                return Ok(PutBack::Returned);
            }
            if let Some(original) = original {
                // The try's COPY landed and the original was flagged \Deleted, and no EXPUNGE came: the original
                // stays, and the copy goes.
                s.store_flags(&[original], false, &["\\Deleted"])?;
                if let Some(folder) = place.folder.filter(|f| f != src) {
                    s.select(&folder, false)?;
                    if let Some(copy) = live_copy(s, mid)? {
                        s.store_flags(&[copy], true, &["\\Deleted"])?;
                        match s.expunge(&[copy]) {
                            // Without UIDPLUS it stays flagged \Deleted, for the next expunge.
                            Err(ServerError::Refused(_)) | Ok(()) => {}
                            Err(other) => return Err(other),
                        }
                    }
                }
                return Ok(PutBack::Stayed);
            }
            let Some(folder) = place.folder else { return Ok(PutBack::Gone) };
            s.select(&folder, false)?;
            let Some(uid) = live_copy(s, mid)? else { return Ok(PutBack::Gone) };
            move_to(s, &[uid], src)?;
            Ok(PutBack::Returned)
        };
        self.on_server(&account.email, None, run)
    }

    /// Undo's way back: the message with this exact Message-ID in `search_folder` moves to `dest_folder`. The UID it
    /// had in `search_folder`, or None when it isn't found, never a guess, or the server refuses the move. A copy
    /// flagged \Deleted is on its way out, as a move by COPY whose EXPUNGE didn't come leaves its original, so none
    /// goes back. `unseen` takes \Seen off it there, as it was before a server that marks trashed mail read (Proton)
    /// set it.
    pub fn move_by_msgid(
        &self,
        account: &str,
        search_folder: &str,
        dest_folder: &str,
        message_id: &str,
        unseen: bool,
    ) -> Result<Option<u32>, ServerError> {
        self.on_server(account, None, |s| {
            s.select(search_folder, false)?;
            let Some(uid) = found_live(s, message_id)? else { return Ok(None) };
            let landed = match move_to(s, &[uid], dest_folder) {
                Err(ServerError::Refused(_)) => return Ok(None),
                other => other?,
            };
            if unseen {
                s.select(dest_folder, false)?;
                // The copy COPYUID named, else the newest by its Message-ID.
                let back = match landed.of(uid) {
                    Some(back) => Some(back),
                    None => found_by_message_id(s, message_id)?,
                };
                if let Some(back) = back {
                    match s.store_flags(&[back], false, &["\\Seen"]) {
                        Err(ServerError::Refused(_)) | Ok(()) => {}
                        Err(other) => return Err(other),
                    }
                }
            }
            Ok(Some(uid))
        })
    }

    /// Undo's way back for many messages of one account at once, a sweep's: on one session, each message found by its
    /// exact Message-ID in `search_folder` (Trash) moves to `dest_folder` (the INBOX), `BACK_BATCH` at a time and a
    /// refused batch one at a time, so one the server won't move holds back no other. Whether each is in
    /// `dest_folder` now: one not found in `search_folder` is when `dest_folder` holds it, as a message a sweep the
    /// server stopped part way never moved does, and otherwise isn't, never a guess.
    pub fn move_back_many(
        &self,
        account: &str,
        search_folder: &str,
        dest_folder: &str,
        message_ids: &[String],
    ) -> Result<Vec<bool>, ServerError> {
        self.on_server(account, None, |s| {
            s.select(search_folder, false)?;
            let mut found = Vec::with_capacity(message_ids.len());
            for mid in message_ids {
                found.push(found_by_message_id(s, mid)?);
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
                    back[k] = found_by_message_id(s, &message_ids[k])?.is_some();
                }
            }
            Ok(back)
        })
    }

    /// Gmail's archive reversed: `label` back on the message found by Message-ID in `search_folder` (All Mail).
    /// False when it isn't found or the server refuses the label.
    pub fn relabel_by_msgid(
        &self,
        account: &str,
        search_folder: &str,
        message_id: &str,
        label: &str,
    ) -> Result<bool, ServerError> {
        self.on_server(account, None, |s| {
            s.select(search_folder, false)?;
            let Some(uid) = found_by_message_id(s, message_id)? else { return Ok(false) };
            match s.store_labels(&[uid], true, &[label]) {
                Ok(()) => Ok(true),
                Err(ServerError::Refused(_)) => Ok(false),
                Err(other) => Err(other),
            }
        })
    }

    /// The folder playing the first of `roles` on an account's server (Gmail's All Mail, say).
    pub fn find_special(&self, account: &str, roles: &[&str]) -> Result<Option<String>, ServerError> {
        self.on_server(account, None, |s| find_role(s, roles))
    }
}

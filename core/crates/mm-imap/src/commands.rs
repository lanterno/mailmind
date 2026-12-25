//! The Mailbox's `MailServer` over a logged-in `Session`: the commands a sync, a filing and an undo send, and their
//! answers read by imap-proto.
//!
//! A folder name goes only through `mailbox_arg`, and any other value through `imap_quote`; one that can't be sent is
//! refused before it reaches the wire, as `BadMailbox` or `BadValue`. A server's NO or BAD is a refusal of the class
//! `error`. An expunge names its UIDs, never the whole folder.

use std::collections::BTreeMap;
use std::time::Duration;

use mm_kernel::when::civil;
use mm_mailbox::session::{
    HEAD_BATCH, HEADER_BATCH, Headers, Landed, MailServer, NO_SUCH_FOLDER, Opening, Search, Selected, ServerError,
};

use crate::codec::{Code, Fetched, Said};
use crate::list::mailbox_arg;
use crate::names::{gmail_labels, imap_quote};
use crate::session::{Answer, Error, Session};

/// The class of a server's NO or BAD to a command.
const REFUSED: &str = "error";

/// How many of a folder's newest messages are read for their own Message-ID where the server's search finds none.
const NEWEST: u32 = 100;
/// How many Message-IDs one search asks for, so no command line grows too long.
const MESSAGE_IDS: usize = 40;

fn uid_set(uids: &[u32]) -> String {
    uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

fn folder(name: &str) -> Result<String, ServerError> {
    mailbox_arg(name).ok_or(ServerError::Refused("BadMailbox"))
}

fn quoted(value: &str) -> Result<String, ServerError> {
    imap_quote(value).ok_or(ServerError::Refused("BadValue"))
}

/// A flag (`\Seen`) or a header field's name (`MESSAGE-ID`): an atom, which nothing quotes, so nothing but an atom's
/// characters may be in one.
fn atom(value: &str) -> Result<&str, ServerError> {
    let fits = |c: char| c.is_ascii_graphic() && !matches!(c, '(' | ')' | '{' | '"' | '%' | '*' | ']');
    if value.is_empty() || !value.chars().all(fits) {
        return Err(ServerError::Refused("BadValue"));
    }
    Ok(value)
}

fn flag_list(flags: &[&str]) -> Result<String, ServerError> {
    let flags: Result<Vec<&str>, ServerError> = flags.iter().map(|f| atom(f)).collect();
    Ok(format!("({})", flags?.join(" ")))
}

/// `SINCE`'s day, as `strftime("%d-%b-%Y")` writes it.
fn imap_day(days: i64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (year, month, day) = civil(days);
    format!("{day:02}-{}-{year:04}", MONTHS[month as usize - 1])
}

/// A message as APPEND sends it: each line ending a CRLF, whether it ended a CR, an LF or both.
fn crlf(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + raw.len() / 32);
    let mut i = 0;
    while i < raw.len() {
        match raw[i] {
            b'\r' => {
                out.extend_from_slice(b"\r\n");
                if raw.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            b'\n' => out.extend_from_slice(b"\r\n"),
            b => out.push(b),
        }
        i += 1;
    }
    out
}

impl Session {
    fn send(&mut self, command: &str) -> Result<Answer, ServerError> {
        Ok(self.connection.command(command.as_bytes())?.done(REFUSED)?)
    }

    fn fetched(&mut self, command: &str) -> Result<Vec<Fetched>, ServerError> {
        Ok(fetches(&self.send(command)?))
    }

    /// What a FETCH sent, and whether the server did all of it: one that can't send a message of several says NO
    /// once it has sent the rest (Gmail's "Some messages could not be FETCHed"). Only a lost connection fails it.
    fn fetched_in_part(&mut self, command: &str) -> Result<(Vec<Fetched>, bool), ServerError> {
        let answer = self.connection.command(command.as_bytes())?;
        Ok((fetches(&answer), answer.status == "OK"))
    }

    /// The UIDs a `UID SEARCH` of these criteria names, lowest first.
    fn searched(&mut self, criteria: &str) -> Result<Vec<u32>, ServerError> {
        let answer = self.send(&format!("UID SEARCH {criteria}"))?;
        let mut found: Vec<u32> = answer
            .said()
            .into_iter()
            .flat_map(|said| match said {
                Said::Search(uids) => uids,
                _ => Vec::new(),
            })
            .collect();
        found.sort_unstable();
        Ok(found)
    }

    /// The messages with this Message-ID. A server may answer from an index that leaves the header out (Stalwart's
    /// does as it comes) or that a message only just filed isn't in yet, so a search that finds none isn't believed
    /// alone: the folder's newest messages, where what was just sent, saved or moved is, are asked for theirs.
    fn with_message_id(&mut self, id: &str, undeleted: bool) -> Result<Vec<u32>, ServerError> {
        let found = self.searched(&format!("{}{}", only(undeleted), message_id_key(id)?))?;
        if !found.is_empty() || bare(id).is_empty() {
            return Ok(found);
        }
        Ok(self.newest_named(undeleted)?.remove(bare(id)).unwrap_or_default())
    }

    /// The folder's newest messages by the Message-ID each holds, bare, their UIDs lowest first.
    fn newest_named(&mut self, undeleted: bool) -> Result<BTreeMap<String, Vec<u32>>, ServerError> {
        if self.exists == 0 {
            return Ok(BTreeMap::new());
        }
        let first = self.exists.saturating_sub(NEWEST - 1).max(1);
        self.named(&format!("FETCH {first}:*"), undeleted)
    }

    /// The messages that `fetch` (a FETCH and its set) names, by the Message-ID each holds, bare, their UIDs lowest
    /// first. Whatever the server won't send of them is left out.
    fn named(&mut self, fetch: &str, undeleted: bool) -> Result<BTreeMap<String, Vec<u32>>, ServerError> {
        let (sent, _) = self.fetched_in_part(&format!("{fetch} (UID FLAGS BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])"))?;
        let mut named: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        for message in sent {
            let deleted = message.flags.iter().flatten().any(|flag| flag.eq_ignore_ascii_case("\\Deleted"));
            if let (Some(uid), Some(raw), false) = (message.uid, message.section, undeleted && deleted) {
                named.entry(own_message_id(&raw)).or_default().push(uid);
            }
        }
        named.values_mut().for_each(|uids| uids.sort_unstable());
        Ok(named)
    }

    /// The messages under each of `ids`, bare: one search for them all, and what each it finds is under.
    fn under_any(&mut self, ids: &[&str], undeleted: bool) -> Result<BTreeMap<String, Vec<u32>>, ServerError> {
        let keys = ids.iter().map(|id| message_id_key(id)).collect::<Result<Vec<_>, _>>()?;
        let found = self.searched(&format!("{}{}", only(undeleted), any_of(&keys)))?;
        if found.is_empty() {
            return Ok(BTreeMap::new());
        }
        self.named(&format!("UID FETCH {}", uid_set(&found)), undeleted)
    }

    /// The same, a search for each: nothing under one the server finds none for or won't search for.
    fn under_each(&mut self, ids: &[&str], undeleted: bool) -> Result<BTreeMap<String, Vec<u32>>, ServerError> {
        let mut under = BTreeMap::new();
        for id in ids {
            let uids = match self.with_message_id(id, undeleted) {
                Err(ServerError::Refused(_)) => Vec::new(),
                found => found?,
            };
            under.insert(bare(id).to_owned(), uids);
        }
        Ok(under)
    }
}

/// What a search leaves out: with `undeleted`, a copy flagged \Deleted.
fn only(undeleted: bool) -> &'static str {
    if undeleted { "UNDELETED " } else { "" }
}

fn message_id_key(id: &str) -> Result<String, ServerError> {
    Ok(format!("HEADER Message-ID {}", quoted(id)?))
}

/// What any of `keys` finds. IMAP's OR takes two, so they pair up, no deeper than a server follows.
fn any_of(keys: &[String]) -> String {
    match keys {
        [] => String::new(),
        [key] => key.clone(),
        keys => {
            let (some, rest) = keys.split_at(keys.len() / 2);
            format!("OR {} {}", any_of(some), any_of(rest))
        }
    }
}

/// A Message-ID without the space and the angle brackets round it.
fn bare(id: &str) -> &str {
    id.trim().trim_start_matches('<').trim_end_matches('>')
}

/// The Message-ID a fetched `HEADER.FIELDS (MESSAGE-ID)` holds, bare; empty where the message has none.
fn own_message_id(raw: &[u8]) -> String {
    // The value may stand on the line after the name, folded (RFC 5322 2.2.3).
    let unfolded = String::from_utf8_lossy(raw).replace("\r\n ", " ").replace("\r\n\t", " ");
    let value = unfolded.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim().eq_ignore_ascii_case("message-id").then_some(value)
    });
    bare(value.unwrap_or_default()).to_owned()
}

/// The messages an answer to a FETCH holds.
fn fetches(answer: &Answer) -> Vec<Fetched> {
    answer
        .said()
        .into_iter()
        .filter_map(|said| match said {
            Said::Fetch(fetched) => Some(fetched),
            _ => None,
        })
        .collect()
}

/// Where a COPY or MOVE put each message, as its COPYUID said: in its tagged OK for a COPY, in an untagged OK before
/// the expunges for a MOVE (RFC 6851). Nothing where the server said none.
fn landed(answer: &Answer) -> Landed {
    answer
        .said()
        .into_iter()
        .find_map(|said| match said {
            Said::Code(Code::CopyUid(uidvalidity, uids)) => Some(Landed { uidvalidity: Some(uidvalidity), uids }),
            _ => None,
        })
        .unwrap_or_default()
}

impl MailServer for Session {
    fn capabilities(&self) -> Vec<String> {
        self.connection.capabilities.clone()
    }

    fn select(&mut self, name: &str, readonly: bool) -> Result<Selected, ServerError> {
        let verb = if readonly { "EXAMINE" } else { "SELECT" };
        (self.exists, self.lets_go) = (0, !readonly);
        let answer = self.connection.command(format!("{verb} {}", folder(name)?).as_bytes())?;
        // A folder the server says doesn't exist is told apart from any other refusal: another client deleted it.
        if answer.status != "OK" && answer.coded("NONEXISTENT") {
            return Err(ServerError::Refused(NO_SUCH_FOLDER));
        }
        let answer = answer.done(REFUSED)?;
        let mut selected = Selected::default();
        for said in answer.said() {
            match said {
                Said::Exists(n) => selected.exists = n,
                Said::Code(Code::UidValidity(n)) => selected.uidvalidity = Some(n),
                Said::Code(Code::UidNext(n)) => selected.uidnext = Some(n),
                Said::Code(Code::HighestModSeq(n)) => selected.highest_modseq = Some(n),
                Said::Code(Code::ReadOnly) => self.lets_go = false,
                Said::Code(Code::PermanentFlags(flags)) => {
                    self.lets_go &= flags.iter().any(|flag| flag.eq_ignore_ascii_case("\\Deleted"));
                }
                _ => {}
            }
        }
        self.exists = selected.exists;
        Ok(selected)
    }

    fn lets_go(&self) -> bool {
        self.lets_go
    }

    fn search(&mut self, criteria: Search<'_>) -> Result<Vec<u32>, ServerError> {
        let criteria = match criteria {
            Search::All => "ALL".to_owned(),
            Search::Undeleted => "UNDELETED".to_owned(),
            Search::Above(uid) => format!("UID {}:*", u64::from(uid) + 1),
            Search::Below(uid) if uid <= 1 => return Ok(Vec::new()),
            Search::Below(uid) => format!("UID 1:{}", uid - 1),
            Search::UndeletedAbove(uid) => format!("UNDELETED UID {}:*", u64::from(uid) + 1),
            Search::UndeletedBelow(uid) if uid <= 1 => return Ok(Vec::new()),
            Search::UndeletedBelow(uid) => format!("UNDELETED UID 1:{}", uid - 1),
            Search::Uid(uid) => format!("UID {uid}"),
            Search::Since(days) => format!("SINCE {}", imap_day(days)),
            Search::MessageId(id) => return self.with_message_id(id, false),
            Search::UndeletedMessageId(id) => return self.with_message_id(id, true),
            Search::ChangedSince(modseq) => format!("MODSEQ {}", modseq.saturating_add(1)),
            Search::UndeletedFrom(text) => format!("UNDELETED FROM {}", quoted(text)?),
        };
        self.searched(&criteria)
    }

    /// As many at a search as `MESSAGE_IDS`, and what no search finds looked for among the folder's newest
    /// (`with_message_id`). A server that refuses to search for several is asked for each alone, as it is where no
    /// search can name one of them.
    fn under_message_ids(
        &mut self,
        message_ids: &[&str],
        undeleted: bool,
    ) -> Result<BTreeMap<String, Vec<u32>>, ServerError> {
        let mut named = BTreeMap::new();
        let mut ids: Vec<&str> = message_ids.iter().copied().filter(|id| !bare(id).is_empty()).collect();
        ids.sort_unstable();
        ids.dedup();
        for some in ids.chunks(MESSAGE_IDS) {
            let found = if some.len() > 1 { self.under_any(some, undeleted) } else { self.under_each(some, undeleted) };
            named.extend(match found {
                Err(ServerError::Refused(_)) => self.under_each(some, undeleted)?,
                found => found?,
            });
        }
        if ids.iter().any(|id| !named.contains_key(bare(id))) {
            for (id, uids) in self.newest_named(undeleted)? {
                named.entry(id).or_insert(uids);
            }
        }
        let under = ids.into_iter().filter_map(|id| Some((id.to_owned(), named.get(bare(id))?.clone())));
        Ok(under.filter(|(_, uids)| !uids.is_empty()).collect())
    }

    fn flags(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, Vec<String>>, ServerError> {
        if uids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let fetched = self.fetched(&format!("UID FETCH {} (FLAGS)", uid_set(uids)))?;
        Ok(fetched.into_iter().filter_map(|f| Some((f.uid?, f.flags?))).collect())
    }

    fn enable_condstore(&mut self) -> Result<bool, ServerError> {
        let offers = |name: &str| self.connection.capabilities.iter().any(|c| c == name);
        if !(offers("CONDSTORE") && offers("ENABLE")) {
            return Ok(false);
        }
        match self.connection.command(b"ENABLE CONDSTORE") {
            Ok(answer) => Ok(answer.status == "OK"),
            Err(Error::Unreachable(class)) => Err(ServerError::Unreachable(class)),
            Err(Error::Refused(_)) => Ok(false),
        }
    }

    fn headers(&mut self, uids: &[u32], fields: &[&str], gmail: bool) -> Result<Vec<Headers>, ServerError> {
        let fields: Result<Vec<&str>, ServerError> = fields.iter().map(|f| atom(f)).collect();
        let items = format!(
            "(UID FLAGS {}BODY.PEEK[HEADER.FIELDS ({})])",
            if gmail { "X-GM-THRID X-GM-LABELS " } else { "" },
            fields?.join(" ")
        );
        let mut out = Vec::with_capacity(uids.len());
        for batch in uids.chunks(HEADER_BATCH) {
            for fetched in self.fetched(&format!("UID FETCH {} {items}", uid_set(batch)))? {
                let (Some(uid), Some(raw)) = (fetched.uid, fetched.section) else { continue };
                out.push(Headers {
                    uid,
                    flags: fetched.flags.unwrap_or_default(),
                    raw,
                    gmail_thread: if gmail { fetched.gmail_thread.map(|t| t.to_string()) } else { None },
                    gmail_labels: if gmail { fetched.gmail_labels } else { None },
                });
            }
        }
        out.sort_by_key(|h| h.uid);
        Ok(out)
    }

    fn body(&mut self, uid: u32) -> Result<Option<Vec<u8>>, ServerError> {
        let fetched = self.fetched(&format!("UID FETCH {uid} (BODY.PEEK[])"))?;
        Ok(fetched.into_iter().find_map(|f| f.section))
    }

    fn heads(&mut self, uids: &[u32], bytes: u32) -> Result<BTreeMap<u32, Vec<u8>>, ServerError> {
        let ask = |uids: &[u32]| format!("UID FETCH {} (UID BODY.PEEK[]<0.{bytes}>)", uid_set(uids));
        let keep = |out: &mut BTreeMap<u32, Vec<u8>>, fetched: Vec<Fetched>| {
            for fetched in fetched {
                if let (Some(uid), Some(mut raw)) = (fetched.uid, fetched.section) {
                    // A server that sent more than was asked for is held to it.
                    raw.truncate(usize::try_from(bytes).unwrap_or(usize::MAX));
                    out.insert(uid, raw);
                }
            }
        };
        let mut out = BTreeMap::new();
        for batch in uids.chunks(HEAD_BATCH) {
            let (fetched, whole) = self.fetched_in_part(&ask(batch))?;
            keep(&mut out, fetched);
            if whole {
                continue;
            }
            // A message the server can't send refuses the FETCH that names it: each of the batch it didn't send is
            // asked alone, and one still refused is left out, so it costs only its own preview.
            let unsent: Vec<u32> = batch.iter().copied().filter(|uid| !out.contains_key(uid)).collect();
            for uid in unsent {
                let (fetched, _) = self.fetched_in_part(&ask(&[uid]))?;
                keep(&mut out, fetched);
            }
        }
        Ok(out)
    }

    fn openings(&mut self, uids: &[u32], bytes: u32) -> Result<BTreeMap<u32, Opening>, ServerError> {
        let ask = |uids: &[u32]| format!("UID FETCH {} (UID RFC822.SIZE BODY.PEEK[]<0.{bytes}>)", uid_set(uids));
        let keep = |out: &mut BTreeMap<u32, Opening>, fetched: Vec<Fetched>| {
            for fetched in fetched {
                if let (Some(uid), Some(mut raw)) = (fetched.uid, fetched.section) {
                    raw.truncate(usize::try_from(bytes).unwrap_or(usize::MAX));
                    out.insert(uid, Opening { raw, size: fetched.size });
                }
            }
        };
        let mut out = BTreeMap::new();
        for batch in uids.chunks(HEAD_BATCH) {
            let (fetched, whole) = self.fetched_in_part(&ask(batch))?;
            keep(&mut out, fetched);
            if whole {
                continue;
            }
            // As `heads`: each the server didn't send is asked alone, and one still refused is left out.
            let unsent: Vec<u32> = batch.iter().copied().filter(|uid| !out.contains_key(uid)).collect();
            for uid in unsent {
                let (fetched, _) = self.fetched_in_part(&ask(&[uid]))?;
                keep(&mut out, fetched);
            }
        }
        Ok(out)
    }

    fn bodies(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, Vec<u8>>, ServerError> {
        let ask = |uids: &[u32]| format!("UID FETCH {} (UID BODY.PEEK[])", uid_set(uids));
        let keep = |out: &mut BTreeMap<u32, Vec<u8>>, fetched: Vec<Fetched>| {
            for fetched in fetched {
                if let (Some(uid), Some(raw)) = (fetched.uid, fetched.section) {
                    out.insert(uid, raw);
                }
            }
        };
        let mut out = BTreeMap::new();
        for batch in uids.chunks(HEAD_BATCH) {
            let (fetched, whole) = self.fetched_in_part(&ask(batch))?;
            keep(&mut out, fetched);
            if whole {
                continue;
            }
            let unsent: Vec<u32> = batch.iter().copied().filter(|uid| !out.contains_key(uid)).collect();
            for uid in unsent {
                let (fetched, _) = self.fetched_in_part(&ask(&[uid]))?;
                keep(&mut out, fetched);
            }
        }
        Ok(out)
    }

    fn arrivals(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, i64>, ServerError> {
        let mut out = BTreeMap::new();
        for batch in uids.chunks(HEADER_BATCH) {
            for fetched in self.fetched(&format!("UID FETCH {} (UID INTERNALDATE)", uid_set(batch)))? {
                if let (Some(uid), Some(arrived)) = (fetched.uid, fetched.arrived) {
                    out.insert(uid, arrived);
                }
            }
        }
        Ok(out)
    }

    fn store_flags(&mut self, uids: &[u32], add: bool, flags: &[&str]) -> Result<(), ServerError> {
        let sign = if add { '+' } else { '-' };
        self.send(&format!("UID STORE {} {sign}FLAGS {}", uid_set(uids), flag_list(flags)?))?;
        Ok(())
    }

    fn store_labels(&mut self, uids: &[u32], add: bool, labels: &[&str]) -> Result<(), ServerError> {
        let sign = if add { '+' } else { '-' };
        let labels = gmail_labels(labels).ok_or(ServerError::Refused("BadValue"))?;
        self.send(&format!("UID STORE {} {sign}X-GM-LABELS {labels}", uid_set(uids)))?;
        Ok(())
    }

    fn copy(&mut self, uids: &[u32], dest: &str) -> Result<Landed, ServerError> {
        Ok(landed(&self.send(&format!("UID COPY {} {}", uid_set(uids), folder(dest)?))?))
    }

    fn uid_move(&mut self, uids: &[u32], dest: &str) -> Result<Landed, ServerError> {
        Ok(landed(&self.send(&format!("UID MOVE {} {}", uid_set(uids), folder(dest)?))?))
    }

    fn expunge(&mut self, uids: &[u32]) -> Result<(), ServerError> {
        if uids.is_empty() {
            return Ok(()); // a UID EXPUNGE of nothing would be refused; a bare EXPUNGE is never sent
        }
        self.send(&format!("UID EXPUNGE {}", uid_set(uids)))?;
        Ok(())
    }

    fn append(
        &mut self,
        name: &str,
        raw: &[u8],
        flags: &[&str],
        when: Option<&str>,
    ) -> Result<Option<u32>, ServerError> {
        let mut command = format!("APPEND {}", folder(name)?);
        if !flags.is_empty() {
            command.push(' ');
            command.push_str(&flag_list(flags)?);
        }
        if let Some(when) = when {
            command.push(' ');
            command.push_str(&quoted(when)?);
        }
        let message = crlf(raw);
        let answer = self.connection.exchange(command.as_bytes(), Some(&message))?.done(REFUSED)?;
        Ok(answer.said().into_iter().find_map(|said| match said {
            Said::Code(Code::AppendUid(uid)) => Some(uid),
            _ => None,
        }))
    }

    fn shutdown(&mut self) {
        let _ = self.connection.wire.stream.shutdown();
    }

    fn create_folder(&mut self, name: &str) -> Result<(), ServerError> {
        self.send(&format!("CREATE {}", folder(name)?))?;
        Ok(())
    }

    fn rename_folder(&mut self, name: &str, to: &str) -> Result<(), ServerError> {
        self.send(&format!("RENAME {} {}", folder(name)?, folder(to)?))?;
        Ok(())
    }

    fn delete_folder(&mut self, name: &str) -> Result<(), ServerError> {
        self.send(&format!("DELETE {}", folder(name)?))?;
        Ok(())
    }

    fn noop(&mut self) -> Result<(), ServerError> {
        self.send("NOOP")?;
        Ok(())
    }

    fn set_timeout(&mut self, seconds: u64) {
        // A connection already gone has nothing to set; the next command finds it gone.
        let limit = Some(Duration::from_secs(seconds.max(1)));
        let _ = self.connection.wire.stream.set_read_timeout(limit);
        let _ = self.connection.wire.stream.set_write_timeout(limit);
    }

    /// UNSELECT (RFC 3691) where offered; never CLOSE, which would expunge what is marked deleted.
    fn unselect(&mut self) -> Result<bool, ServerError> {
        if !self.connection.capabilities.iter().any(|c| c == "UNSELECT") {
            return Ok(false);
        }
        match self.connection.command(b"UNSELECT") {
            Ok(answer) => Ok(answer.status == "OK"),
            Err(Error::Unreachable(class)) => Err(ServerError::Unreachable(class)),
            Err(Error::Refused(_)) => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests;

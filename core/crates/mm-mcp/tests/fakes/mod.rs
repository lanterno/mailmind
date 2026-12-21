//! The ports in memory: a store of messages by key, with what a test puts there, and what was asked of it.

#![allow(dead_code, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_kernel::seams::{Clock, Moment, Secret};
use mm_mcp::arrivals::witness;
use mm_mcp::changes::{Changes, Hands, KEY, MARK, MOVE, key};
use mm_mcp::consumers::{Consumer, Consumers, May, New, Permission};
use mm_mcp::ports::{
    Account, CallTrail, ChangeRecord, Changed, ConsumerDocument, DraftBox, DraftNow, Folder, FolderSync, Found, Header,
    Held, Letter, Made, Mail, Mark, MarkBox, Marked, Move, MoveBox, Moved, NewChange, Opened, Said, Saved, Scan,
    Scanned, Slot, StoredMail, Target,
};

pub const ADA: &str = "ada@example.test";
pub const BOB: &str = "bob@example.test";
/// 2027-01-15T08:00:00Z.
pub const NOW: i64 = 1_800_000_000;

#[derive(Debug)]
pub struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(NOW * 1_000_000)
    }
}

/// `NOW` until a test moves it on, in seconds.
#[derive(Debug, Default)]
pub struct Moving(pub AtomicI64);

impl Clock for Moving {
    fn now(&self) -> Moment {
        Moment::from_micros((NOW + self.0.load(Ordering::SeqCst)) * 1_000_000)
    }
}

/// A message as the store knows it: gone when it has no header.
#[derive(Clone, Debug)]
pub struct Kept {
    pub account: String,
    pub identity: String,
    pub gone_at: Option<i64>,
    pub header: Option<Header>,
}

/// The stored mail, by key, and the further copies of some of it.
#[derive(Debug, Default)]
pub struct Stored(pub Mutex<BTreeMap<i64, Kept>>, pub Mutex<Vec<Header>>);

pub fn header(key: i64, account: &str) -> Header {
    Header {
        key,
        account: account.to_owned(),
        folder: "INBOX".to_owned(),
        from_name: Some("Linus".to_owned()),
        from_address: Some("linus@example.test".to_owned()),
        subject: Some(format!("Message {key}")),
        date: Some("2027-01-14T08:00:00+00:00".to_owned()),
        ts: Some(NOW - 86_400),
        message_id: Some(format!("<{key}@example.test>")),
        ..Header::default()
    }
}

impl Stored {
    pub fn put(&self, key: i64, account: &str) {
        self.put_header(header(key, account));
    }

    pub fn put_header(&self, header: Header) {
        let (key, account) = (header.key, header.account.clone());
        let identity = format!("<{key}@example.test>");
        self.0.lock().unwrap().insert(key, Kept { account, identity, gone_at: None, header: Some(header) });
    }

    pub fn gone(&self, key: i64, at: i64) {
        let mut kept = self.0.lock().unwrap();
        let one = kept.get_mut(&key).unwrap();
        (one.gone_at, one.header) = (Some(at), None);
    }

    fn headers(&self, accounts: &[String]) -> Vec<Header> {
        let kept = self.0.lock().unwrap();
        kept.values().filter_map(|one| one.header.clone()).filter(|one| accounts.contains(&one.account)).collect()
    }
}

impl StoredMail for Stored {
    fn newest_copy(&self, accounts: &[String], key: i64) -> Result<Option<(i64, Header)>, Fault> {
        Ok(self.headers(accounts).into_iter().find(|one| one.key == key).map(|one| (key, one)))
    }

    fn copies(&self, accounts: &[String], key: i64) -> Result<Vec<Header>, Fault> {
        let others = self.1.lock().unwrap().clone().into_iter().filter(|one| accounts.contains(&one.account));
        Ok(self.headers(accounts).into_iter().chain(others).filter(|one| one.key == key).collect())
    }

    fn at(&self, accounts: &[String], rows: &[i64]) -> Result<Vec<Header>, Fault> {
        Ok(self.headers(accounts).into_iter().filter(|one| rows.contains(&one.key)).collect())
    }

    fn conversation(&self, account: &str, thread: &str, limit: usize) -> Result<(Vec<Said>, usize), Fault> {
        let its = self.headers(&[account.to_owned()]).into_iter().filter(|one| one.thread.as_deref() == Some(thread));
        let mut all: Vec<Said> = its.map(|header| Said { text: header.snippet.clone(), header }).collect();
        let many = all.len();
        Ok((all.split_off(many.saturating_sub(limit)), many))
    }

    fn scan(&self, scan: &Scan<'_>) -> Result<Scanned, Fault> {
        let kept = self.0.lock().unwrap();
        let who = |one: &Kept| witness(&one.account, &one.identity);
        let slot = |(key, one): (&i64, &Kept)| Slot {
            key: *key,
            witness: who(one),
            gone_at: one.gone_at,
            header: one.header.clone(),
        };
        let its: Vec<(&i64, &Kept)> = kept.iter().filter(|(_, one)| scan.accounts.contains(&one.account)).collect();
        let wanted = |one: &Kept| match (&one.header, scan.since) {
            (Some(header), Some(since)) => header.ts.unwrap_or(0) == 0 || header.ts >= Some(since),
            _ => true,
        };
        Ok(Scanned {
            witness: its.iter().find(|(key, _)| **key == scan.after).map(|(_, one)| who(one)),
            newest: its.last().map(|(key, one)| (**key, who(one))),
            above: its
                .iter()
                .filter(|(key, one)| **key > scan.after && wanted(one))
                .take(scan.limit)
                .map(|one| slot(*one))
                .collect(),
            owed: its.iter().filter(|(key, _)| scan.owed.contains(key)).map(|one| slot(*one)).collect(),
        })
    }

    fn syncs(&self, accounts: &[String]) -> Result<Vec<FolderSync>, Fault> {
        let sync = |account: &String, folder: &str, failing: Option<&str>| FolderSync {
            account: account.clone(),
            folder: folder.to_owned(),
            synced_at: Some("2027-01-15T07:59:00+00:00".to_owned()),
            failing: failing.map(str::to_owned),
        };
        Ok(accounts
            .iter()
            .flat_map(|account| [sync(account, "INBOX", Some("unreachable")), sync(account, "Bin", None)])
            .collect())
    }
}

/// The mail the tools read: these accounts, and this body for each message.
#[derive(Debug, Default)]
pub struct Post {
    pub stored: Arc<Stored>,
    pub accounts: Mutex<Vec<String>>,
    pub text: Mutex<String>,
    /// The Reply-To of each message.
    pub reply_to: Mutex<String>,
    /// What each search was asked: its accounts, then its query.
    pub searched: Mutex<Vec<(Vec<String>, String)>>,
    /// The folders of every account beyond its Inbox.
    pub folders: Mutex<Vec<String>>,
    /// No mail server can be asked which folders it has.
    pub away: Mutex<bool>,
    /// Every account is of Gmail's kind.
    pub gmail: Mutex<bool>,
}

impl Mail for Post {
    fn accounts(&self) -> Result<Vec<Account>, Fault> {
        let kind = if *self.gmail.lock().unwrap() { "gmail" } else { "imap" };
        let one = |address: &String| Account { address: address.clone(), name: None, kind: kind.to_owned() };
        Ok(self.accounts.lock().unwrap().iter().map(one).collect())
    }

    fn role(&self, _account: &str, folder: &str) -> String {
        match folder {
            "INBOX" => "inbox",
            "Bin" => "trash",
            "Spam" => "junk",
            "Sent" => "sent",
            "Drafts" => "drafts",
            "Archive" => "archive",
            "All Mail" => "all",
            _ => "custom",
        }
        .to_owned()
    }

    fn folders(&self, account: &str) -> Result<Vec<Folder>, Failure> {
        if *self.away.lock().unwrap() {
            return Err(Problem::new(Kind::Unreachable, "its mail server can't be reached").into());
        }
        let folders = self.folders.lock().unwrap();
        let names = std::iter::once("INBOX").chain(folders.iter().map(String::as_str));
        let called = |name: &str| if name == "INBOX" { "Inbox".to_owned() } else { name.replace("Work/", "") };
        Ok(names
            .map(|name| Folder { name: name.to_owned(), called: called(name), role: self.role(account, name) })
            .collect())
    }

    fn stored(&self) -> &dyn StoredMail {
        &*self.stored
    }

    fn search(&self, accounts: &[String], query: &str, limit: usize, _offset: usize) -> Result<Found, Failure> {
        if query == "\"" {
            return Err(Problem::refused("bad query").into());
        }
        if query == "broken" {
            return Err(Fault::new("OperationalError").into());
        }
        self.searched.lock().unwrap().push((accounts.to_vec(), query.to_owned()));
        let mut headers = self.stored.headers(accounts);
        let more = headers.len() > limit;
        headers.truncate(limit);
        Ok(Found { headers, more })
    }

    fn open(&self, accounts: &[String], key: i64) -> Result<Option<Opened>, Failure> {
        let found = self.stored.newest_copy(accounts, key)?;
        let text = self.text.lock().unwrap().clone();
        Ok(found.map(|(_, header)| Opened {
            header,
            text,
            to: "Ada <ada@example.test>".to_owned(),
            reply_to: self.reply_to.lock().unwrap().clone(),
            ..Opened::default()
        }))
    }
}

/// A draft kept in memory, with the keys it was saved by: the first, and the last, None once the person has.
#[derive(Clone, Debug)]
pub struct OnDesk {
    pub letter: Letter,
    pub first: String,
    pub last: Option<String>,
    pub version: i64,
}

/// A change as it was recorded.
#[derive(Clone, Debug)]
pub struct Recorded {
    pub program: String,
    pub name: String,
    pub kind: String,
    pub account: String,
    pub origin: Option<i64>,
    pub mark: Option<Mark>,
    pub moved: Option<(Move, Option<String>)>,
    pub at: String,
}

/// The drafts, the mail and the record of what programs changed, over one another as they are in the database.
#[derive(Debug, Default)]
pub struct Desk {
    pub mail: Arc<Stored>,
    pub drafts: Mutex<BTreeMap<i64, OnDesk>>,
    pub changes: Mutex<BTreeMap<i64, Recorded>>,
    /// The marks undone, each by the first number of its change and its message.
    pub undone: Mutex<Vec<(i64, i64)>>,
    /// What saving, deleting, marking and filing are refused with.
    pub refusing: Mutex<Option<&'static str>>,
    /// Messages somebody else moves as a program files them, and those that can't be put back.
    pub stuck: Mutex<Vec<i64>>,
    /// The moves that can be taken back, each under its change's number: the folder it put its message in.
    pub moves: Mutex<BTreeMap<i64, (Move, String)>>,
}

impl Desk {
    /// The person saves draft `id` themselves.
    pub fn changed_by_the_person(&self, id: i64) {
        let mut drafts = self.drafts.lock().unwrap();
        let one = drafts.get_mut(&id).unwrap();
        (one.last, one.version) = (None, one.version + 1);
    }

    pub fn letter(&self, id: i64) -> Letter {
        self.drafts.lock().unwrap()[&id].letter.clone()
    }

    fn refused(&self) -> Result<(), Failure> {
        self.refusing.lock().unwrap().map_or(Ok(()), |said| Err(Problem::refused(said).into()))
    }

    fn now(id: i64, one: &OnDesk) -> DraftNow {
        DraftNow {
            id,
            origin: one.first.strip_prefix(KEY).unwrap().parse().unwrap(),
            account: one.letter.account.clone(),
            version: one.version,
            subject: Some(one.letter.subject.clone()),
            answers: one.letter.answers.is_some(),
            changed: one.last.is_none(),
        }
    }

    /// What the change numbered `id`, the first of its own, made of what is there now.
    fn of(&self, id: i64) -> Made {
        let changes = self.changes.lock().unwrap();
        if changes[&id].kind == MARK {
            let its = changes.iter().filter(|(one, change)| **one == id || change.origin == Some(id));
            return Made::Marks(
                its.filter_map(|(number, one)| Some((*number, one.mark.clone()?)))
                    .map(|(number, mark)| {
                        let later = |gave: fn(&Mark) -> bool| {
                            let mut since = changes.range(number + 1..).filter_map(|(_, one)| one.mark.as_ref());
                            since.any(|one| one.message == mark.message && gave(one))
                        };
                        let undone = self.undone.lock().unwrap().contains(&(id, mark.message));
                        let stands = (
                            !undone && !later(|one| one.read.is_some()),
                            !undone && !later(|one| one.starred.is_some()),
                        );
                        Marked { now: self.held(&mark), stands, mark }
                    })
                    .collect(),
            );
        }
        if let Some((_, to)) = &changes[&id].moved {
            assert_eq!(changes[&id].kind, MOVE);
            let its = changes.iter().filter(|(one, change)| **one == id || change.origin == Some(id));
            let each = its.filter_map(|(id, one)| Some(self.moved(*id, &one.moved.as_ref()?.0))).collect();
            return Made::Moves { to: to.clone(), each };
        }
        let drafts = self.drafts.lock().unwrap();
        Made::Draft(drafts.iter().find(|(_, one)| one.first == key(id)).map(|(id, one)| Desk::now(*id, one)))
    }

    fn moved(&self, id: i64, one: &Move) -> Moved {
        let header = self.mail.0.lock().unwrap().get(&one.message).and_then(|kept| kept.header.clone());
        let moves = self.moves.lock().unwrap();
        let there = moves.get(&id).filter(|(_, to)| header.as_ref().is_some_and(|header| header.folder == *to));
        Moved { message: one.message, command: there.map(|_| id), subject: header.and_then(|header| header.subject) }
    }

    fn held(&self, mark: &Mark) -> Option<Held> {
        let header = self.mail.0.lock().unwrap().get(&mark.message).and_then(|one| one.header.clone())?;
        let Header { seen, flagged, leaving, subject, .. } = header;
        Some(Held { read: seen, starred: flagged, leaving, subject })
    }
}

impl MarkBox for Desk {
    fn mark(&self, marks: &[Mark]) -> Result<(), Failure> {
        self.refused()?;
        let mut mail = self.mail.0.lock().unwrap();
        for mark in marks {
            if let Some(header) = mail.get_mut(&mark.message).and_then(|one| one.header.as_mut()) {
                header.seen = mark.read.unwrap_or(header.seen);
                header.flagged = mark.starred.unwrap_or(header.flagged);
            }
        }
        Ok(())
    }
}

impl MoveBox for Desk {
    fn file(&self, moves: &[(&Move, String)], to: Target<'_>) -> Result<Vec<bool>, Failure> {
        self.refused()?;
        let (mut mail, stuck) = (self.mail.0.lock().unwrap(), self.stuck.lock().unwrap());
        let to = to.map_or("Archive", |folder| folder.name.as_str());
        let mut went = Vec::new();
        for (one, key) in moves {
            went.push(!stuck.contains(&one.message));
            if !stuck.contains(&one.message) {
                let header = mail.get_mut(&one.message).unwrap().header.as_mut().unwrap();
                assert_eq!(header.folder, one.from);
                header.folder = to.to_owned();
                let id = key.strip_prefix(KEY).unwrap().parse().unwrap();
                self.moves.lock().unwrap().insert(id, ((*one).clone(), to.to_owned()));
            }
        }
        Ok(went)
    }

    fn back(&self, commands: &[i64]) -> Result<usize, Failure> {
        let (mut mail, stuck) = (self.mail.0.lock().unwrap(), self.stuck.lock().unwrap());
        let mut moves = self.moves.lock().unwrap();
        let mut back = 0;
        for id in commands {
            if !stuck.contains(&moves[id].0.message) {
                let (one, _) = moves.remove(id).unwrap();
                mail.get_mut(&one.message).unwrap().header.as_mut().unwrap().folder = one.from;
                back += 1;
            }
        }
        Ok(back)
    }
}

impl DraftBox for Desk {
    fn save(&self, letter: &Letter, over: Option<&DraftNow>, key: &str) -> Result<Saved, Failure> {
        self.refused()?;
        let mut drafts = self.drafts.lock().unwrap();
        let id = over.map_or_else(|| drafts.keys().max().unwrap_or(&0) + 1, |draft| draft.id);
        let before = drafts.get(&id);
        let kept = OnDesk {
            letter: letter.clone(),
            first: before.map_or_else(|| key.to_owned(), |one| one.first.clone()),
            last: Some(key.to_owned()),
            version: before.map_or(0, |one| one.version) + 1,
        };
        drafts.insert(id, kept);
        Ok(Saved { draft: id, on_server: true })
    }

    fn discard(&self, id: i64, version: i64) -> Result<(), Failure> {
        self.refused()?;
        let gone = self.drafts.lock().unwrap().remove(&id).unwrap();
        assert_eq!(gone.version, version);
        Ok(())
    }
}

impl ChangeRecord for Desk {
    fn begin(&self, new: &[NewChange<'_>], hour: &str, most: usize, _oldest: &str) -> Result<Option<Vec<i64>>, Fault> {
        let mut changes = self.changes.lock().unwrap();
        let made = changes.values().filter(|one| one.program == new[0].program && one.at.as_str() > hour).count();
        if made + new.len() > most {
            return Ok(None);
        }
        let mut ids: Vec<i64> = Vec::new();
        for change in new {
            let id = changes.keys().max().unwrap_or(&0) + 1;
            let first = ids.iter().copied().find(|id| changes[id].account == change.account);
            let one = Recorded {
                program: change.program.to_owned(),
                name: change.name.to_owned(),
                kind: change.kind.to_owned(),
                account: change.account.to_owned(),
                origin: change.origin.or(first),
                mark: change.mark.cloned(),
                moved: change.moved.map(|(one, to)| (one.clone(), to.map(str::to_owned))),
                at: change.at.to_owned(),
            };
            changes.insert(id, one);
            ids.push(id);
        }
        Ok(Some(ids))
    }

    fn undone(&self, id: i64, messages: &[i64]) -> Result<(), Fault> {
        self.undone.lock().unwrap().extend(messages.iter().map(|message| (id, *message)));
        Ok(())
    }

    fn not_made(&self, id: i64) -> Result<(), Fault> {
        let mut changes = self.changes.lock().unwrap();
        changes.remove(&id);
        let next = changes.iter().find(|(_, one)| one.origin == Some(id)).map(|(id, _)| *id);
        for (one, change) in changes.iter_mut().filter(|(_, change)| change.origin == Some(id)) {
            change.origin = next.filter(|next| next != one);
        }
        Ok(())
    }

    fn draft(&self, program: &str, id: i64) -> Result<Option<DraftNow>, Fault> {
        let found = self.drafts.lock().unwrap().get(&id).map(|one| Desk::now(id, one));
        let changes = self.changes.lock().unwrap();
        Ok(found.filter(|draft| changes.get(&draft.origin).is_some_and(|one| one.program == program)))
    }

    fn changes(&self, oldest: &str, most: usize) -> Result<Vec<Changed>, Fault> {
        let all = self.changes.lock().unwrap().clone();
        let mut firsts: Vec<(i64, Changed)> = Vec::new();
        for (id, one) in all {
            match one.origin.and_then(|first| firsts.iter_mut().find(|(_, held)| held.id == first)) {
                Some((last, first)) => (*last, first.at) = (id, one.at),
                None => {
                    let (name, account, at) = (one.name, one.account, one.at);
                    firsts.push((id, Changed { id, name, account, at, made: self.of(id) }));
                }
            }
        }
        firsts.sort_by_key(|(last, _)| -last);
        Ok(firsts.into_iter().map(|(_, one)| one).filter(|one| one.at.as_str() >= oldest).take(most).collect())
    }

    fn numbered(&self, id: i64) -> Result<Option<Changed>, Fault> {
        Ok(self.changes("", usize::MAX)?.into_iter().find(|one| one.id == id))
    }
}

/// Changes over `desk`, in a process that writes.
pub fn changes(desk: &Arc<Desk>, clock: Arc<dyn Clock>) -> Arc<Changes> {
    let hands = Hands { drafts: desk.clone(), marks: desk.clone(), moves: desk.clone() };
    Arc::new(Changes::new(desk.clone(), Some(hands), clock))
}

/// The consumers' document.
#[derive(Debug, Default)]
pub struct Document(pub Mutex<Option<String>>);

impl ConsumerDocument for Document {
    fn read(&self) -> Result<Option<String>, Fault> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn change(&self, change: &mut dyn FnMut(Option<&str>) -> Option<String>) -> Result<(), Fault> {
        let mut kept = self.0.lock().unwrap();
        if let Some(text) = change(kept.as_deref()) {
            *kept = Some(text);
        }
        Ok(())
    }
}

/// The record of calls, which can be made to fail.
#[derive(Debug, Default)]
pub struct Trail {
    pub calls: Mutex<Vec<(String, String)>>,
    pub full: Mutex<bool>,
}

impl CallTrail for Trail {
    fn called(&self, consumer: &str, tool: &str) -> Result<(), Fault> {
        if *self.full.lock().unwrap() {
            return Err(Fault::new("DiskFull"));
        }
        self.calls.lock().unwrap().push((consumer.to_owned(), tool.to_owned()));
        Ok(())
    }

    fn last_calls(&self) -> Result<BTreeMap<String, String>, Fault> {
        Ok(BTreeMap::new())
    }
}

pub fn consumers() -> (Arc<Document>, Consumers) {
    let document = Arc::new(Document::default());
    (document.clone(), Consumers::new(document))
}

pub fn add(consumers: &Consumers, name: &str, token: &str, accounts: &[&str], trash: bool) -> Result<(), Failure> {
    let accounts: Vec<String> = accounts.iter().map(|one| (*one).to_owned()).collect();
    consumers.add(&New {
        id: &format!("id-of-{name}"),
        name,
        token: &Secret::new(token.to_owned()),
        accounts: &accounts,
        trash,
        may: May::default(),
        created: "2027-01-15T08:00:00+00:00",
    })
}

/// A consumer that may read `accounts`.
pub fn consumer(accounts: &[&str]) -> Consumer {
    let (_, consumers) = consumers();
    add(&consumers, "watcher", "t", accounts, false).unwrap();
    consumers.all().unwrap().remove(0)
}

/// One that may write drafts there too.
pub fn writer(name: &str, accounts: &[&str]) -> Consumer {
    letting(name, accounts, &[Permission::Drafts])
}

/// One that may mark messages there.
pub fn marker(name: &str, accounts: &[&str]) -> Consumer {
    letting(name, accounts, &[Permission::Marks])
}

/// One that may archive and move them.
pub fn mover(name: &str, accounts: &[&str]) -> Consumer {
    letting(name, accounts, &[Permission::Moves])
}

pub fn letting(name: &str, accounts: &[&str], may: &[Permission]) -> Consumer {
    let (_, consumers) = consumers();
    add(&consumers, name, "t", accounts, false).unwrap();
    let given: Vec<(Permission, bool)> = may.iter().map(|one| (*one, true)).collect();
    assert!(consumers.allow(name, &given).unwrap());
    consumers.all().unwrap().remove(0)
}

pub fn said(failure: Failure) -> String {
    match failure {
        Failure::Problem(problem) => problem.said,
        Failure::Fault(fault) => format!("fault {}", fault.class),
    }
}

pub fn keys(headers: &[Header]) -> Vec<i64> {
    headers.iter().map(|one| one.key).collect()
}

pub fn set(of: &[&str]) -> BTreeSet<String> {
    of.iter().map(|one| (*one).to_owned()).collect()
}

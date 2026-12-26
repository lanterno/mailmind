//! The change queue as the program runs it: the real store, the program's own gates, Undo and a folder's sync, over
//! mail servers held in memory, whose next command of any kind a test can have meet trouble. Every address is
//! fictional.

// Each suite uses its own part of it.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use mm_kernel::errors::{Failure, Fault};
use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_mailbox::command::{self, Accepted, Command, Outcome};
use mm_mailbox::command_ports::{self, MoveAccount, MoveAccounts, Tokens, Tx};
use mm_mailbox::commands::{CameTo, CommandParts, MailCommands, TakenBack, Told};
use mm_mailbox::destination::Provider;
use mm_mailbox::folders::Folders;
use mm_mailbox::gates::{Gates, Priority, Refused, Wait, on_gate};
use mm_mailbox::ingest::Ingest;
use mm_mailbox::marks::By;
use mm_mailbox::ports::{FolderSyncs, MailSession, MailSessions, Opened, SessionError};
use mm_mailbox::read_back::ReadsBack;
use mm_mailbox::reversal::Reversals;
use mm_mailbox::roles::Folder;
use mm_mailbox::server_ops::ServerOps;
use mm_mailbox::session::{Headers, Landed, MailServer, MailServers, Search, Selected, ServerError};
use mm_mailbox::sync_ports::{Classifier, Envelope, Events, MailboxEvent, SyncAccount, SyncAccounts, Verdict};
use mm_mailbox::undo::{self, Undo, Undone};
use mm_server::gates::AccountGates;
use mm_store::{Database, DbKey};

pub const ADA: &str = "ada@example.test";
pub const BEA: &str = "bea@example.test";
/// An account whose server marks what lands in Trash read, as Proton Bridge does.
pub const PROTON: &str = "proton@example.test";
/// A Gmail account: its folders are labels, and all but what is in Spam and the Trash is in All Mail.
pub const GMAIL: &str = "gmail@example.test";
pub const ALL_MAIL: &str = "[Gmail]/All Mail";
/// An account removed since its mail was stored.
pub const GONE: &str = "gone@example.test";
pub const NOW: i64 = 1_793_620_800;
pub const FOLDERS: [&str; 4] = ["INBOX", "Archive", "Trash", "Clients"];

// ── the servers ──

/// A message as a server holds it: `words` name it alone, where a Message-ID may be on several.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Msg {
    pub mid: String,
    pub words: String,
    pub flags: BTreeSet<String>,
    modseq: u64,
    /// Its INTERNALDATE, which a copy of it keeps.
    arrived: i64,
}

#[derive(Clone, Debug, Default)]
struct Mailbox {
    last: u32,
    modseq: u64,
    held: BTreeMap<u32, Msg>,
    /// How many times it was numbered afresh: its UIDVALIDITY is that and 7.
    renumbered: u32,
    /// The UID each message had, by its words: Gmail gives one back to its Inbox and to All Mail under it.
    had: BTreeMap<String, u32>,
    /// A person may only read it.
    keeps: bool,
}

impl Mailbox {
    fn uidvalidity(&self) -> u32 {
        7 + self.renumbered
    }

    fn put(&mut self, msg: Msg) -> u32 {
        self.last += 1;
        self.had.insert(msg.words.clone(), self.last);
        self.put_at(self.last, msg)
    }

    fn put_at(&mut self, uid: u32, msg: Msg) -> u32 {
        self.modseq += 1;
        self.held.insert(uid, Msg { modseq: self.modseq, ..msg });
        uid
    }

    fn uid_of(&self, words: &str) -> Option<u32> {
        self.held.iter().find(|(_, held)| held.words == words).map(|(uid, _)| *uid)
    }
}

/// What a command meets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The connection goes before the server has it.
    Lost,
    /// The server does it, and says nothing in the time it is given.
    DoneUnheard,
    /// The server says nothing in the time it is given, and is at it still: it is done as `Server::finish` says.
    StillAt,
    /// NO.
    No,
    /// An answer nothing can read.
    Panics,
}

#[derive(Clone, Debug)]
pub enum Doing {
    Move {
        account: String,
        from: String,
        uids: Vec<u32>,
        to: String,
    },
    Copy {
        account: String,
        from: String,
        uids: Vec<u32>,
        to: String,
    },
    Store {
        account: String,
        folder: String,
        uids: Vec<u32>,
        add: bool,
        flags: Vec<String>,
    },
    Expunge {
        account: String,
        folder: String,
        uids: Vec<u32>,
    },
    /// \Inbox put on a message or taken off, asked under whichever of its labels (Gmail): it joins the Inbox, at the
    /// UID it had there, or leaves it.
    Label {
        account: String,
        folder: String,
        uids: Vec<u32>,
        add: bool,
    },
    /// A COPY under way: what it had read as it began, put where it goes as it ends.
    Put {
        account: String,
        to: String,
        read: Vec<Msg>,
    },
}

#[derive(Clone, Debug, Default)]
struct Mail {
    boxes: BTreeMap<(String, String), Mailbox>,
    /// What every server says it can do, as its capabilities name it.
    offers: BTreeSet<&'static str>,
    troubles: Vec<(String, &'static str, Trouble)>,
    still_at: Vec<Doing>,
    heard: Vec<String>,
    /// The accounts whose server says nothing to a login until it is let go, and how many logins wait on one.
    mute: BTreeSet<String>,
    waiting: usize,
}

impl Mail {
    fn mailbox(&mut self, account: &str, folder: &str) -> Option<&mut Mailbox> {
        self.boxes.get_mut(&(account.to_owned(), folder.to_owned()))
    }

    /// Put `msg` in `to`, as that server lands it: at which UID.
    fn land(&mut self, account: &str, to: &str, mut msg: Msg) -> u32 {
        if account == PROTON && to == "Trash" {
            msg.flags.insert("\\Seen".to_owned());
        }
        let there = self.mailbox(account, to).expect("the folder is there");
        if account != GMAIL {
            return there.put(msg);
        }
        // Under a label a message is once.
        let had = there.had.get(&msg.words).copied().filter(|_| to == "INBOX" || to == ALL_MAIL);
        match (there.uid_of(&msg.words), had) {
            (Some(uid), _) => uid,
            (None, Some(uid)) => there.put_at(uid, msg),
            (None, None) => there.put(msg),
        }
    }

    /// Gmail moved or copied `msg` to `to`: in Spam or the Trash it is under no label and not in All Mail, and anywhere
    /// else it is in All Mail.
    fn relabelled(&mut self, msg: Msg, to: &str) {
        let outside = |folder: &str| folder == "[Gmail]/Spam" || folder == "[Gmail]/Trash";
        if !outside(to) {
            self.land(GMAIL, ALL_MAIL, msg);
            return;
        }
        for ((account, folder), held) in &mut self.boxes {
            if account == GMAIL && !outside(folder) {
                held.held.retain(|_, held| held.words != msg.words);
            }
        }
    }

    /// What the server does of `doing`: where each message landed.
    fn does(&mut self, doing: &Doing) -> Vec<(u32, u32)> {
        let mut landed = Vec::new();
        match doing {
            Doing::Move { account, from, uids, to } => {
                for uid in uids {
                    let Some(source) = self.mailbox(account, from) else { continue };
                    let Some(msg) = source.held.remove(uid) else { continue };
                    source.modseq += 1;
                    landed.push((*uid, self.land(account, to, msg.clone())));
                    if account == GMAIL {
                        self.relabelled(msg, to);
                    }
                }
            }
            Doing::Copy { account, from, uids, to } => {
                for uid in uids {
                    let Some(msg) = self.mailbox(account, from).and_then(|b| b.held.get(uid).cloned()) else {
                        continue;
                    };
                    landed.push((*uid, self.land(account, to, msg.clone())));
                    if account == GMAIL {
                        self.relabelled(msg, to);
                    }
                }
            }
            // Gmail has all there is in All Mail, whatever is removed from it.
            Doing::Expunge { account, folder, .. } if account == GMAIL && folder == ALL_MAIL => {}
            Doing::Expunge { account, folder, uids } => {
                if let Some(held) = self.mailbox(account, folder) {
                    held.held.retain(|uid, m| !(uids.contains(uid) && m.flags.contains("\\Deleted")));
                }
            }
            Doing::Label { account, folder, uids, add } => {
                for uid in uids {
                    let Some(msg) = self.mailbox(account, folder).and_then(|b| b.held.get(uid).cloned()) else {
                        continue;
                    };
                    if *add {
                        self.land(account, "INBOX", msg);
                    } else if let Some(inbox) = self.mailbox(account, "INBOX") {
                        inbox.held.retain(|_, held| held.words != msg.words);
                    }
                }
            }
            Doing::Put { account, to, read } => {
                for msg in read {
                    self.land(account, to, msg.clone());
                    if account == GMAIL {
                        self.relabelled(msg.clone(), to);
                    }
                }
            }
            Doing::Store { account, folder, uids, add, flags } => {
                let Some(held) = self.mailbox(account, folder) else { return landed };
                for uid in uids {
                    let modseq = held.modseq + 1;
                    let Some(msg) = held.held.get_mut(uid) else { continue };
                    for flag in flags {
                        if *add {
                            msg.flags.insert(flag.clone())
                        } else {
                            msg.flags.remove(flag)
                        };
                    }
                    msg.modseq = modseq;
                    held.modseq = modseq;
                }
            }
        }
        landed
    }
}

/// What happens between a job's commands: run as each comes, but for its own.
type Between = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Hook(Mutex<Option<Between>>);

impl std::fmt::Debug for Hook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hook")
    }
}

thread_local! {
    static IN_HOOK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Clone, Debug, Default)]
pub struct Server(Arc<(Mutex<Mail>, Condvar)>, Arc<Hook>);

/// All the servers hold, as it was.
#[derive(Clone, Debug)]
pub struct Snapshot(Mail);

/// A message as its server holds it: its folder, its UID, its words and its flags.
pub type Held = (String, u32, String, Vec<String>);

impl Server {
    fn mail(&self) -> MutexGuard<'_, Mail> {
        self.0.0.lock().unwrap()
    }

    /// `what` comes between a job's commands from now on, or nothing.
    pub fn between(&self, what: Option<Between>) {
        *self.1.0.lock().unwrap() = what;
    }

    fn comes(&self) {
        if IN_HOOK.get() {
            return;
        }
        let Some(what) = self.1.0.lock().unwrap().clone() else { return };
        IN_HOOK.set(true);
        what();
        IN_HOOK.set(false);
    }

    /// `account`'s `folder` holds a message of each Message-ID in turn, after those it holds already: "INBOX 1", "INBOX
    /// 2" and so on, by the folder and the UID it first had.
    pub fn holds(&self, account: &str, folder: &str, mids: &[&str]) {
        let mut mail = self.mail();
        let held = mail.boxes.entry((account.to_owned(), folder.to_owned())).or_default();
        held.modseq = held.modseq.max(1);
        for mid in mids {
            let words = format!("{folder} {}", held.last + 1);
            let arrived = NOW + i64::from(held.last);
            held.put(Msg { mid: (*mid).to_owned(), words, arrived, ..Msg::default() });
        }
    }

    /// All the servers hold now, and that put back.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot(self.mail().clone())
    }

    pub fn restore(&self, was: Snapshot) {
        *self.mail() = was.0;
    }

    /// `folder` is numbered afresh from 1 up, as Proton Bridge numbers it once set up again: its messages in the order
    /// `words` names them, then the rest as they were.
    pub fn renumber(&self, account: &str, folder: &str, words: &[&str]) {
        let mut mail = self.mail();
        let Some(held) = mail.mailbox(account, folder) else { return };
        held.renumbered += 1;
        let mut old: Vec<Msg> = std::mem::take(&mut held.held).into_values().collect();
        old.sort_by_key(|m| words.iter().position(|w| *w == m.words).unwrap_or(usize::MAX));
        (held.last, held.modseq) = (0, 1);
        held.had.clear();
        for m in old {
            held.put(m);
        }
    }

    /// `folder` goes by the name `to` from now on.
    pub fn rename(&self, account: &str, folder: &str, to: &str) {
        let mut mail = self.mail();
        let held = mail.boxes.remove(&(account.to_owned(), folder.to_owned())).unwrap();
        mail.boxes.insert((account.to_owned(), to.to_owned()), held);
    }

    /// `folder` lets a person read its mail and copy it, and nothing else.
    pub fn lets_be_read_alone(&self, account: &str, folder: &str) {
        self.mail().mailbox(account, folder).unwrap().keeps = true;
    }

    /// The message of these words and this Message-ID joins `folder`. One of the same words in another is that message
    /// there too, as under each of Gmail's labels.
    pub fn arrives(&self, account: &str, folder: &str, mid: &str, words: &str) {
        let mut mail = self.mail();
        let held = mail.boxes.entry((account.to_owned(), folder.to_owned())).or_default();
        held.modseq = held.modseq.max(1);
        held.put(Msg { mid: mid.to_owned(), words: words.to_owned(), arrived: NOW, ..Msg::default() });
    }

    /// The Message-ID of the message of these words, wherever it is.
    pub fn mid_of(&self, account: &str, words: &str) -> Option<String> {
        let mail = self.mail();
        let mut held = mail.boxes.iter().filter(|((whose, _), _)| whose == account).flat_map(|(_, b)| b.held.values());
        held.find(|msg| msg.words == words).map(|msg| msg.mid.clone())
    }

    /// Nothing asked of `account`'s server meets trouble any more.
    pub fn meets_nothing(&self, account: &str) {
        self.mail().troubles.retain(|(whose, _, _)| whose != account);
    }

    /// The next `verb` asked of `account`'s server, as LOGIN and the rest name it, meets `trouble`.
    pub fn meets(&self, account: &str, verb: &'static str, trouble: Trouble) {
        self.mail().troubles.push((account.to_owned(), verb, trouble));
    }

    pub fn meets_no_more(&self) {
        self.mail().troubles.clear();
    }

    /// What it was at still is done now.
    pub fn finish(&self) {
        let mut mail = self.mail();
        for doing in std::mem::take(&mut mail.still_at) {
            mail.does(&doing);
        }
    }

    /// Another client does this.
    pub fn another_client(&self, doing: &Doing) {
        self.mail().does(doing);
    }

    /// `account`'s server says nothing to a login until it is let go.
    pub fn silence(&self, account: &str, on: bool) {
        let mut mail = self.mail();
        if on {
            mail.mute.insert(account.to_owned())
        } else {
            mail.mute.remove(account)
        };
        self.0.1.notify_all();
    }

    /// Wait until a login waits on a server that says nothing.
    pub fn a_login_waits(&self) {
        drop(self.0.1.wait_while(self.mail(), |mail| mail.waiting == 0).unwrap());
    }

    pub fn offers(&self, capability: &str) -> bool {
        self.mail().offers.contains(capability)
    }

    /// Every message of `account`'s.
    pub fn all(&self, account: &str) -> Vec<Held> {
        let mail = self.mail();
        let mine = mail.boxes.iter().filter(|((a, _), _)| a == account);
        mine.flat_map(|((_, folder), held)| {
            let held = held.held.iter();
            held.map(|(uid, m)| (folder.clone(), *uid, m.words.clone(), m.flags.iter().cloned().collect()))
                .collect::<Vec<_>>()
        })
        .collect()
    }

    /// Where the message of these words is, and its flags; more than once where a copy of it is about.
    pub fn at(&self, account: &str, words: &str) -> Vec<(String, u32, Vec<String>)> {
        let all = self.all(account).into_iter();
        all.filter(|(_, _, w, _)| w == words).map(|(folder, uid, _, flags)| (folder, uid, flags)).collect()
    }

    /// What was asked of the servers since this was last asked.
    pub fn heard(&self) -> Vec<String> {
        std::mem::take(&mut self.mail().heard)
    }
}

struct Session {
    server: Server,
    account: String,
    selected: Option<String>,
}

impl Session {
    /// The command heard, and what it meets.
    fn meet(&self, verb: &'static str, said: String) -> Option<Trouble> {
        self.server.comes();
        let mut mail = self.server.mail();
        mail.heard.push(said);
        let at = mail.troubles.iter().position(|(a, v, _)| *a == self.account && *v == verb)?;
        let trouble = mail.troubles.remove(at).2;
        drop(mail);
        assert_ne!(trouble, Trouble::Panics, "an answer that could quote mail");
        Some(trouble)
    }

    /// The command heard, which changes nothing: whether it is answered.
    fn answered(&self, verb: &'static str, said: String) -> Result<(), ServerError> {
        match self.meet(verb, said) {
            None => Ok(()),
            Some(Trouble::No) => Err(ServerError::Refused("error")),
            Some(Trouble::Lost) => Err(ServerError::Unreachable("ConnectionLost")),
            Some(_) => Err(ServerError::SILENCE),
        }
    }

    fn doing(&self, verb: &'static str, said: String, doing: &Doing) -> Result<Landed, ServerError> {
        let met = self.meet(verb, said);
        let mut mail = self.server.mail();
        let changed = match doing {
            Doing::Move { from: folder, .. } | Doing::Store { folder, .. } => mail.mailbox(&self.account, folder),
            _ => None,
        };
        let refused = changed.is_some_and(|folder| folder.keeps);
        match met {
            None if refused => Err(ServerError::Refused("error")),
            None => {
                let uids = mail.does(doing);
                let says = mail.offers.contains("UIDPLUS");
                let to = match doing {
                    Doing::Move { account, to, .. } | Doing::Copy { account, to, .. } => {
                        mail.mailbox(account, to).map(|b| b.uidvalidity())
                    }
                    _ => None,
                };
                Ok(if says { Landed { uidvalidity: to, uids } } else { Landed::default() })
            }
            Some(Trouble::Lost) => Err(ServerError::Unreachable("ConnectionLost")),
            Some(Trouble::No) => Err(ServerError::Refused("error")),
            Some(Trouble::StillAt) => {
                let doing = match doing {
                    Doing::Copy { account, from, uids, to } => {
                        let held = &mail.mailbox(account, from).unwrap().held;
                        let read = uids.iter().filter_map(|uid| held.get(uid).cloned()).collect();
                        Doing::Put { account: account.clone(), to: to.clone(), read }
                    }
                    other => other.clone(),
                };
                mail.still_at.push(doing);
                Err(ServerError::SILENCE)
            }
            Some(Trouble::DoneUnheard | Trouble::Panics) => {
                mail.does(doing);
                Err(ServerError::SILENCE)
            }
        }
    }

    fn folder(&self) -> String {
        self.selected.clone().expect("a folder is selected")
    }

    fn each<T>(&self, uids: &[u32], what: impl Fn(u32, &Msg) -> T) -> Vec<T> {
        let mut mail = self.server.mail();
        let Some(held) = mail.mailbox(&self.account, &self.folder()) else { return Vec::new() };
        uids.iter().filter_map(|uid| held.held.get(uid).map(|m| what(*uid, m))).collect()
    }
}

fn header(m: &Msg) -> Vec<u8> {
    format!(
        "From: Lin <lin@example.test>\r\nTo: Ada <{ADA}>\r\nSubject: {}\r\nDate: Mon, 02 Nov 2026 09:00:00 +0000\r\n\
         Message-ID: {}\r\n\r\n",
        m.words, m.mid
    )
    .into_bytes()
}

impl MailSession for Session {
    fn folders(&mut self) -> Result<Vec<Folder>, SessionError> {
        let mail = self.server.mail();
        Ok(mail.boxes.keys().filter(|(a, _)| *a == self.account).map(|(_, f)| Folder::named(f)).collect())
    }

    fn status(&mut self, _folder: &str) -> Result<(i64, i64), SessionError> {
        Ok((0, 0))
    }

    fn logout(&mut self) {}
}

impl MailServer for Session {
    fn capabilities(&self) -> Vec<String> {
        self.server.mail().offers.iter().map(|o| (*o).to_owned()).collect()
    }

    fn select(&mut self, folder: &str, _readonly: bool) -> Result<Selected, ServerError> {
        self.answered("SELECT", format!("SELECT {folder}"))?;
        let mut mail = self.server.mail();
        let condstore = mail.offers.contains("CONDSTORE");
        let Some(held) = mail.mailbox(&self.account, folder) else { return Err(ServerError::Refused("error")) };
        let selected = Selected {
            exists: u32::try_from(held.held.len()).unwrap(),
            uidvalidity: Some(held.uidvalidity()),
            uidnext: Some(held.last + 1),
            highest_modseq: condstore.then_some(held.modseq),
        };
        drop(mail);
        self.selected = Some(folder.to_owned());
        Ok(selected)
    }

    fn lets_go(&self) -> bool {
        let folder = self.folder();
        self.server.mail().mailbox(&self.account, &folder).is_some_and(|folder| !folder.keeps)
    }

    fn search(&mut self, criteria: Search<'_>) -> Result<Vec<u32>, ServerError> {
        let folder = self.folder();
        self.answered("SEARCH", format!("SEARCH {criteria:?} in {folder}"))?;
        let mut mail = self.server.mail();
        let Some(held) = mail.mailbox(&self.account, &folder) else { return Ok(Vec::new()) };
        let live = |m: &Msg| !m.flags.contains("\\Deleted");
        let last = held.held.keys().max().copied().unwrap_or(0);
        let found = held.held.iter().filter(|(uid, m)| match criteria {
            Search::All | Search::Since(_) => true,
            Search::Undeleted => live(m),
            Search::Above(n) => **uid > n || **uid == last,
            Search::UndeletedAbove(n) => (**uid > n || **uid == last) && live(m),
            Search::Below(n) => **uid < n,
            Search::UndeletedBelow(n) => **uid < n && live(m),
            Search::Uid(n) => **uid == n,
            Search::MessageId(mid) => m.mid == mid,
            Search::UndeletedMessageId(mid) => m.mid == mid && live(m),
            Search::ChangedSince(n) => m.modseq > n,
            Search::UndeletedFrom(_) => false,
        });
        Ok(found.map(|(uid, _)| *uid).collect())
    }

    fn flags(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, Vec<String>>, ServerError> {
        self.answered("FETCH", format!("FETCH {uids:?} in {}", self.folder()))?;
        Ok(self.each(uids, |uid, m| (uid, m.flags.iter().cloned().collect())).into_iter().collect())
    }

    fn enable_condstore(&mut self) -> Result<bool, ServerError> {
        Ok(self.server.offers("CONDSTORE"))
    }

    fn headers(&mut self, uids: &[u32], _: &[&str], gmail: bool) -> Result<Vec<Headers>, ServerError> {
        let labelled: Vec<(String, String)> =
            self.server.all(&self.account).into_iter().map(|(folder, _, words, _)| (words, folder)).collect();
        let labels = |m: &Msg| {
            let its = labelled.iter().filter(|(words, _)| *words == m.words).map(|(_, folder)| folder.as_str());
            its.map(|folder| if folder == "INBOX" { "\\Inbox".to_owned() } else { folder.to_owned() }).collect()
        };
        Ok(self.each(uids, |uid, m| Headers {
            uid,
            flags: m.flags.iter().cloned().collect(),
            raw: header(m),
            gmail_labels: gmail.then(|| labels(m)),
            ..Headers::default()
        }))
    }

    fn body(&mut self, uid: u32) -> Result<Option<Vec<u8>>, ServerError> {
        Ok(self.each(&[uid], |_, m| [header(m), m.words.clone().into_bytes()].concat()).pop())
    }

    fn arrivals(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, i64>, ServerError> {
        Ok(self.each(uids, |uid, m| (uid, m.arrived)).into_iter().collect())
    }

    fn store_flags(&mut self, uids: &[u32], add: bool, flags: &[&str]) -> Result<(), ServerError> {
        let folder = self.folder();
        let said = format!("STORE {uids:?} {}{} in {folder}", if add { "+" } else { "-" }, flags.join(" "));
        let flags = flags.iter().map(|f| (*f).to_owned()).collect();
        let doing = Doing::Store { account: self.account.clone(), folder, uids: uids.to_vec(), add, flags };
        self.doing("STORE", said, &doing).map(drop)
    }

    fn store_labels(&mut self, uids: &[u32], add: bool, labels: &[&str]) -> Result<(), ServerError> {
        if self.account != GMAIL || labels != ["\\Inbox"] {
            return Err(ServerError::Refused("error"));
        }
        let (account, folder) = (self.account.clone(), self.folder());
        let said = format!("STORE {uids:?} {}\\Inbox in {folder}", if add { "+" } else { "-" });
        self.doing("STORE", said, &Doing::Label { account, folder, uids: uids.to_vec(), add }).map(drop)
    }

    fn copy(&mut self, uids: &[u32], dest: &str) -> Result<Landed, ServerError> {
        let (account, from, to) = (self.account.clone(), self.folder(), dest.to_owned());
        let said = format!("COPY {uids:?} from {from} to {to}");
        self.doing("COPY", said, &Doing::Copy { account, from, uids: uids.to_vec(), to })
    }

    fn uid_move(&mut self, uids: &[u32], dest: &str) -> Result<Landed, ServerError> {
        let (account, from, to) = (self.account.clone(), self.folder(), dest.to_owned());
        let said = format!("MOVE {uids:?} from {from} to {to}");
        self.doing("MOVE", said, &Doing::Move { account, from, uids: uids.to_vec(), to })
    }

    fn expunge(&mut self, uids: &[u32]) -> Result<(), ServerError> {
        let (account, folder) = (self.account.clone(), self.folder());
        let said = format!("EXPUNGE {uids:?} in {folder}");
        if !self.server.offers("UIDPLUS") {
            // Nothing there expunges one message alone.
            return self.answered("EXPUNGE", said).and(Err(ServerError::Refused("error")));
        }
        self.doing("EXPUNGE", said, &Doing::Expunge { account, folder, uids: uids.to_vec() }).map(drop)
    }

    fn append(&mut self, _: &str, _: &[u8], _: &[&str], _: Option<&str>) -> Result<Option<u32>, ServerError> {
        Err(ServerError::Refused("error"))
    }

    fn shutdown(&mut self) {}
}

impl MailServers for Server {
    fn open(&self, account: &str, _timeout_seconds: u64) -> Result<Box<dyn MailServer>, ServerError> {
        let session = Session { server: self.clone(), account: account.to_owned(), selected: None };
        session.answered("LOGIN", format!("LOGIN {account}")).map_err(|failed| match failed {
            // A server that refuses a login may take the next.
            ServerError::Refused(_) => ServerError::Unreachable("LoginRefused"),
            other => other,
        })?;
        let mut mail = self.mail();
        if mail.mute.contains(account) {
            mail.waiting += 1;
            self.0.1.notify_all();
            let mut mail = self.0.1.wait_while(mail, |m| m.mute.contains(account)).unwrap();
            mail.waiting -= 1;
            return Err(ServerError::SILENCE);
        }
        Ok(Box::new(session))
    }
}

// ── the rest of the world ──

#[derive(Debug)]
struct Open;

impl Outside for Open {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

/// A clock a test moves on, in whole seconds.
#[derive(Debug)]
struct Seconds(AtomicI64);

impl Clock for Seconds {
    fn now(&self) -> Moment {
        Moment::from_micros(self.0.load(Ordering::SeqCst) * 1_000_000)
    }
}

#[derive(Debug)]
struct Accounts;

impl MoveAccounts for Accounts {
    fn move_account(&self, email: &str) -> Result<Option<MoveAccount>, Fault> {
        let provider = Provider::of_kind(match email {
            PROTON => "proton",
            GMAIL => "gmail",
            _ => "imap",
        });
        let trash = if email == GMAIL { "[Gmail]/Trash" } else { "Trash" };
        let account = MoveAccount { email: email.to_owned(), trash: trash.to_owned(), provider };
        Ok((email != GONE).then_some(account))
    }

    fn emails(&self) -> Result<Vec<String>, Fault> {
        Ok(vec![ADA.to_owned(), BEA.to_owned()])
    }
}

impl mm_mailbox::ports::Accounts for Accounts {
    fn known(&self, _account: &str) -> Result<bool, Fault> {
        Ok(true)
    }
}

/// No one lists the folders for a rail: what each is here is what its name says.
#[derive(Debug)]
struct NoRail;

impl MailSessions for NoRail {
    fn open(&self, _account: &str) -> Result<Box<dyn MailSession>, SessionError> {
        Err(SessionError::Unreachable("NoRail"))
    }
}

impl SyncAccounts for Accounts {
    fn sync_account(&self, account: &str) -> Result<Option<SyncAccount>, Fault> {
        Ok(Some(SyncAccount { email: account.to_owned(), kind: "imap".to_owned(), gmail_threads: false }))
    }
}

#[derive(Debug)]
struct AllKept;

impl Classifier for AllKept {
    fn classify(&self, messages: &[Envelope<'_>]) -> Result<Vec<Verdict>, Fault> {
        let kept = Verdict { bucket: "PEOPLE".to_owned(), reason: String::new(), is_junk: false };
        Ok(messages.iter().map(|_| kept.clone()).collect())
    }
}

#[derive(Debug, Default)]
struct Said(Mutex<Vec<MailboxEvent>>);

impl Events for Said {
    fn publish(&self, event: MailboxEvent) {
        self.0.lock().unwrap().push(event);
    }
}

#[derive(Debug, Default)]
struct Counted(AtomicU64);

impl Tokens for Counted {
    fn hex(&self, bytes: usize) -> String {
        format!("{:0width$x}", self.0.fetch_add(1, Ordering::SeqCst), width = bytes * 2)
    }
}

#[derive(Debug, Default)]
struct NoSyncs;

impl FolderSyncs for NoSyncs {
    fn on_open(&self, _account: &str, _folder: &str) -> Result<Opened, Fault> {
        Ok(Opened::Done)
    }

    fn scanning_first(&self, _account: &str, _folder: &str) -> Result<bool, Fault> {
        Ok(false)
    }

    fn read_again(&self, _account: &str, _folder: &str, _message_ids: &[String]) {}

    fn catch_up(&self, _account: &str, _folder: &str) {}
}

/// The program's gates, and how each job asked for one: its priority, and how long it left it to others first.
#[derive(Debug, Default)]
pub struct Gated {
    gates: AccountGates,
    asked: Mutex<Vec<(Priority, Duration)>>,
}

impl Gated {
    pub fn asked(&self) -> Vec<(Priority, Duration)> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

impl Gates for Gated {
    fn run(&self, account: &str, priority: Priority, wait: Wait, job: &mut dyn FnMut()) -> Result<(), Refused> {
        self.asked.lock().unwrap().push((priority, Duration::ZERO));
        self.gates.run(account, priority, wait, job)
    }

    fn run_yielding(
        &self,
        account: &str,
        priority: Priority,
        wait: Wait,
        first: Duration,
        job: &mut dyn FnMut(),
    ) -> Result<(), Refused> {
        self.asked.lock().unwrap().push((priority, first));
        self.gates.run_yielding(account, priority, wait, first, job)
    }

    fn held(&self, account: &str) -> bool {
        self.gates.held(account)
    }
}

pub struct World {
    pub server: Server,
    pub database: Arc<Database>,
    pub gates: Arc<Gated>,
    pub commands: Arc<MailCommands>,
    pub undo: Undo,
    pub ingest: Arc<Ingest>,
    clock: Arc<Seconds>,
    said: Arc<Said>,
    /// The database's folder, which goes with the world.
    _dir: tempfile::TempDir,
}

/// A row of the lists: its folder, its UID, whether it is read and starred, and the change that hides it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub pk: i64,
    pub folder: String,
    pub uid: i64,
    pub words: String,
    pub seen: bool,
    pub flagged: bool,
    pub hidden: Option<i64>,
}

fn database(dir: &Path) -> Arc<Database> {
    let path = dir.join("mailmind.db");
    Arc::new(Database::new(path, DbKey::from_bytes([0x5e; 32]), Arc::new(Open)))
}

impl World {
    /// Servers that offer these (`MOVE`, `UIDPLUS`, `CONDSTORE`), and an empty store.
    pub fn new(offers: &[&'static str]) -> World {
        World::started(offers, false)
    }

    /// The same, in a process that only reads.
    pub fn reading_only(offers: &[&'static str]) -> World {
        World::started(offers, true)
    }

    fn started(offers: &[&'static str], read_only: bool) -> World {
        // The database made once, since each world copies it.
        static MADE: OnceLock<Vec<u8>> = OnceLock::new();
        let clock = Arc::new(Seconds(AtomicI64::new(NOW)));
        let made = MADE.get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            database(dir.path()).ready(&*clock).unwrap();
            std::fs::read(dir.path().join("mailmind.db")).unwrap()
        });
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mailmind.db"), made).unwrap();
        let database = database(dir.path());
        let server = Server::default();
        server.mail().offers = offers.iter().copied().collect();
        let (gates, said) = (Arc::new(Gated::default()), Arc::new(Said::default()));
        let commands = Arc::new(MailCommands::new(CommandParts {
            store: database.clone(),
            accounts: Arc::new(Accounts),
            server: ServerOps::new(Arc::new(server.clone()), read_only),
            folders: Arc::new(Folders::new(Arc::new(Accounts), Arc::new(NoRail), database.clone(), clock.clone())),
            gates: gates.clone(),
            clock: clock.clone(),
            events: said.clone(),
            tokens: Arc::new(Counted::default()),
            read_only,
        }));
        let ingest = Arc::new(Ingest::new(
            Arc::new(Accounts),
            Arc::new(server.clone()),
            database.clone(),
            Arc::new(AllKept),
            said.clone(),
            clock.clone(),
        ));
        let reads_back = Arc::new(ReadsBack::new(ingest.clone(), Arc::new(NoSyncs)));
        let reversals = Arc::new(Reversals::new(commands.clone(), reads_back));
        let undo = Undo::new(database.clone(), gates.clone(), clock.clone(), said.clone(), vec![reversals]);
        World { server, database, gates, commands, undo, ingest, clock, said, _dir: dir }
    }

    /// The database as it stands, no block of it open: what a process that ended now would leave.
    pub fn left(&self) -> Vec<u8> {
        std::fs::read(self._dir.path().join("mailmind.db")).unwrap()
    }

    /// The process ended as it had `left` the database, and starts again: what was running goes back to the queue.
    pub fn starts_again(&self, left: &[u8]) {
        for beside in ["mailmind.db-wal", "mailmind.db-shm"] {
            let _ = std::fs::remove_file(self._dir.path().join(beside));
        }
        std::fs::write(self._dir.path().join("mailmind.db"), left).unwrap();
        mm_mailbox::workers::Queue::recover(&*self.commands).unwrap();
    }

    /// The clock moves by this many seconds.
    pub fn later(&self, seconds: i64) {
        self.clock.0.fetch_add(seconds, Ordering::SeqCst);
    }

    pub fn now(&self) -> i64 {
        self.clock.now().whole_seconds()
    }

    /// What the clients were told since this was last asked.
    pub fn said(&self) -> Vec<MailboxEvent> {
        std::mem::take(&mut *self.said.0.lock().unwrap())
    }

    pub fn sync(&self, account: &str, folders: &[&str]) {
        for folder in folders {
            self.ingest.sync_folder(account, folder, false, None).unwrap();
        }
    }

    /// What a reconcile leaves of `folder`: a row its server no longer has goes, and one flagged \Deleted there.
    pub fn reconcile(&self, account: &str, folder: &str) {
        let gone = "\\Deleted".to_owned();
        let live: Vec<u32> = (self.server.all(account).into_iter())
            .filter(|(f, _, _, flags)| f == folder && !flags.contains(&gone))
            .map(|(_, uid, _, _)| uid)
            .collect();
        command_ports::write(&*self.database, |tx| {
            let stored = tx.stored_uids(account, folder)?;
            tx.prune(account, folder, &live, &stored, NOW)
        })
        .unwrap();
    }

    /// Every row of `account`'s mail, oldest first.
    pub fn rows(&self, account: &str) -> Vec<Row> {
        self.database
            .read(|c| {
                c.prepare(
                    "SELECT pk, folder, uid, subject, seen, flagged, pending_removal FROM messages WHERE account=? \
                     ORDER BY pk",
                )?
                .query_map([account], |r| {
                    Ok(Row {
                        pk: r.get(0)?,
                        folder: r.get(1)?,
                        uid: r.get(2)?,
                        words: r.get(3)?,
                        seen: r.get(4)?,
                        flagged: r.get(5)?,
                        hidden: r.get(6)?,
                    })
                })?
                .collect()
            })
            .unwrap()
    }

    /// Each row of `folder`: its UID, the words it shows, and the Message-ID it holds.
    pub fn stored(&self, account: &str, folder: &str) -> Vec<(i64, String, String)> {
        self.database
            .read(|c| {
                c.prepare("SELECT uid, subject, message_id FROM messages WHERE account=? AND folder=? ORDER BY uid")?
                    .query_map([account, folder], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect()
            })
            .unwrap()
    }

    /// The rows of the message of these words.
    pub fn shown(&self, account: &str, words: &str) -> Vec<Row> {
        self.rows(account).into_iter().filter(|row| row.words == words).collect()
    }

    /// Its only row.
    pub fn row(&self, account: &str, words: &str) -> Row {
        let shown = self.shown(account, words);
        let [row] = &shown[..] else { panic!("'{words}' is shown as {shown:?}") };
        row.clone()
    }

    pub fn read<T>(&self, what: impl FnOnce(&dyn Tx) -> Result<T, Fault>) -> T {
        command_ports::read(&*self.database, what).unwrap()
    }

    pub fn command(&self, id: i64) -> Option<Command> {
        self.read(|tx| tx.command(id))
    }

    /// (id, kind, state) of each change, oldest first.
    pub fn queue(&self) -> Vec<(i64, String, String)> {
        self.database
            .read(|c| {
                c.prepare("SELECT id, kind, state FROM mail_commands ORDER BY id")?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect()
            })
            .unwrap()
    }

    /// The message at `pk` filed as a person files it, `to` a folder for a move, its Undo under `group`: accepted, its
    /// try to come. None where it is on its way out already.
    pub fn files(&self, kind: &str, pk: i64, to: Option<&str>, group: &str) -> Option<Accepted> {
        self.files_each(kind, &[pk], to, group).pop()
    }

    /// The same of the messages at `pks`, filed with one command.
    pub fn files_each(&self, kind: &str, pks: &[i64], to: Option<&str>, group: &str) -> Vec<Accepted> {
        command_ports::write(&*self.database, |tx| {
            let accepts = |pk: &i64| self.commands.accept_move_within(tx, kind, *pk, None, to).transpose();
            let accepted = pks.iter().filter_map(accepts).collect::<Result<Vec<_>, _>>()?;
            let back: Vec<_> = accepted.iter().map(|one| one.reversal.clone().unwrap()).collect();
            undo::push(tx, &back, group, self.clock.now())?;
            Ok(accepted)
        })
        .unwrap()
    }

    /// The message of these words archived, or trashed.
    pub fn file(&self, kind: &str, words: &str, group: &str) -> Accepted {
        self.files(kind, self.row(ADA, words).pk, None, group).unwrap()
    }

    /// The message at `pk` marked as a person marks it: accepted, its try to come.
    pub fn marks(&self, pk: i64, flag: &str, on: bool) -> Option<Accepted> {
        self.marks_by(By::Request, pk, flag, on)
    }

    pub fn marks_by(&self, by: By, pk: i64, flag: &str, on: bool) -> Option<Accepted> {
        command_ports::write(&*self.database, |tx| self.commands.accept_flags_within(tx, pk, &[(flag, on)], by))
            .unwrap()
    }

    pub fn mark(&self, words: &str, flag: &str, on: bool) -> Accepted {
        self.marks(self.row(ADA, words).pk, flag, on).unwrap()
    }

    /// Its try after the answer.
    pub fn tries(&self, accepted: &Accepted) -> Outcome {
        self.commands.submit_after_answer(accepted, Duration::ZERO).unwrap()
    }

    /// The tries after the answer of what one command filed, as `Filing::try_accepted` runs them: moves alike together,
    /// then each alone that can't go so. What each came to, by its change.
    pub fn tries_together(&self, accepted: &[Accepted]) -> CameTo {
        let rows: Vec<&Command> = accepted.iter().filter_map(|one| one.claimed.as_ref()).collect();
        let mut came_to = CameTo::new();
        for run in command::runs(rows.iter().copied()) {
            let run: Vec<&Command> = rows.iter().copied().filter(|row| run.contains(&row.id)).collect();
            came_to.extend(self.commands.submit_together(&run, Told::Later, Duration::ZERO).unwrap());
        }
        for one in accepted {
            came_to.entry(number(one)).or_insert_with(|| self.tries(one));
        }
        came_to
    }

    pub fn undone(&self, group: &str) -> Result<Undone, Failure> {
        self.undo.undo_group(group)
    }

    /// The tray's Discard, on the account's gate as `Filing::pending_discard` runs it.
    pub fn discards(&self, account: &str, id: i64) -> Result<Option<TakenBack>, Failure> {
        on_gate(&*self.gates, account, Priority::Interactive, Wait::Ever, || self.commands.discard(id)).unwrap()
    }

    /// One pass of the worker's.
    pub fn passes(&self) {
        self.commands.drain().unwrap();
    }
}

/// Ada's mail read in: the Inbox holds a message of each Message-ID, "INBOX 1" the first, and every other folder one of
/// its own.
pub fn holding(offers: &[&'static str], inbox: &[&str]) -> World {
    let w = World::new(offers);
    w.server.holds(ADA, "INBOX", inbox);
    for folder in &FOLDERS[1..] {
        w.server.holds(ADA, folder, &[&format!("<kept-{folder}@example.test>")]);
    }
    w.sync(ADA, &FOLDERS);
    w.server.heard();
    w
}

/// The number of the command a change is.
pub fn number(accepted: &Accepted) -> i64 {
    accepted.claimed.as_ref().expect("claimed for its try").id
}

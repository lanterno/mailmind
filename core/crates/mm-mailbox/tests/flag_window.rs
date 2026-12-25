//! A sync of a folder on a server that keeps no mod-sequences (as Proton Bridge): it reads the flags of the newest
//! stored and of a window of older mail (`Ingest::refresh_flags`), against a store that keeps a folder's rows in memory
//! and a server that holds each message's flags. Every address is fictional.

#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use mm_content::mime::Fields;
use mm_kernel::errors::Fault;
use mm_kernel::seams::{Clock, Moment};
use mm_mailbox::ingest::Ingest;
use mm_mailbox::ports::{MailSession, SessionError};
use mm_mailbox::roles::Folder;
use mm_mailbox::session::{Headers, Landed, MailServer, MailServers, Search, Selected, ServerError};
use mm_mailbox::sync_plan::Scan;
use mm_mailbox::sync_ports::{
    Classifier, Envelope, Events, FlagRow, FolderState, Incoming, MailboxEvent, Place, Stored, SyncAccount,
    SyncAccounts, SyncStore, Verdict,
};

const ADA: &str = "ada@example.test";
const INBOX: &str = "INBOX";
const UNSEEN: [i64; 5] = [0; 5];
const SEEN: [i64; 5] = [1, 0, 0, 0, 0];

/// Ada's Inbox as stored and as her server holds it, and what the sync asked and said.
#[derive(Debug, Default)]
struct Mail {
    /// Each stored row's flags, by UID.
    stored: BTreeMap<u32, [i64; 5]>,
    /// The flags the server holds, by UID: a UID it doesn't name has none.
    server: BTreeMap<u32, Vec<String>>,
    /// A flag read naming any of these UIDs is refused (NO).
    refused: BTreeSet<u32>,
    /// The Message-IDs with a flag change still on its way to the server.
    waiting: HashSet<String>,
    /// A UID a person marks read just before the window of older mail is read: its row and its queued change, in
    /// one transaction, as `marks::queue` writes them.
    marked_meanwhile: Option<u32>,
    /// Each flag read's UIDs, in turn.
    asked: Vec<Vec<u32>>,
    /// How many rows each `FlagsChanged` said changed.
    changed: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
struct World(Arc<Mutex<Mail>>);

impl World {
    /// `count` messages stored, UIDs 1 to `count`, none of them read here or on the server.
    fn with(count: u32) -> World {
        let world = World::default();
        world.mail().stored = (1..=count).map(|uid| (uid, UNSEEN)).collect();
        world
    }

    fn mail(&self) -> MutexGuard<'_, Mail> {
        self.0.lock().unwrap()
    }

    fn ingest(&self) -> Ingest {
        let world = Arc::new(self.clone());
        Ingest::new(world.clone(), world.clone(), world.clone(), world.clone(), world.clone(), world)
    }

    fn read_elsewhere(&self, uid: u32) {
        self.mail().server.insert(uid, vec!["\\Seen".to_owned()]);
    }

    fn stored(&self, uid: u32) -> [i64; 5] {
        self.mail().stored[&uid]
    }

    /// The lowest UID each sync's flag reads named, and how many they named.
    fn reads(&self) -> (u32, usize) {
        let asked = std::mem::take(&mut self.mail().asked);
        (asked.iter().flatten().copied().min().unwrap_or(0), asked.iter().map(Vec::len).sum())
    }
}

fn message_id(uid: u32) -> String {
    format!("<note-{uid}@example.test>")
}

fn row(uid: u32, flags: [i64; 5]) -> FlagRow {
    FlagRow { pk: i64::from(uid), uid, message_id: message_id(uid), pending_removal: false, flags }
}

impl Clock for World {
    fn now(&self) -> Moment {
        Moment::from_micros(1_793_620_800_000_000)
    }
}

impl SyncAccounts for World {
    fn sync_account(&self, account: &str) -> Result<Option<SyncAccount>, Fault> {
        Ok(Some(SyncAccount { email: account.to_owned(), kind: "imap".to_owned(), gmail_threads: false }))
    }
}

impl Classifier for World {
    fn classify(&self, _: &[Envelope<'_>]) -> Result<Vec<Verdict>, Fault> {
        unreachable!("no new mail")
    }
}

impl Events for World {
    fn publish(&self, event: MailboxEvent) {
        if let MailboxEvent::FlagsChanged { changed, .. } = event {
            self.mail().changed.push(changed);
        }
    }
}

/// The folder read whole before, up to its newest UID: a sync finds nothing new and reads the stored mail's flags.
impl SyncStore for World {
    fn folder_state(&self, _: &str, _: &str) -> Result<FolderState, Fault> {
        let watermark = self.mail().stored.keys().max().copied().map_or(0, i64::from);
        Ok(FolderState { uidvalidity: Some(1), watermark, modseq: None, scan: Scan::Whole })
    }
    fn reset_folder(&self, _: &str, _: &str, _: i64) -> Result<(), Fault> {
        unreachable!()
    }
    fn set_uidvalidity(&self, _: &str, _: &str, _: u32) -> Result<(), Fault> {
        Ok(())
    }
    fn store_copies(&self, _: &SyncAccount, _: &str, _: &[Incoming]) -> Result<Vec<Stored>, Fault> {
        unreachable!()
    }
    fn store_step(
        &self,
        _: &SyncAccount,
        _: &str,
        messages: &[Incoming],
        _: &Place,
    ) -> Result<Option<Vec<Stored>>, Fault> {
        assert!(messages.is_empty(), "no new mail");
        Ok(Some(Vec::new()))
    }
    fn reading_older(&self) -> Result<Vec<(String, String, u32)>, Fault> {
        Ok(Vec::new())
    }
    fn flag_rows(
        &self,
        _: &str,
        _: &str,
        uids: Option<&[u32]>,
        newest: usize,
    ) -> Result<(Vec<FlagRow>, HashSet<String>), Fault> {
        assert!(uids.is_none(), "a server without mod-sequences says nothing of what changed");
        let mail = self.mail();
        let rows = mail.stored.iter().rev().take(newest).map(|(uid, flags)| row(*uid, *flags)).collect();
        Ok((rows, mail.waiting.clone()))
    }
    fn flag_rows_below(
        &self,
        _: &str,
        _: &str,
        below: u32,
        count: usize,
    ) -> Result<(Vec<FlagRow>, HashSet<String>), Fault> {
        let mut mail = self.mail();
        if let Some(uid) = mail.marked_meanwhile.take() {
            mail.stored.insert(uid, SEEN);
            mail.waiting.insert(message_id(uid));
        }
        let rows = mail.stored.range(..below).rev().take(count).map(|(uid, flags)| row(*uid, *flags)).collect();
        Ok((rows, mail.waiting.clone()))
    }
    fn write_flags(&self, _: &str, _: &str, changed: &[(FlagRow, [i64; 5])], _: Option<u64>) -> Result<usize, Fault> {
        let mut mail = self.mail();
        let mut count = 0;
        for (was, new) in changed {
            let held = mail.stored.get_mut(&was.uid).unwrap();
            if *held == was.flags {
                *held = *new;
                count += 1;
            }
        }
        Ok(count)
    }
    fn settle(&self, _: &str, _: &str, _: Option<u64>, _: &[i64], _: &str, _: bool) -> Result<(), Fault> {
        Ok(())
    }
    fn is_known(&self, _: &str, _: &Fields, _: Option<&str>) -> Result<bool, Fault> {
        unreachable!()
    }
    fn queue_filtered(&self, _: i64, _: &[(&'static str, bool)], _: &str) -> Result<bool, Fault> {
        unreachable!()
    }
}

/// Ada's server, with no CONDSTORE.
struct Server(World);

impl MailSession for Server {
    fn folders(&mut self) -> Result<Vec<Folder>, SessionError> {
        Ok(Vec::new())
    }
    fn status(&mut self, _: &str) -> Result<(i64, i64), SessionError> {
        Ok((0, 0))
    }
    fn logout(&mut self) {}
}

impl MailServer for Server {
    fn capabilities(&self) -> Vec<String> {
        Vec::new()
    }
    fn select(&mut self, _: &str, _: bool) -> Result<Selected, ServerError> {
        let exists = u32::try_from(self.0.mail().stored.len()).unwrap();
        Ok(Selected { exists, uidvalidity: Some(1), uidnext: Some(exists + 1), highest_modseq: None })
    }
    fn search(&mut self, _: Search<'_>) -> Result<Vec<u32>, ServerError> {
        Ok(Vec::new())
    }
    fn flags(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, Vec<String>>, ServerError> {
        let mut mail = self.0.mail();
        mail.asked.push(uids.to_vec());
        if uids.iter().any(|uid| mail.refused.contains(uid)) {
            return Err(ServerError::Refused("NO"));
        }
        Ok(uids.iter().map(|uid| (*uid, mail.server.get(uid).cloned().unwrap_or_default())).collect())
    }
    fn enable_condstore(&mut self) -> Result<bool, ServerError> {
        Ok(false)
    }
    fn headers(&mut self, _: &[u32], _: &[&str], _: bool) -> Result<Vec<Headers>, ServerError> {
        unreachable!("no new mail")
    }
    fn body(&mut self, _: u32) -> Result<Option<Vec<u8>>, ServerError> {
        unreachable!()
    }
    fn arrivals(&mut self, _: &[u32]) -> Result<BTreeMap<u32, i64>, ServerError> {
        unreachable!()
    }
    fn store_flags(&mut self, _: &[u32], _: bool, _: &[&str]) -> Result<(), ServerError> {
        unreachable!()
    }
    fn store_labels(&mut self, _: &[u32], _: bool, _: &[&str]) -> Result<(), ServerError> {
        unreachable!()
    }
    fn copy(&mut self, _: &[u32], _: &str) -> Result<Landed, ServerError> {
        unreachable!()
    }
    fn uid_move(&mut self, _: &[u32], _: &str) -> Result<Landed, ServerError> {
        unreachable!()
    }
    fn expunge(&mut self, _: &[u32]) -> Result<(), ServerError> {
        unreachable!()
    }
    fn append(&mut self, _: &str, _: &[u8], _: &[&str], _: Option<&str>) -> Result<Option<u32>, ServerError> {
        unreachable!()
    }
    fn shutdown(&mut self) {}
}

impl MailServers for World {
    fn open(&self, _: &str, _: u64) -> Result<Box<dyn MailServer>, ServerError> {
        Ok(Box::new(Server(self.clone())))
    }
}

fn sync(ingest: &Ingest) {
    ingest.sync_folder(ADA, INBOX, false, None).unwrap();
}

#[test]
fn a_mark_a_person_changed_as_the_window_was_read_keeps_till_its_change_reaches_the_server() {
    // The newest 500 read, Ada marks an older message read before the window below them is: its row says read, its
    // change is queued, and the server, not told yet, still holds it unread. The sync leaves it read.
    let world = World::with(600);
    world.mail().marked_meanwhile = Some(50);
    sync(&world.ingest());
    assert_eq!(world.stored(50), SEEN);
    assert!(world.mail().changed.is_empty());
}

#[test]
fn the_window_moves_down_the_folder_a_sync_at_a_time_and_starts_again_at_the_top_past_the_oldest() {
    // 3,000 stored: the newest 500 are read every sync, and a window of 2,000 below them. Another client reads the
    // tenth message, below the first window: the first sync doesn't reach it, the second does, and the third, the
    // oldest passed, reads from just below the newest again.
    let world = World::with(3_000);
    let ingest = world.ingest();
    world.read_elsewhere(10);
    sync(&ingest);
    assert_eq!(world.reads(), (501, 2_500));
    assert_eq!(world.stored(10), UNSEEN);
    sync(&ingest);
    assert_eq!(world.reads(), (1, 1_000));
    assert_eq!(world.stored(10), SEEN);
    world.read_elsewhere(600);
    sync(&ingest);
    assert_eq!(world.reads(), (501, 2_500));
    assert_eq!(world.stored(600), SEEN);
    assert_eq!(world.mail().changed, [1, 1]);
}

#[test]
fn a_folder_no_bigger_than_the_newest_read_has_no_window() {
    let world = World::with(400);
    world.read_elsewhere(1);
    sync(&world.ingest());
    assert_eq!(world.reads(), (1, 400));
    assert_eq!(world.stored(1), SEEN);
}

#[test]
fn a_batch_of_the_window_the_server_refuses_holds_back_neither_the_newest_nor_the_rest() {
    // The server can no longer read message 1,200 and refuses any flag read that names it: the 500 of the window's
    // read that hold it are passed over, the newest and the window's other batches are read, and the next sync goes
    // on below the window, not back to the refused batch.
    let world = World::with(3_000);
    let ingest = world.ingest();
    world.mail().refused.insert(1_200);
    for uid in [2_900, 1_100, 700] {
        world.read_elsewhere(uid);
    }
    sync(&ingest);
    assert_eq!([2_900, 1_100, 700].map(|uid| world.stored(uid)), [SEEN, UNSEEN, SEEN]);
    assert_eq!(world.mail().changed, [2]);
    world.reads();
    sync(&ingest);
    assert_eq!(world.reads(), (1, 1_000));
}

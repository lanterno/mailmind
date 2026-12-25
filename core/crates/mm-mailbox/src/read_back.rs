//! Mail put back on its server, by an Undo or a Discard, read again where it is: the server gave it a UID of its own,
//! and a sync that goes by its watermark would miss one it used again.

use std::collections::BTreeMap;
use std::sync::Arc;

use mm_kernel::log;

use crate::commands::{TakenBack, ToRead};
use crate::ingest::{Ingest, SyncError};
use crate::ports::FolderSyncs;

#[derive(Debug)]
pub struct ReadsBack {
    ingest: Arc<Ingest>,
    /// What reads a folder again in the background.
    syncs: Arc<dyn FolderSyncs>,
}

impl ReadsBack {
    pub fn new(ingest: Arc<Ingest>, syncs: Arc<dyn FolderSyncs>) -> ReadsBack {
        ReadsBack { ingest, syncs }
    }

    /// Read again the messages of changes taken back, where they are to be, those of one folder on one session. Of one
    /// whose row here followed it, only what its server says of it is read.
    pub fn taken_back(&self, backs: impl IntoIterator<Item = TakenBack>) {
        let mut places: BTreeMap<(String, String), Vec<ToRead>> = BTreeMap::new();
        for read in backs.into_iter().filter_map(|back| back.to_read) {
            places.entry((read.account.clone(), read.folder.clone())).or_default().push(read);
        }
        let names = |of: Vec<ToRead>| of.into_iter().map(|read| read.message_id).collect::<Vec<_>>();
        for ((account, folder), messages) in places {
            let (followed, rowless): (Vec<_>, Vec<_>) = messages.into_iter().partition(|read| read.row_at.is_some());
            let uids: Vec<u32> = followed.iter().filter_map(|read| read.row_at).collect();
            if !uids.is_empty() {
                let read = self.ingest.ingest_followed(&account, &folder, &uids);
                self.or_in_the_background(&account, &folder, &names(followed), read);
            }
            self.read(&account, &folder, &names(rowless));
        }
    }

    /// Read each of `message_ids` again in `folder`, on one session. Where they weren't all read, they are read in the
    /// background once more, so what is back on the server still comes to the lists.
    pub fn read(&self, account: &str, folder: &str, message_ids: &[String]) {
        let mut asked: Vec<String> = message_ids.iter().filter(|mid| !mid.is_empty()).cloned().collect();
        asked.sort_unstable();
        asked.dedup();
        if asked.is_empty() {
            return;
        }
        let read = self.ingest.ingest_messages(account, folder, &asked);
        self.or_in_the_background(account, folder, &asked, read);
    }

    fn or_in_the_background(&self, account: &str, folder: &str, asked: &[String], read: Result<usize, SyncError>) {
        if let Err(error) = &read {
            log::warning("undo", "reading a message put back", &[], Some(error.class()));
        }
        if read.unwrap_or(0) < asked.len() {
            self.syncs.read_again(account, folder, asked);
        }
    }
}

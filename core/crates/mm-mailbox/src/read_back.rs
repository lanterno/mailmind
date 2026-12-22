//! Mail put back on its server, by an Undo or a Discard, read again where it is: the server gave it a UID of its own,
//! and a sync that goes by its watermark would miss one it used again.

use std::sync::Arc;

use mm_kernel::log;

use crate::commands::{TakenBack, ToRead};
use crate::ingest::Ingest;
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

    /// Read again the message of a change taken back, where it is to be.
    pub fn taken_back(&self, back: TakenBack) {
        if let Some(ToRead { account, folder, message_id }) = back.to_read {
            self.read(&account, &folder, &[message_id]);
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
        if let Err(error) = &read {
            log::warning("undo", "reading a message put back", &[], Some(error.class()));
        }
        if read.unwrap_or(0) < asked.len() {
            self.syncs.read_again(account, folder, &asked);
        }
    }
}

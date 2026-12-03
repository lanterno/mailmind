//! The senders whose images load without asking, as the `image_senders` document
//! (`mailmind.mailbox.adapters.image_senders_store`): a row of `documents` (migration 48) as
//! `mailmind.platform.db.documents` reads and writes one, holding the list of their addresses, in lowercase and in
//! order.

use std::sync::Arc;

use mm_kernel::errors::Fault;
use mm_kernel::seams::Clock;
use mm_kernel::when;
use mm_mailbox::ports::ImageSendersStore;
use rusqlite::Connection;
use serde_json::Value;

use crate::blocks;
use crate::db::Database;

const IMAGE_SENDERS: &str = "image_senders";

/// The image_senders document, written at the time `clock` tells.
#[derive(Debug)]
pub struct ImageSendersDocument {
    database: Arc<Database>,
    clock: Arc<dyn Clock>,
}

impl ImageSendersDocument {
    pub fn new(database: Arc<Database>, clock: Arc<dyn Clock>) -> ImageSendersDocument {
        ImageSendersDocument { database, clock }
    }
}

impl ImageSendersStore for ImageSendersDocument {
    fn read(&self) -> Result<Option<Value>, Fault> {
        self.database.read(parsed)
    }

    fn change(&self, change: &mut dyn FnMut(Option<Value>) -> Option<Value>) -> Result<(), Fault> {
        let now = when::iso(self.clock.now());
        self.database.write(|c| match change(parsed(c)?) {
            Some(value) => blocks::write_document(c, IMAGE_SENDERS, &value, &now),
            None => Ok(()),
        })
    }
}

/// What the document holds, as JSON parses it: None when there is none yet, or its text won't parse.
fn parsed(c: &Connection) -> rusqlite::Result<Option<Value>> {
    Ok(blocks::document_text(c, IMAGE_SENDERS)?.and_then(|body| serde_json::from_str(&body).ok()))
}

//! The messages a program marks over MCP, marked as a person's own click marks one: shown at once, and queued for the
//! mail server (`mm_mailbox::commands`), which has it whenever it can be reached.

use std::fmt;
use std::sync::Arc;

use mm_kernel::errors::Failure;
use mm_mailbox::filing::Filing;
use mm_mcp::ports::{Mark, MarkBox, StoredMail};
use mm_store::Database;

pub(crate) struct ProgramMarks {
    pub filing: Arc<Filing>,
    pub database: Arc<Database>,
}

impl fmt::Debug for ProgramMarks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProgramMarks(..)")
    }
}

impl MarkBox for ProgramMarks {
    fn mark(&self, marks: &[Mark]) -> Result<(), Failure> {
        let mut changes = Vec::new();
        for mark in marks {
            // The copy its program was told of, which is the one the record is compared with later.
            let found = self.database.newest_copy(std::slice::from_ref(&mark.account), mark.message)?;
            let flags = [("seen", mark.read), ("flagged", mark.starred)];
            let flags = flags.into_iter().filter_map(|(name, on)| on.map(|on| (name, on))).collect();
            changes.extend(found.map(|(pk, _)| (pk, flags)));
        }
        Ok(self.filing.queue_flags(&changes)?)
    }
}

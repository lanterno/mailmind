//! The messages a program files over MCP, moved as a person's own Archive or Move moves one: off the lists at once,
//! and queued for the mail server (`mm_mailbox::commands`), which has it whenever it can be reached. They are no part
//! of the person's Undo: what puts one back is made of its command, when the person asks for it.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use mm_kernel::errors::Failure;
use mm_mailbox::commands::MailCommands;
use mm_mailbox::filing::Filing;
use mm_mailbox::folders::Folders;
use mm_mailbox::undo::Undo;
use mm_mcp::ports::{Move, MoveBox, Target};

pub(crate) struct ProgramMoves {
    pub filing: Arc<Filing>,
    pub commands: Arc<MailCommands>,
    pub undo: Arc<Undo>,
    pub folders: Arc<Folders>,
}

impl fmt::Debug for ProgramMoves {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProgramMoves(..)")
    }
}

impl MoveBox for ProgramMoves {
    fn file(&self, moves: &[(&Move, String)], to: Target<'_>) -> Result<Vec<bool>, Failure> {
        let each: Vec<(i64, &str, &str)> =
            moves.iter().map(|(one, request)| (one.message, one.from.as_str(), request.as_str())).collect();
        let accounts: BTreeSet<&str> = moves.iter().map(|(one, _)| one.account.as_str()).collect();
        Ok(self.filing.queue_moves(&each, &accounts, to.map(|folder| folder.name.as_str()))?)
    }

    fn back(&self, commands: &[i64]) -> Result<usize, Failure> {
        let mut entries = Vec::with_capacity(commands.len());
        for id in commands {
            entries.extend(self.commands.reversal(*id)?);
        }
        let went = self.undo.reverse_apart(&entries).into_iter().filter(|went| *went).count();
        if went > 0 {
            // Messages came back, so the rail's badges are stale.
            self.folders.invalidate(None)?;
        }
        Ok(went)
    }
}

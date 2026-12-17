//! The drafts a program writes over MCP, saved as the composer saves the person's own (`Drafting`): kept here first, on
//! their server after, a reply quoting what it answers and the account's signature under what the program wrote.

use std::fmt;
use std::sync::Arc;

use mm_accounts::Directory;
use mm_compose::composing::Composition;
use mm_compose::drafting::Drafting;
use mm_compose::sending_ports;
use mm_kernel::errors::{Failure, Fault, Problem};
use mm_mcp::ports::{DraftBox, DraftNow, Letter, Saved};
use mm_store::Database;

pub(crate) struct ProgramDrafts {
    pub drafting: Arc<Drafting>,
    pub database: Arc<Database>,
    pub directory: Arc<Directory>,
}

impl fmt::Debug for ProgramDrafts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProgramDrafts(..)")
    }
}

impl ProgramDrafts {
    /// What a program wrote with the account's signature under it, set apart as each composer sets it, which knows it
    /// again when the draft is opened.
    fn signed(&self, letter: &Letter) -> Result<String, Fault> {
        let faces = self.directory.faces()?;
        let own = faces.signatures.iter().find(|(email, _)| email.eq_ignore_ascii_case(&letter.account));
        let signature = own.map_or(faces.signature_default.as_str(), |(_, signature)| signature);
        let text = letter.text.trim_end();
        Ok(if signature.is_empty() { text.to_owned() } else { format!("{text}\n\n-- \n{signature}") })
    }
}

impl DraftBox for ProgramDrafts {
    fn save(&self, letter: &Letter, over: Option<&DraftNow>, key: &str) -> Result<Saved, Failure> {
        let original = match letter.answers {
            None => None,
            Some(answers) => {
                let found = sending_ports::read(&*self.database, |book| book.message_pk(answers))?;
                Some(found.ok_or_else(|| Problem::not_found("the message it answers is no longer there"))?)
            }
        };
        let saved = self.drafting.save(&Composition {
            account: Some(letter.account.clone()),
            mode: Some(if original.is_some() { "reply" } else { "new" }),
            to: letter.to.clone(),
            cc: letter.cc.clone(),
            subject: Some(letter.subject.clone()),
            text: Some(self.signed(letter)?),
            in_reply_to_pk: original,
            draft_id: over.map(|draft| draft.id),
            base_version: over.map(|draft| draft.version),
            idempotency_key: Some(key.to_owned()),
            ..Composition::default()
        })?;
        Ok(Saved {
            draft: saved["draft_id"].as_i64().ok_or(Fault::new("NoDraft"))?,
            on_server: saved["pushed"] == true,
        })
    }

    fn discard(&self, id: i64, version: i64) -> Result<(), Failure> {
        self.drafting.discard_as_seen(id, version)
    }
}

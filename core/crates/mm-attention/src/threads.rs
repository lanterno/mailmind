//! Which conversations a request's rows are in.

use std::collections::HashSet;
use std::sync::Arc;

use mm_kernel::errors::{Failure, Problem};
use mm_kernel::{MailConversation, RowName};

use crate::ports::{Accounts, AttentionBook};

/// What rows are told where none of them names anything that is there.
pub const GONE: &str = "not found";

/// What a request's rows came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Taken {
    /// How many messages, or conversations, it was done to.
    pub count: usize,
    /// How many of the rows named nothing that is there any more.
    pub rows_failed: usize,
    /// Whether an Undo can take it back.
    pub undoable: bool,
}

/// The conversations rows are in, each once, in the rows' order; and how many of the rows are in none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conversations {
    pub found: Vec<MailConversation>,
    pub rows_failed: usize,
}

#[derive(Debug)]
pub struct Threads {
    book: Arc<dyn AttentionBook>,
    accounts: Arc<dyn Accounts>,
}

impl Threads {
    pub fn new(book: Arc<dyn AttentionBook>, accounts: Arc<dyn Accounts>) -> Threads {
        Threads { book, accounts }
    }

    /// The conversations `rows` are in (`AttentionBook::conversations`), those of an account the app doesn't use left
    /// out. Not found where that leaves none.
    pub fn of(&self, rows: &[RowName]) -> Result<Conversations, Failure> {
        let known: HashSet<String> = self.accounts.emails()?.into_iter().collect();
        let mut seen = HashSet::new();
        let mut of = Conversations::default();
        for conversation in self.book.conversations(rows)? {
            match conversation.filter(|it| known.contains(&it.account)) {
                Some(it) if seen.insert(it.clone()) => of.found.push(it),
                Some(_) => {}
                None => of.rows_failed += 1,
            }
        }
        if of.found.is_empty() { Err(Problem::not_found(GONE).into()) } else { Ok(of) }
    }
}

//! A mailbox that is only a store, answering the contract's calls for its lists: its database, and its folders'
//! messages read from it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use mm_kernel::Refusal;
use mm_store::{DbKey, Store};

use crate::list::{CloseView, FolderSync, MailList, OpenList, OpenedList, RowsShown, ShowRows, ViewAnswer};
use crate::row::MessageRow;
use crate::view::{ListView, RowSource};

/// One open database with no mail server behind it, so nothing changes its mail or its lists, and the lists its shell
/// has open, held as views under the numbers it gave them. A clone is another shell's session on the same database,
/// with no list open yet.
#[derive(Debug)]
pub struct Session {
    store: Arc<Mutex<Store>>,
    views: Mutex<Views>,
}

#[derive(Debug, Default)]
struct Views {
    last: u32,
    open: HashMap<u32, ListView<Stored>>,
}

impl Clone for Session {
    fn clone(&self) -> Session {
        Session { store: self.store.clone(), views: Mutex::default() }
    }
}

impl Session {
    /// Open the database at `database`, which must be there. The key comes from the platform's key store; the core
    /// never asks for it twice.
    pub fn open(database: &Path, key: &DbKey) -> Result<Session, Refusal> {
        Ok(Session::over(Store::open(database, key)?))
    }

    /// A session over a store already open, such as one in memory.
    pub fn over(store: Store) -> Session {
        Session { store: Arc::new(Mutex::new(store)), views: Mutex::default() }
    }

    /// Open a list as a view, its order taken as it stands. It lists a folder's messages, or every account's Inbox, one
    /// a row. Any other list is made by what a person did with their mail (put aside, searched for, were told of),
    /// which a store alone doesn't know. Nothing takes a row from one of its lists, so it keeps none for the reader.
    pub fn open_list(&self, OpenList { list, keep: _, shown }: OpenList) -> Result<OpenedList, Refusal> {
        let (account, folder) = match &list {
            MailList::Folder { account, folder, grouped: false, only: None } => {
                (Some(account.as_str()), folder.as_str())
            }
            MailList::Inboxes { grouped: false, only: None } => (None, "INBOX"),
            _ => return Err(Refusal::invalid("a store alone lists its folders' messages, one a row")),
        };
        let shown = few(shown)?;
        let order = lock(&self.store).list_order(account, folder)?;
        let total = u32::try_from(order.len()).unwrap_or(u32::MAX);
        let leaves_out = list.leaves_out();
        let (opened, batch) = ListView::open(total, Stored { order, store: self.store.clone() }, shown)?;
        let mut views = lock(&self.views);
        views.last += 1;
        let view = views.last;
        views.open.insert(view, opened);
        Ok(OpenedList { view, batch, sync: FolderSync::Done, counts: None, leaves_out })
    }

    /// The shell shows other rows of a view.
    pub fn show_rows(&self, ShowRows { view, shown }: ShowRows) -> Result<ViewAnswer, Refusal> {
        let batch = lock(&self.views).open.get_mut(&view).ok_or_else(gone)?.show(few(shown)?)?;
        Ok(ViewAnswer { batch, counts: None })
    }

    /// The shell no longer shows a view.
    pub fn close_view(&self, CloseView { view }: CloseView) -> Result<(), Refusal> {
        lock(&self.views).open.remove(&view).map(|_| ()).ok_or_else(gone)
    }
}

fn few(shown: RowsShown) -> Result<RowsShown, Refusal> {
    if shown.too_many() { Err(Refusal::invalid("show fewer rows at once")) } else { Ok(shown) }
}

fn gone() -> Refusal {
    Refusal::not_found("this view")
}

/// A list's rows as the store has them, in the order it took as the list opened.
#[derive(Debug)]
struct Stored {
    order: Vec<i64>,
    store: Arc<Mutex<Store>>,
}

impl RowSource for Stored {
    type Row = MessageRow;
    type Refused = Refusal;

    fn rows(&self, start: u32, end: u32) -> Result<Vec<MessageRow>, Refusal> {
        let pks = self.order.get(start as usize..end as usize).ok_or_else(|| Refusal::not_found("these rows"))?;
        let found = lock(&self.store).rows(pks)?;
        found
            .into_iter()
            .map(|row| match row {
                // A store knows no clock or zone, so its shell says how long ago each came.
                Some(row) => MessageRow::listed(&row, false, String::new()),
                None => Err(Refusal::not_found("a message in this list")),
            })
            .collect()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A thread that panicked while holding a lock left nothing half-written: every write is one statement or one
    // transaction, and a view changes only once its rows are read. So the lock is taken back rather than spreading the
    // panic.
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

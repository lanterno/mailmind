//! What a shell lists: a folder, every account's Inbox as one, the views that aren't folders (Snoozed, Muted, Waiting,
//! Reply Later), and a conversation. Each read is of the database alone, but that a folder opening may start its sync.

use std::sync::Arc;

use mm_kernel::errors::{Failure, Problem};
use mm_kernel::seams::Clock;
use mm_kernel::zone::Zone;
use mm_kernel::{MailConversation, MessageCopy, RowName};
use serde_json::{Value, json};

use crate::listing;
use crate::ports::{AccountBook, Conversation, FolderSyncs, Opened, Order, Row, Standing, StoredLists, StoredMail};

pub const INBOX: &str = "INBOX";

#[derive(Debug)]
pub struct Lists {
    accounts: Arc<dyn AccountBook>,
    stored: Arc<dyn StoredLists>,
    counts: Arc<dyn StoredMail>,
    syncs: Arc<dyn FolderSyncs>,
    clock: Arc<dyn Clock>,
    /// The person's, whose days a row's "yesterday" counts.
    zone: Arc<dyn Zone>,
}

/// A list a shell holds as a view, a window at a time (`mm_app::ListView`): one account's folder, or every account's
/// Inbox as one, newest first, in the order it had as it opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    Folder { account: String, folder: String },
    Inboxes,
}

/// A list that isn't a folder, which is read whole (`marked`): what is snoozed, the muted conversations, those waiting
/// on someone's reply and those pinned to reply to later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marked {
    Snoozed,
    Muted,
    Waiting,
    ReplyLater,
}

impl Marked {
    /// Whether each of its rows stands for a whole conversation, by its latest message: all but Snoozed, which lists
    /// each message snoozed.
    pub fn grouped(self) -> bool {
        self != Marked::Snoozed
    }
}

/// Which of a held list's rows it holds, as the Inbox's tabs ask: every one, those that need you, or those unread; and
/// the row open in the reader (`keep`), held where it stands whatever it is now, so a message read in Unread stays in
/// its place until the reader moves on. A row open as a conversation is held whichever of its messages it shows, so
/// mail that arrives in it, or its latest filed elsewhere, takes the row from no tab; a message open alone holds its
/// own row only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub only: Only,
    pub keep: Option<RowName>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Only {
    Everything,
    NeedsYou,
    Unread,
}

/// How many rows each of a held list's tabs holds, `keep` left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabCounts {
    pub everything: usize,
    pub needs_you: usize,
    pub unread: usize,
}

/// A held list's order, and with a tab how many rows each tab holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldOrder {
    pub order: Order,
    pub counts: Option<TabCounts>,
}

/// What a held list says as it opens: its rows' order, which its windows are read in while it is held, how many each
/// tab holds where it was opened as one, and how its sync went as it opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opening {
    pub order: HeldOrder,
    pub scan: Opened,
}

/// A row of a held list as the store read it (a conversation's sums with its columns where the list is grouped), and
/// how long ago its message came, as the list says it in the person's zone. The program that holds the list says what
/// the row shows from them (`mm_app::MessageRow`).
#[derive(Clone, Debug, PartialEq)]
pub struct HeldRow {
    pub row: Row,
    pub when: String,
}

impl Tab {
    /// `standing`'s order, held to the rows this tab shows, and how many each tab holds. A row needs you and is unread
    /// as the list's own row says (`mm_app::MessageRow`). `open` is the conversation the reader has open, by each
    /// thread it may be under now.
    fn applied(&self, standing: Standing, open: &[Conversation]) -> HeldOrder {
        let grouped = standing.order.grouped();
        let mut counts = TabCounts { everything: standing.rows.len(), ..TabCounts::default() };
        let shown: Vec<bool> = standing
            .rows
            .iter()
            .enumerate()
            .map(|(at, r)| {
                let needs_you = listing::asks(r).needs_you;
                let unread = if grouped {
                    listing::truthy(listing::col(r, "unread"))
                } else {
                    !listing::truthy(listing::col(r, "seen"))
                };
                counts.needs_you += usize::from(needs_you);
                counts.unread += usize::from(unread);
                let kept = self.keep.as_ref().is_some_and(|RowName { copy, .. }| {
                    let its_copy =
                        listing::int(r, "message_key") == Some(copy.key.0) && listing::int(r, "uid") == Some(copy.uid);
                    listing::text(r, "folder") == Some(copy.folder.as_str())
                        && (its_copy || standing.order.conversation(at).is_some_and(|it| open.contains(it)))
                });
                kept || match self.only {
                    Only::Everything => true,
                    Only::NeedsYou => needs_you,
                    Only::Unread => unread,
                }
            })
            .collect();
        let order = standing.order.only(|at| shown.get(at).copied().unwrap_or(false));
        HeldOrder { order, counts: Some(counts) }
    }
}

impl Lists {
    pub fn new(
        accounts: Arc<dyn AccountBook>,
        stored: Arc<dyn StoredLists>,
        counts: Arc<dyn StoredMail>,
        syncs: Arc<dyn FolderSyncs>,
        clock: Arc<dyn Clock>,
        zone: Arc<dyn Zone>,
    ) -> Lists {
        Lists { accounts, stored, counts, syncs, clock, zone }
    }

    /// One message's row as its folder lists it, from what is stored alone, by its UID there, or by its key where that
    /// isn't known: what a shell shows of a message it didn't come to from a list (a notification, a move's Undo), with
    /// no folder read a page at a time for it. Not found where the folder lists none, as for mail snoozed, muted or on
    /// its way out.
    pub fn listed_row(
        &self,
        account: &str,
        folder: &str,
        uid: Option<i64>,
        key: Option<i64>,
    ) -> Result<HeldRow, Failure> {
        if account.is_empty() || uid.is_none() && key.is_none() {
            return Err(Problem::refused("account and uid or key required").into());
        }
        let row = self.stored.copy_row(account, folder, uid, key)?.ok_or_else(|| Problem::not_found("not listed"))?;
        Ok(HeldRow { when: listing::came(&row, self.clock.now(), &*self.zone), row })
    }

    /// A view that isn't a folder, whole, over the account named or every account where none is, as these lists are a
    /// person's few marked conversations: Snoozed the soonest to wake first, Muted by its mail, newest first, Waiting
    /// the latest due first and Reply later the newest pin first. Each row says what the list says in place of when it
    /// came (when a snoozed message wakes, what a thread waits on, that it is to be replied to later; a muted thread's,
    /// when it came), and a thread's is its latest message standing for the whole conversation (`Marked::grouped`),
    /// unread where that is, but a muted thread's, which counts as read whatever its flag says.
    pub fn marked(&self, account: Option<&str>, marked: Marked) -> Result<Vec<HeldRow>, Failure> {
        let accounts = match account {
            Some(account) => vec![account.to_owned()],
            None => self.accounts.emails()?,
        };
        let rows = match marked {
            Marked::Snoozed => self.stored.snoozed(&accounts)?,
            Marked::Muted => self.stored.muted(&accounts)?,
            Marked::Waiting => self.stored.waiting(&accounts)?,
            Marked::ReplyLater => self.stored.reply_later(&accounts)?,
        };
        let now = self.clock.now();
        let zone = &*self.zone;
        Ok(rows
            .into_iter()
            .map(|mut row| {
                let when = match marked {
                    Marked::Snoozed => listing::wakes(&row, now, zone),
                    Marked::Muted => listing::came(&row, now, zone),
                    Marked::Waiting => listing::waiting_label(&row, now, zone),
                    Marked::ReplyLater => listing::REPLY_LATER_LABEL.to_owned(),
                };
                if marked.grouped() {
                    let unread = marked != Marked::Muted && !listing::truthy(listing::col(&row, "seen"));
                    let sums = [
                        ("cnt", listing::col(&row, "thread_count").clone()),
                        ("unread", json!(unread)),
                        ("any_flagged", listing::col(&row, "flagged").clone()),
                        ("any_attach", listing::col(&row, "has_attach").clone()),
                    ];
                    row.extend(sums.map(|(name, value)| (name.to_owned(), value)));
                }
                HeldRow { row, when }
            })
            .collect())
    }

    /// All messages in a conversation within an account, oldest to newest, each Message-ID once (so a Gmail copy
    /// in the Inbox and in All Mail shows once), and the one a reply answers (`reply_key`). Refused when either isn't
    /// named. Arriving mail can join a conversation to another, whose id it goes on under: where none is left under
    /// `thread_id`, the one the message `key` is in now is answered, under its own id.
    pub fn thread(&self, account: Option<&str>, thread_id: Option<&str>, key: Option<i64>) -> Result<Value, Failure> {
        let (Some(account), Some(thread_id)) = (account, thread_id) else {
            return Err(Problem::refused("missing account/thread").into());
        };
        let mut thread_id = thread_id.to_owned();
        let mut rows = self.stored.thread(account, &thread_id)?;
        if rows.is_empty()
            && let Some(key) = key
            && let Some(joined) = self.stored.thread_holding(account, key)?
        {
            rows = self.stored.thread(account, &joined)?;
            thread_id = joined;
        }
        let items = listing::thread_items(&rows, self.clock.now(), &*self.zone);
        let own: Vec<String> = self.accounts.emails()?.iter().map(|email| email.to_lowercase()).collect();
        let reply_key = listing::answered_next(&rows, account, &own);
        let count = items.len();
        Ok(json!({"ok": true, "account": account, "thread_id": thread_id, "items": items, "count": count,
                  "reply_key": reply_key}))
    }

    /// A held list opened: a folder's starts its sync, and the Inboxes' a first scan of any account still to have one;
    /// then its order is taken as it stands, so mail that lands while it is held moves none of its rows. An account
    /// that is away or still on its first scan holds up no one.
    pub fn open_held(&self, list: &Held, grouped: bool, tab: Option<&Tab>) -> Result<Opening, Failure> {
        match list {
            Held::Folder { account, folder } => {
                let scan = self.syncs.on_open(account, folder)?;
                Ok(Opening { order: self.held_order(list, grouped, tab)?, scan })
            }
            Held::Inboxes => {
                let mut scanning = false;
                for email in &self.accounts.emails()? {
                    scanning |= self.syncs.scanning_first(email, INBOX)?;
                }
                Ok(Opening {
                    order: self.held_order(list, grouped, tab)?,
                    scan: if scanning { Opened::Syncing } else { Opened::Done },
                })
            }
        }
    }

    /// A held list's order as it stands now, with no sync started: what `open_held` takes, and takes again where a
    /// row of it went before its first window was read. With a tab, only the rows it shows, and how many each holds.
    pub fn held_order(&self, list: &Held, grouped: bool, tab: Option<&Tab>) -> Result<HeldOrder, Failure> {
        let Some(tab) = tab else {
            let order = match list {
                Held::Folder { account, folder } => self.stored.folder_order(account, folder, grouped)?,
                Held::Inboxes => self.stored.inboxes_order(&self.accounts.emails()?, grouped)?,
            };
            return Ok(HeldOrder { order, counts: None });
        };
        let standing = match list {
            Held::Folder { account, folder } => self.stored.folder_standing(account, folder, grouped)?,
            Held::Inboxes => self.stored.inboxes_standing(&self.accounts.emails()?, grouped)?,
        };
        // The conversation as the reader names it, and as the store has the copy it opened by: arriving mail can join it
        // to another, whose thread it goes on under, before the reader hears of it.
        let open = match &tab.keep {
            Some(RowName {
                copy: MessageCopy { key, folder, uid },
                conversation: Some(MailConversation { account, thread_id }),
            }) if grouped => {
                let mut open = self.stored.conversations_holding(key.0, folder, *uid)?;
                open.push(Conversation { account: account.as_str().into(), thread_id: Some(thread_id.clone()) });
                open
            }
            _ => Vec::new(),
        };
        Ok(tab.applied(standing, &open))
    }

    /// A held list's rows from `start` up to `end` of the order it took as it opened, read as they stand now: a
    /// conversation's row is its latest message and what all of it adds up to. Not found where
    /// the list no longer holds one of them (its copy filed off, all of its conversation, or a conversation that
    /// arriving mail joined to another, whose thread it goes on under): the list has changed since it opened, and is
    /// opened again.
    pub fn held_rows(&self, list: &Held, order: &Order, start: usize, end: usize) -> Result<Vec<HeldRow>, Failure> {
        let placed = order.places(start, end);
        let found = match list {
            Held::Folder { account, folder } => self.stored.folder_placed(account, folder, placed)?,
            Held::Inboxes => self.stored.inboxes_placed(&self.accounts.emails()?, placed)?,
        };
        let now = self.clock.now();
        found
            .into_iter()
            .map(|row| match row {
                Some(row) => Ok(HeldRow { when: listing::came(&row, now, &*self.zone), row }),
                None => Err(Problem::not_found("This list has changed since it opened.").into()),
            })
            .collect()
    }

    /// The views that aren't folders, counted over every account, for the rail on All inboxes.
    pub fn across_accounts(&self) -> Result<Value, Failure> {
        let counts = self.counts.view_counts(&self.accounts.emails()?)?;
        Ok(json!({"ok": true, "snoozed": counts.snoozed, "muted": counts.muted, "waiting": counts.waiting,
                  "replylater": counts.replylater}))
    }
}

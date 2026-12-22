//! What the page lists: a folder, every account's Inbox as one, a conversation, and the views that aren't folders
//! (Snoozed, Muted, Waiting, Reply Later). Each read is of the database alone, but that a folder opening may start its
//! sync.

use std::sync::Arc;

use mm_kernel::errors::{Failure, Problem};
use mm_kernel::seams::Clock;
use mm_kernel::zone::Zone;
use serde_json::{Map, Value, json};

use crate::listing;
use crate::ports::{AccountBook, Conversation, FolderSyncs, Opened, Order, Row, Standing, StoredLists, StoredMail};

pub const INBOX: &str = "INBOX";

/// How one of the views that aren't folders lists a row.
type Item = fn(&Row, mm_kernel::seams::Moment, &dyn Zone) -> Value;

/// The views that aren't folders, by the name the page gives each as its folder.
const SNOOZED: &str = "__snoozed__";
const MUTED: &str = "__muted__";
const WAITING: &str = "__waiting__";
const REPLY_LATER: &str = "__replylater__";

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

/// Which page of a list, and whether as one row a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Paging {
    pub offset: i64,
    pub limit: i64,
    pub grouped: bool,
}

/// A list a shell holds as a view, a window at a time (`mm_app::ListView`): one account's folder, or every account's
/// Inbox as one. Its rows are those `messages_in` and `all_inboxes` list, in the order they had as it opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    Folder { account: String, folder: String },
    Inboxes,
}

/// A view that isn't a folder, which a shell holds whole as a view (`marked`): what is snoozed, the muted
/// conversations, those waiting on someone's reply and those pinned to reply to later.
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
/// the copy open in the reader (`keep`), held where it stands whatever it is now, so a message read in Unread stays
/// in its place until the reader moves on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub only: Only,
    pub keep: Option<Kept>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Only {
    Everything,
    NeedsYou,
    Unread,
}

/// A copy, by its key, folder and UID: for a conversation, the latest of it, the copy its row shows. `thread` is the
/// conversation, where the reader has it open as one: its row in that folder is held whichever of its messages it shows,
/// so mail that arrives in it, or its latest filed elsewhere, takes the row from no tab. A message open alone holds its
/// own row only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub key: i64,
    pub folder: String,
    pub uid: i64,
    pub thread: Option<Conversation>,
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

/// A row of a held list as the store read it, its columns those `listing::listed_item` makes a folder's row from (a
/// conversation's sums with them where the list is grouped), and how long ago its message came, as the list says it
/// in the person's zone. The program that holds the list says what the row shows from them (`mm_app::MessageRow`).
#[derive(Clone, Debug, PartialEq)]
pub struct HeldRow {
    pub row: Row,
    pub when: String,
}

impl Tab {
    /// `standing`'s order, held to the rows this tab shows, and how many each tab holds. A row needs you and is unread
    /// as its list's row says (`listing::listed_item`). `open` is the conversation the reader has open, by each
    /// thread it may be under now.
    fn applied(&self, standing: Standing, open: &[Conversation]) -> HeldOrder {
        let grouped = standing.order.grouped();
        let mut counts = TabCounts { everything: standing.rows.len(), ..TabCounts::default() };
        let shown: Vec<bool> = standing
            .rows
            .iter()
            .enumerate()
            .map(|(at, r)| {
                let [(_, needs_you), ..] = listing::attention(
                    listing::col(r, "importance"),
                    listing::col(r, "category"),
                    listing::col(r, "action"),
                    listing::col(r, "is_junk"),
                );
                let unread = if grouped {
                    listing::truthy(listing::col(r, "unread"))
                } else {
                    !listing::truthy(listing::col(r, "seen"))
                };
                counts.needs_you += usize::from(needs_you);
                counts.unread += usize::from(unread);
                let shows = self.keep.as_ref().is_some_and(|k| {
                    listing::int(r, "message_key") == Some(k.key)
                        && listing::text(r, "folder") == Some(k.folder.as_str())
                        && listing::int(r, "uid") == Some(k.uid)
                });
                let here = self.keep.as_ref().is_some_and(|k| listing::text(r, "folder") == Some(k.folder.as_str()));
                let kept = shows || here && standing.order.conversation(at).is_some_and(|it| open.contains(it));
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

    /// What a view that isn't a folder reads: the account named, or with none named every account, as the
    /// Inboxes' list does.
    fn over(&self, account: Option<&str>) -> Result<Vec<String>, Failure> {
        Ok(match account {
            Some(account) => vec![account.to_owned()],
            None => self.accounts.emails()?,
        })
    }

    /// A list by folder. A view that isn't a folder reads every account when none is named; a real folder is one
    /// account's.
    pub fn messages_in(&self, account: Option<&str>, folder: &str, page: Paging) -> Result<Value, Failure> {
        match folder {
            SNOOZED => return self.snoozed_in(account, page),
            MUTED => return self.view_in(account, page, Marked::Muted),
            WAITING => return self.view_in(account, page, Marked::Waiting),
            REPLY_LATER => return self.view_in(account, page, Marked::ReplyLater),
            _ => {}
        }
        let Some(account) = account else {
            return Ok(json!({"ok": true, "account": null, "folder": folder, "items": [], "grouped": page.grouped,
                             "total": 0, "offset": page.offset, "has_more": false}));
        };
        let scan = if page.offset == 0 { self.syncs.on_open(account, folder)? } else { Opened::Done };
        let found = self.stored.folder_page(account, folder, page.grouped, page.limit, page.offset)?;
        let now = self.clock.now();
        let items: Vec<Value> =
            found.rows.iter().map(|r| listing::listed_item(r, page.grouped, now, &*self.zone)).collect();
        let mut answer = Map::new();
        answer.insert("ok".into(), json!(true));
        answer.insert("account".into(), json!(account));
        answer.insert("folder".into(), json!(folder));
        answer.insert("grouped".into(), json!(page.grouped));
        windowed(&mut answer, items, found.total, page.offset);
        match scan {
            Opened::Done => {}
            Opened::Syncing => _ = answer.insert("syncing".into(), json!(true)),
            Opened::SyncFailed => _ = answer.insert("sync_failed".into(), json!(true)),
            Opened::CatchingUp => _ = answer.insert("catching_up".into(), json!(true)),
        }
        Ok(Value::Object(answer))
    }

    /// One message's row as its folder lists it, from what is stored alone, by its UID there, or by its key where that
    /// isn't known: what a shell shows of a message it didn't come to from a list (a notification, a move's Undo), with
    /// no folder read a page at a time for it. Not found where the folder lists none, as for mail snoozed, muted or on
    /// its way out.
    pub fn listed_copy(
        &self,
        account: Option<&str>,
        folder: &str,
        uid: Option<i64>,
        key: Option<i64>,
    ) -> Result<Value, Failure> {
        let Some(account) = account.filter(|_| uid.is_some() || key.is_some()) else {
            return Err(Problem::refused("account and uid or key required").into());
        };
        match self.stored.copy_row(account, folder, uid, key)? {
            None => Err(Problem::not_found("not listed").into()),
            Some(row) => {
                Ok(json!({"ok": true, "row": listing::listed_item(&row, false, self.clock.now(), &*self.zone)}))
            }
        }
    }

    /// Every account's Inbox as one list, newest first, each row naming its account. It answers from what is
    /// stored, so an account that's away or still on its first scan holds up no one.
    pub fn all_inboxes(&self, page: Paging) -> Result<Value, Failure> {
        let emails = self.accounts.emails()?;
        let mut scanning = false;
        if page.offset == 0 {
            for email in &emails {
                scanning |= self.syncs.scanning_first(email, INBOX)?;
            }
        }
        let found = self.stored.inboxes_page(&emails, page.grouped, page.limit, page.offset)?;
        let now = self.clock.now();
        let items: Vec<Value> =
            found.rows.iter().map(|r| listing::listed_item(r, page.grouped, now, &*self.zone)).collect();
        let mut answer = Map::new();
        answer.insert("ok".into(), json!(true));
        answer.insert("folder".into(), json!(INBOX));
        answer.insert("grouped".into(), json!(page.grouped));
        windowed(&mut answer, items, found.total, page.offset);
        if scanning {
            answer.insert("syncing".into(), json!(true));
        }
        Ok(Value::Object(answer))
    }

    /// Every snoozed message in the account, or in every account, soonest wake first.
    fn snoozed_in(&self, account: Option<&str>, page: Paging) -> Result<Value, Failure> {
        let found = self.stored.snoozed_page(&self.over(account)?, page.limit, page.offset)?;
        let now = self.clock.now();
        let items: Vec<Value> = found.rows.iter().map(|r| listing::snoozed_item(r, now, &*self.zone)).collect();
        let mut answer = Map::new();
        answer.insert("ok".into(), json!(true));
        answer.insert("account".into(), json!(account));
        answer.insert("folder".into(), json!(SNOOZED));
        windowed(&mut answer, items, found.total, page.offset);
        answer.insert("snoozed".into(), json!(true));
        Ok(Value::Object(answer))
    }

    /// Muted, Waiting or Reply Later: one row a thread, read whole (`marked_rows`) and then cut to the page.
    fn view_in(&self, account: Option<&str>, page: Paging, marked: Marked) -> Result<Value, Failure> {
        let all = self.marked_rows(account, marked)?;
        let total = all.len() as i64;
        let now = self.clock.now();
        let (folder, flag, item): (_, _, Item) = match marked {
            Marked::Snoozed => (SNOOZED, "snoozed", listing::snoozed_item),
            Marked::Muted => (MUTED, "muted", listing::muted_item),
            Marked::Waiting => (WAITING, "waiting", listing::waiting_item),
            Marked::ReplyLater => (REPLY_LATER, "replylater", listing::replylater_item),
        };
        let items: Vec<Value> = window(&all, page.offset, page.offset.saturating_add(page.limit))
            .iter()
            .map(|r| item(r, now, &*self.zone))
            .collect();
        let mut answer = Map::new();
        answer.insert("ok".into(), json!(true));
        answer.insert("account".into(), json!(account));
        answer.insert("folder".into(), json!(folder));
        windowed(&mut answer, items, total, page.offset);
        answer.insert(flag.into(), json!(true));
        Ok(Value::Object(answer))
    }

    /// A view that isn't a folder, whole, in its page's order, over the account named or every account where none is:
    /// what a shell holds as a view of it (#90), as these lists are a person's few marked conversations, read whole as
    /// their pages are. Each row says what the list says in place of when it came (when a snoozed message wakes, what a
    /// thread waits on, that it is to be replied to later; a muted thread's, when it came), and a thread's is its
    /// latest message standing for the whole conversation (`Marked::grouped`), read as its page reads it: as it is,
    /// unread where it is, but a muted thread's, which counts as read whatever its flag says.
    pub fn marked(&self, account: Option<&str>, marked: Marked) -> Result<Vec<HeldRow>, Failure> {
        let rows = self.marked_rows(account, marked)?;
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

    /// A view that isn't a folder's rows, whole, as the store reads them.
    fn marked_rows(&self, account: Option<&str>, marked: Marked) -> Result<Vec<Row>, Failure> {
        let accounts = self.over(account)?;
        Ok(match marked {
            Marked::Snoozed => self.stored.snoozed_page(&accounts, i64::MAX, 0)?.rows,
            Marked::Muted => self.stored.muted(&accounts)?,
            Marked::Waiting => self.stored.waiting(&accounts)?,
            Marked::ReplyLater => self.stored.reply_later(&accounts)?,
        })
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

    /// A held list opened: a folder's starts its sync as `messages_in`'s first page does, and the Inboxes' a first
    /// scan of any account still to have one, as `all_inboxes` does; then its order is taken as it stands, so mail
    /// that lands while it is held moves none of its rows. A view that isn't a folder (Snoozed and the rest) is
    /// refused here: it is held whole (`marked`).
    pub fn open_held(&self, list: &Held, grouped: bool, tab: Option<&Tab>) -> Result<Opening, Failure> {
        match list {
            Held::Folder { account, folder } => {
                if [SNOOZED, MUTED, WAITING, REPLY_LATER].contains(&folder.as_str()) {
                    return Err(Problem::refused("not a folder").into());
                }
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
            Some(Kept { key, folder, uid, thread: Some(thread) }) if grouped => {
                let mut open = self.stored.conversations_holding(*key, folder, *uid)?;
                open.push(thread.clone());
                open
            }
            _ => Vec::new(),
        };
        Ok(tab.applied(standing, &open))
    }

    /// A held list's rows from `start` up to `end` of the order it took as it opened, read as its route reads them
    /// now: a conversation's row is its latest message and what all of it adds up to, as they stand. Not found where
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

/// `items`, the total and where they stand in it.
fn windowed(answer: &mut Map<String, Value>, items: Vec<Value>, total: i64, offset: i64) {
    let shown = items.len();
    answer.insert("items".into(), Value::Array(items));
    for (name, value) in listing::window(shown, total, offset) {
        answer.insert(name.into(), value);
    }
}

/// The rows from `start` up to `stop`: a negative end counts from the back, and either is held to the list's ends.
pub fn window<T>(rows: &[T], start: i64, stop: i64) -> &[T] {
    let n = rows.len() as i64;
    let at = |i: i64| if i < 0 { (i + n).max(0) } else { i.min(n) } as usize;
    let (start, stop) = (at(start), at(stop));
    if start >= stop { &[] } else { &rows[start..stop] }
}

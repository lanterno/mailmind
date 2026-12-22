//! What the page lists, Attention's lists among them: none holds a row on its way out (`pending_removal`), and a
//! folder's or the Inboxes' none snoozed or muted. Each read is one connection, its rows and its total read together.

use std::sync::Arc;

use mm_kernel::errors::Fault;
use mm_mailbox::ports::{Conversation, Order, Page, Placed, Row, Standing, StoredLists};
use mm_mailbox::sync_plan::Scan;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Params, ToSql, params, params_from_iter};
use serde_json::{Value, json};

use crate::db::Database;
use crate::placeholders;

/// Each row a statement gives, every column by its name, its value as SQLite held it: an integer as one, a real as a
/// float, text as text. A blob reads as null: no list shows one.
pub(crate) fn rows_of(c: &Connection, sql: &str, values: impl Params) -> rusqlite::Result<Vec<Row>> {
    let mut statement = c.prepare_cached(sql)?;
    let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
    let mut found = statement.query(values)?;
    let mut out = Vec::new();
    while let Some(r) = found.next()? {
        let mut row = Row::new();
        for (i, name) in names.iter().enumerate() {
            row.insert(name.clone(), value_of(r.get_ref(i)?));
        }
        out.push(row);
    }
    Ok(out)
}

pub(crate) fn value_of(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null | ValueRef::Blob(_) => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
    }
}

fn one_number(c: &Connection, sql: &str, values: impl Params) -> rusqlite::Result<i64> {
    c.prepare_cached(sql)?.query_row(values, |r| r.get::<_, Option<i64>>(0)).map(Option::unwrap_or_default)
}

/// Not snoozed: one with no key isn't, where a NOT IN would leave it out of every list.
const NOT_SNOOZED: &str =
    "NOT EXISTS (SELECT 1 FROM snoozes z WHERE z.message_key=m.message_key AND z.folder=m.folder)";
const NOT_MUTED: &str = "NOT EXISTS (SELECT 1 FROM muted mu WHERE mu.account=m.account AND mu.thread_id=m.thread_id)";

/// How many messages the conversation row `t` is in holds, as opening it shows them: in every folder of its account,
/// each Message-ID once, a copy with none alone, none on its way out.
fn count_sql(t: &str) -> String {
    format!(
        "(SELECT COUNT(DISTINCT COALESCE(NULLIF(TRIM(tm.message_id), ''), 'pk:' || tm.pk)) FROM messages tm \
         WHERE tm.account={t}.account AND tm.thread_id={t}.thread_id AND tm.pending_removal IS NULL)"
    )
}

/// What a list shows of the rows `picked` picks, on `m`: none on its way out, snoozed or muted.
fn listed(picked: &str) -> String {
    format!("{picked} AND m.pending_removal IS NULL AND {NOT_SNOOZED} AND {NOT_MUTED}")
}

const IN_FOLDER: &str = "m.account=? AND m.folder=?";

fn in_inboxes(accounts: usize) -> String {
    format!("m.folder='INBOX' AND m.account IN ({})", placeholders(accounts))
}

/// What a list reads of each copy `m` and its verdict `s`, one copy a row: the columns a list's row is made from
/// (`listing::listed_item`, and `mm_app::MessageRow`), a session's own lists' too (`Store::rows`).
pub(crate) const MESSAGE_COLUMNS: &str = "m.pk, m.message_key, m.uid, m.account, m.folder, m.from_addr, m.from_name, \
     m.recipients, m.subject, m.date_iso, m.ts, m.snippet, m.seen, m.flagged, m.has_attach, m.is_junk, m.bucket, \
     m.thread_id, s.importance, s.summary, s.action, s.category";

fn message_rows_sql(picked: &str) -> String {
    format!(
        "SELECT {MESSAGE_COLUMNS} \
         FROM messages m LEFT JOIN assessments s ON s.message_key=m.message_key \
         WHERE {} ORDER BY m.ts DESC, m.pk DESC LIMIT ? OFFSET ?",
        listed(picked)
    )
}

/// One row a conversation (its latest message) with what the rest of it adds up to, newest first. `partition` is
/// what names a conversation here, and `cnt` how many of it the list holds; `thread_count` is all of it, as opening
/// it shows, asked of this page's rows only.
fn conversation_rows_sql(picked: &str, partition: &str) -> String {
    format!(
        "WITH fm AS (
           SELECT m.*, s.importance, s.summary, s.action, s.category,
             ROW_NUMBER() OVER (PARTITION BY {partition} ORDER BY m.ts DESC, m.pk DESC) rn,
             COUNT(*)        OVER (PARTITION BY {partition}) cnt,
             SUM(CASE WHEN m.seen=0 THEN 1 ELSE 0 END) OVER (PARTITION BY {partition}) unread,
             MAX(m.flagged)  OVER (PARTITION BY {partition}) any_flagged,
             MAX(m.has_attach) OVER (PARTITION BY {partition}) any_attach
           FROM messages m LEFT JOIN assessments s ON s.message_key=m.message_key
           WHERE {}),
         page AS (SELECT * FROM fm WHERE rn=1 ORDER BY ts DESC, pk DESC LIMIT ? OFFSET ?)
         SELECT page.*, {} AS thread_count FROM page ORDER BY ts DESC, pk DESC",
        listed(picked),
        count_sql("page")
    )
}

/// The order of every row `picked` lists, as `message_rows_sql` and `conversation_rows_sql` give them: each copy's
/// pk, or each conversation's account and thread.
fn order_sql(picked: &str, grouped: Option<&str>) -> String {
    match grouped {
        None => format!("SELECT m.pk FROM messages m WHERE {} ORDER BY m.ts DESC, m.pk DESC", listed(picked)),
        Some(partition) => format!(
            "SELECT account, thread_id FROM (
               SELECT m.account, m.thread_id, m.ts, m.pk,
                 ROW_NUMBER() OVER (PARTITION BY {partition} ORDER BY m.ts DESC, m.pk DESC) rn
               FROM messages m WHERE {})
             WHERE rn=1 ORDER BY ts DESC, pk DESC",
            listed(picked)
        ),
    }
}

/// `order_sql`'s order with what the Inbox's tabs read of each row (`Standing`): `pk`, or `account` and `thread_id`,
/// to place it, then its verdict, `is_junk`, `seen` or a conversation's `unread`, and the copy its row shows.
fn standing_sql(picked: &str, grouped: Option<&str>) -> String {
    match grouped {
        None => format!(
            "SELECT m.pk, m.message_key, m.folder, m.uid, m.seen, m.is_junk, s.importance, s.category, s.action \
             FROM messages m LEFT JOIN assessments s ON s.message_key=m.message_key \
             WHERE {} ORDER BY m.ts DESC, m.pk DESC",
            listed(picked)
        ),
        Some(partition) => format!(
            "SELECT account, thread_id, message_key, folder, uid, unread, is_junk, importance, category, action FROM (
               SELECT m.account, m.thread_id, m.ts, m.pk, m.message_key, m.folder, m.uid, m.is_junk,
                 s.importance, s.category, s.action,
                 ROW_NUMBER() OVER (PARTITION BY {partition} ORDER BY m.ts DESC, m.pk DESC) rn,
                 SUM(CASE WHEN m.seen=0 THEN 1 ELSE 0 END) OVER (PARTITION BY {partition}) unread
               FROM messages m LEFT JOIN assessments s ON s.message_key=m.message_key WHERE {})
             WHERE rn=1 ORDER BY ts DESC, pk DESC",
            listed(picked)
        ),
    }
}

/// The rows `picked` lists for the copies a JSON list of pks names, each with `placed_at`, its place in that list.
fn placed_copies_sql(picked: &str) -> String {
    format!(
        "WITH wanted AS (SELECT CAST(key AS INTEGER) AS placed_at, value AS pk FROM json_each(?))
         SELECT w.placed_at, m.pk, m.message_key, m.uid, m.account, m.folder, m.from_addr, m.from_name, m.recipients,
           m.subject, m.date_iso, m.ts, m.snippet, m.seen, m.flagged, m.has_attach, m.is_junk, m.bucket, m.thread_id,
           s.importance, s.summary, s.action, s.category
         FROM wanted w CROSS JOIN messages m ON m.pk=w.pk LEFT JOIN assessments s ON s.message_key=m.message_key
         WHERE {}",
        listed(picked)
    )
}

/// The row `picked` lists for each conversation a JSON list of `[account, thread]` names, as `conversation_rows_sql`
/// gives it, each with `placed_at`, its place in that list.
fn placed_conversations_sql(picked: &str) -> String {
    format!(
        "WITH wanted AS (
           SELECT CAST(key AS INTEGER) AS placed_at, json_extract(value, '$[0]') AS account,
             json_extract(value, '$[1]') AS thread_id FROM json_each(?)),
         fm AS (
           SELECT w.placed_at, m.*, s.importance, s.summary, s.action, s.category,
             ROW_NUMBER() OVER (PARTITION BY w.placed_at ORDER BY m.ts DESC, m.pk DESC) rn,
             COUNT(*)        OVER (PARTITION BY w.placed_at) cnt,
             SUM(CASE WHEN m.seen=0 THEN 1 ELSE 0 END) OVER (PARTITION BY w.placed_at) unread,
             MAX(m.flagged)  OVER (PARTITION BY w.placed_at) any_flagged,
             MAX(m.has_attach) OVER (PARTITION BY w.placed_at) any_attach
           FROM wanted w CROSS JOIN messages m ON m.account=w.account AND m.thread_id IS w.thread_id
           LEFT JOIN assessments s ON s.message_key=m.message_key
           WHERE {})
         SELECT fm.*, {} AS thread_count FROM fm WHERE rn=1",
        listed(picked),
        count_sql("fm")
    )
}

fn order_of(c: &Connection, sql: &str, values: &[&dyn ToSql], grouped: bool) -> rusqlite::Result<Order> {
    let mut statement = c.prepare_cached(sql)?;
    if !grouped {
        let pks = statement.query_map(values, |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<_>>()?;
        return Ok(Order::Copies(pks));
    }
    // Each account is held once, however many conversations it has.
    let mut accounts: Vec<Arc<str>> = Vec::new();
    let mut conversations = Vec::new();
    let mut found = statement.query(values)?;
    while let Some(r) = found.next()? {
        let account: String = r.get(0)?;
        let account = match accounts.iter().find(|a| ***a == *account) {
            Some(held) => held.clone(),
            None => {
                let held: Arc<str> = account.into();
                accounts.push(held.clone());
                held
            }
        };
        conversations.push(Conversation { account, thread_id: r.get(1)? });
    }
    Ok(Order::Conversations(conversations))
}

/// A list's order and each of its rows' standing, from `standing_sql`'s statement: the columns that place a row are
/// taken off it, the rest left for the tabs to read.
fn standing_of(c: &Connection, sql: &str, values: &[&dyn ToSql], grouped: bool) -> rusqlite::Result<Standing> {
    let mut rows = rows_of(c, sql, values)?;
    if !grouped {
        let pks = rows.iter_mut().map(|r| r.remove("pk").and_then(|pk| pk.as_i64()).unwrap_or_default()).collect();
        return Ok(Standing { order: Order::Copies(pks), rows });
    }
    // Each account is held once, however many conversations it has.
    let mut accounts: Vec<Arc<str>> = Vec::new();
    let mut conversations = Vec::with_capacity(rows.len());
    for r in &mut rows {
        let account = match r.remove("account") {
            Some(Value::String(account)) => account,
            _ => String::new(),
        };
        let account = match accounts.iter().find(|a| ***a == *account) {
            Some(held) => held.clone(),
            None => {
                let held: Arc<str> = account.into();
                accounts.push(held.clone());
                held
            }
        };
        let thread_id = match r.remove("thread_id") {
            Some(Value::String(thread)) => Some(thread),
            _ => None,
        };
        conversations.push(Conversation { account, thread_id });
    }
    Ok(Standing { order: Order::Conversations(conversations), rows })
}

/// The rows for `placed`, in their order, None where `picked` no longer lists one.
fn placed_rows(
    c: &Connection,
    picked: &str,
    named: &[&dyn ToSql],
    placed: Placed<'_>,
) -> rusqlite::Result<Vec<Option<Row>>> {
    let (sql, wanted) = match placed {
        Placed::Copies(pks) => (placed_copies_sql(picked), json!(pks).to_string()),
        Placed::Conversations(conversations) => (
            placed_conversations_sql(picked),
            Value::Array(conversations.iter().map(|it| json!([&*it.account, it.thread_id])).collect()).to_string(),
        ),
    };
    let mut values: Vec<&dyn ToSql> = vec![&wanted];
    values.extend_from_slice(named);
    let mut out = vec![None; placed.len()];
    for mut row in rows_of(c, &sql, values.as_slice())? {
        let at = row.remove("placed_at").and_then(|at| at.as_u64()).and_then(|at| usize::try_from(at).ok());
        if let Some(slot) = at.and_then(|at| out.get_mut(at)) {
            *slot = Some(row);
        }
    }
    Ok(out)
}

/// The latest row of each thread `f` names, of those not on their way out, joined to `f`'s table (Attention's views): a
/// draft only where the thread has nothing else, so a reply being written never stands for what was put aside.
pub(crate) fn latest_of_thread() -> &'static str {
    "m.pk=(SELECT pk FROM messages m2 WHERE m2.account=m.account AND m2.thread_id=m.thread_id \
     AND m2.pending_removal IS NULL ORDER BY m2.draft, m2.ts DESC, m2.pk DESC LIMIT 1)"
}

fn with_page<'a>(named: &'a [&'a dyn ToSql], limit: &'a i64, offset: &'a i64) -> Vec<&'a dyn ToSql> {
    let mut values = named.to_vec();
    values.push(limit);
    values.push(offset);
    values
}

impl StoredLists for Database {
    fn folder_page(&self, account: &str, folder: &str, grouped: bool, limit: i64, offset: i64) -> Result<Page, Fault> {
        self.read(|c| {
            let named: [&dyn ToSql; 2] = [&account, &folder];
            let values = with_page(&named, &limit, &offset);
            if grouped {
                Ok(Page {
                    rows: rows_of(c, &conversation_rows_sql(IN_FOLDER, "m.thread_id"), values.as_slice())?,
                    total: one_number(
                        c,
                        &format!("SELECT COUNT(DISTINCT m.thread_id) FROM messages m WHERE {}", listed(IN_FOLDER)),
                        named.as_slice(),
                    )?,
                })
            } else {
                Ok(Page {
                    rows: rows_of(c, &message_rows_sql(IN_FOLDER), values.as_slice())?,
                    total: one_number(
                        c,
                        &format!("SELECT COUNT(*) FROM messages m WHERE {}", listed(IN_FOLDER)),
                        named.as_slice(),
                    )?,
                })
            }
        })
    }

    fn folder_order(&self, account: &str, folder: &str, grouped: bool) -> Result<Order, Fault> {
        let sql = order_sql(IN_FOLDER, grouped.then_some("m.thread_id"));
        self.read(|c| order_of(c, &sql, &[&account, &folder], grouped))
    }

    fn folder_standing(&self, account: &str, folder: &str, grouped: bool) -> Result<Standing, Fault> {
        let sql = standing_sql(IN_FOLDER, grouped.then_some("m.thread_id"));
        self.read(|c| standing_of(c, &sql, &[&account, &folder], grouped))
    }

    fn folder_placed(&self, account: &str, folder: &str, placed: Placed<'_>) -> Result<Vec<Option<Row>>, Fault> {
        if placed.is_empty() {
            return Ok(Vec::new());
        }
        self.read(|c| placed_rows(c, IN_FOLDER, &[&account, &folder], placed))
    }

    fn copy_row(&self, account: &str, folder: &str, uid: Option<i64>, key: Option<i64>) -> Result<Option<Row>, Fault> {
        let (limit, offset) = (1_i64, 0_i64);
        self.read(|c| {
            let mut picked = IN_FOLDER.to_owned();
            let mut values: Vec<&dyn ToSql> = vec![&account, &folder];
            if let Some(uid) = &uid {
                picked.push_str(" AND m.uid=?");
                values.push(uid);
            }
            if let Some(key) = &key {
                picked.push_str(" AND m.message_key=?");
                values.push(key);
            }
            values.extend([&limit as &dyn ToSql, &offset]);
            Ok(rows_of(c, &message_rows_sql(&picked), values.as_slice())?.into_iter().next())
        })
    }

    fn inboxes_page(&self, accounts: &[String], grouped: bool, limit: i64, offset: i64) -> Result<Page, Fault> {
        let picked = in_inboxes(accounts.len());
        self.read(|c| {
            let named: Vec<&dyn ToSql> = accounts.iter().map(|a| a as &dyn ToSql).collect();
            let values = with_page(&named, &limit, &offset);
            if grouped {
                Ok(Page {
                    rows: rows_of(c, &conversation_rows_sql(&picked, "m.account, m.thread_id"), values.as_slice())?,
                    total: one_number(
                        c,
                        &format!(
                            "SELECT COUNT(*) FROM (SELECT DISTINCT m.account, m.thread_id FROM messages m WHERE {})",
                            listed(&picked)
                        ),
                        named.as_slice(),
                    )?,
                })
            } else {
                Ok(Page {
                    rows: rows_of(c, &message_rows_sql(&picked), values.as_slice())?,
                    total: one_number(
                        c,
                        &format!("SELECT COUNT(*) FROM messages m WHERE {}", listed(&picked)),
                        named.as_slice(),
                    )?,
                })
            }
        })
    }

    fn inboxes_order(&self, accounts: &[String], grouped: bool) -> Result<Order, Fault> {
        let sql = order_sql(&in_inboxes(accounts.len()), grouped.then_some("m.account, m.thread_id"));
        self.read(|c| {
            let named: Vec<&dyn ToSql> = accounts.iter().map(|a| a as &dyn ToSql).collect();
            order_of(c, &sql, named.as_slice(), grouped)
        })
    }

    fn inboxes_standing(&self, accounts: &[String], grouped: bool) -> Result<Standing, Fault> {
        let sql = standing_sql(&in_inboxes(accounts.len()), grouped.then_some("m.account, m.thread_id"));
        self.read(|c| {
            let named: Vec<&dyn ToSql> = accounts.iter().map(|a| a as &dyn ToSql).collect();
            standing_of(c, &sql, named.as_slice(), grouped)
        })
    }

    fn inboxes_placed(&self, accounts: &[String], placed: Placed<'_>) -> Result<Vec<Option<Row>>, Fault> {
        if placed.is_empty() {
            return Ok(Vec::new());
        }
        let picked = in_inboxes(accounts.len());
        self.read(|c| {
            let named: Vec<&dyn ToSql> = accounts.iter().map(|a| a as &dyn ToSql).collect();
            placed_rows(c, &picked, named.as_slice(), placed)
        })
    }

    fn snoozed_page(&self, accounts: &[String], limit: i64, offset: i64) -> Result<Page, Fault> {
        let among = format!("m.account IN ({})", placeholders(accounts.len()));
        self.read(|c| {
            let named: Vec<&dyn ToSql> = accounts.iter().map(|a| a as &dyn ToSql).collect();
            let values = with_page(&named, &limit, &offset);
            Ok(Page {
                rows: rows_of(
                    c,
                    &format!(
                        "SELECT m.pk, m.message_key, m.uid, m.account, m.folder, m.from_addr, m.from_name, m.recipients, \
                         m.subject, m.date_iso, m.ts, m.snippet, m.seen, m.flagged, m.has_attach, m.is_junk, m.bucket, m.thread_id, \
                         z.until AS snoozed_until, s.importance, s.category, s.action \
                         FROM snoozes z CROSS JOIN messages m ON m.message_key=z.message_key AND m.folder=z.folder \
                         LEFT JOIN assessments s ON s.message_key=m.message_key \
                         WHERE {among} AND m.pending_removal IS NULL \
                         ORDER BY z.until ASC, m.folder, m.ts, m.pk LIMIT ? OFFSET ?"
                    ),
                    values.as_slice(),
                )?,
                total: one_number(
                    c,
                    &format!(
                        "SELECT COUNT(*) FROM snoozes z CROSS JOIN messages m ON m.message_key=z.message_key \
                         AND m.folder=z.folder WHERE {among} AND m.pending_removal IS NULL"
                    ),
                    named.as_slice(),
                )?,
            })
        })
    }

    fn muted(&self, accounts: &[String]) -> Result<Vec<Row>, Fault> {
        let sql = format!(
            "SELECT m.*, {} AS thread_count \
             FROM messages m JOIN muted mu ON mu.account=m.account AND mu.thread_id=m.thread_id \
             WHERE m.account IN ({}) AND {} ORDER BY m.ts DESC",
            count_sql("m"),
            placeholders(accounts.len()),
            latest_of_thread()
        );
        self.read(|c| rows_of(c, &sql, params_from_iter(accounts.iter())))
    }

    fn waiting(&self, accounts: &[String]) -> Result<Vec<Row>, Fault> {
        let sql = format!(
            "SELECT m.*, f.kind AS f_kind, f.first_sent_ts AS f_first_sent, f.due_ts AS f_due, {} AS thread_count \
             FROM followups f JOIN messages m ON m.account=f.account AND m.thread_id=f.thread_id \
             WHERE f.account IN ({}) AND f.state='due' AND f.kind!='replylater' AND {} ORDER BY f.due_ts DESC",
            count_sql("m"),
            placeholders(accounts.len()),
            latest_of_thread()
        );
        self.read(|c| rows_of(c, &sql, params_from_iter(accounts.iter())))
    }

    fn reply_later(&self, accounts: &[String]) -> Result<Vec<Row>, Fault> {
        // What was put aside: their latest message, before one's own answer to it or a draft of one. Filing the row files
        // the copies beside it, so one's own would go out of Sent and theirs stay in the Inbox.
        let sql = format!(
            "SELECT m.*, f.created_at AS f_created, {} AS thread_count \
             FROM followups f JOIN messages m ON m.account=f.account AND m.thread_id=f.thread_id \
             WHERE f.account IN ({}) AND f.kind='replylater' AND f.state='due' \
             AND m.pk=(SELECT pk FROM messages m2 WHERE m2.account=m.account AND m2.thread_id=m.thread_id \
             AND m2.pending_removal IS NULL \
             ORDER BY m2.draft, lower(m2.from_addr)=lower(m2.account), m2.ts DESC, m2.pk DESC LIMIT 1) \
             ORDER BY f.created_at DESC",
            count_sql("m"),
            placeholders(accounts.len())
        );
        self.read(|c| rows_of(c, &sql, params_from_iter(accounts.iter())))
    }

    fn thread(&self, account: &str, thread_id: &str) -> Result<Vec<Row>, Fault> {
        self.read(|c| {
            rows_of(
                c,
                "SELECT pk, message_key, uid, folder, from_addr, from_name, recipients, subject, date_iso, ts, snippet, \
                 seen, flagged, answered, draft, has_attach, is_junk, message_id \
                 FROM messages WHERE account=? AND thread_id=? AND pending_removal IS NULL \
                 ORDER BY ts ASC, pk ASC",
                params![account, thread_id],
            )
        })
    }

    fn thread_holding(&self, account: &str, key: i64) -> Result<Option<String>, Fault> {
        self.read(|c| {
            c.prepare_cached(
                "SELECT thread_id FROM messages WHERE account=? AND message_key=? AND pending_removal IS NULL \
                 AND thread_id IS NOT NULL AND thread_id<>'' ORDER BY pk LIMIT 1",
            )?
            .query_map(params![account, key], |r| r.get(0))?
            .next()
            .transpose()
        })
    }

    fn conversations_holding(&self, key: i64, folder: &str, uid: i64) -> Result<Vec<Conversation>, Fault> {
        self.read(|c| {
            c.prepare_cached(
                "SELECT DISTINCT account, thread_id FROM messages \
                 WHERE message_key=? AND folder=? AND uid=? AND pending_removal IS NULL",
            )?
            .query_map(params![key, folder, uid], |r| {
                Ok(Conversation { account: r.get::<_, String>(0)?.into(), thread_id: r.get(1)? })
            })?
            .collect()
        })
    }

    fn scan_begun(&self, account: &str, folder: &str) -> Result<bool, Fault> {
        self.read(|c| {
            let state: Option<String> = c
                .prepare_cached("SELECT scan_state FROM sync_state WHERE account=? AND folder=?")?
                .query_map(params![account, folder], |r| r.get(0))?
                .next()
                .transpose()?;
            Ok(Scan::read(state.as_deref()).begun())
        })
    }
}

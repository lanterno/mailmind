//! A mute: a thread silenced, here and on its server. What it marks read, Undo marks unread again, and no more than
//! that.

use std::sync::Arc;

use mm_kernel::errors::{Failure, Problem, READ_ONLY};
use mm_kernel::seams::Clock;
use serde_json::{Value, json};

use crate::events::AttentionEvent;
use crate::ports::{Accounts, AttentionBook, Copy, Events, Flags, MuteFound, MuteUndo};
use crate::snoozing::copy_named;
use crate::threads::{Named, Threads};

fn copy_json(c: &Copy) -> Value {
    json!([c.key, c.folder])
}

/// The undo entry of a mute: what it marked read, by key and folder, since a pk isn't stable, and one member, which
/// can say later which thread this has become.
pub fn undo_entry(account: &str, thread_id: &str, marked: &[Copy], member: Option<&Copy>) -> Value {
    json!({
        "kind": "mute", "account": account, "thread_id": thread_id,
        "unread": marked.iter().map(copy_json).collect::<Vec<_>>(), "label": "Muted",
        "member": member.map(copy_json),
    })
}

/// What wires Muting.
#[derive(Debug)]
pub struct MutingParts {
    pub book: Arc<dyn AttentionBook>,
    pub accounts: Arc<dyn Accounts>,
    pub flags: Arc<dyn Flags>,
    pub events: Arc<dyn Events>,
    pub clock: Arc<dyn Clock>,
    /// This process only reads: a mute, which marks its thread read on its server, is refused before anything is
    /// written.
    pub read_only: bool,
}

#[derive(Debug)]
pub struct Muting {
    book: Arc<dyn AttentionBook>,
    threads: Threads,
    flags: Arc<dyn Flags>,
    events: Arc<dyn Events>,
    clock: Arc<dyn Clock>,
    read_only: bool,
}

impl Muting {
    pub fn new(parts: MutingParts) -> Muting {
        let MutingParts { book, accounts, flags, events, clock, read_only } = parts;
        Muting { threads: Threads::new(book.clone(), accounts), book, flags, events, clock, read_only }
    }

    /// `POST /api/mute`: the thread silenced, and its unread mail marked read, here and on its server. A thread muted
    /// already is left as it is: by then its mail reads as all seen, and an Undo that remembered that would mark
    /// nothing unread. A read-only process refuses it (`READ_ONLY`), and the thread stays as it was. The mute and the
    /// undo entry that takes it back are one block of the database (`AttentionBook::mute`): both land, or neither.
    pub fn mute(&self, named: &Named, undo_group: Option<&str>) -> Result<Value, Failure> {
        let Some((account, thread_id)) = self.threads.target(named)? else {
            return Err(Problem::refused("bad mute target").into());
        };
        if self.read_only {
            return Err(READ_ONLY.into());
        }
        let now = self.clock.now();
        let when = mm_kernel::when::iso(now);
        let entry = |found: &MuteFound| undo_entry(&account, &thread_id, &found.unread, found.member.as_ref());
        let undo = MuteUndo { entry: &entry, group: undo_group, now };
        let Some(found) = self.book.mute(&account, &thread_id, &when, &undo)? else {
            return Ok(json!({"ok": true, "thread_id": thread_id}));
        };
        self.events.publish(AttentionEvent::ThreadMuted { account, thread_id: thread_id.clone() });
        if !found.unread.is_empty() {
            self.flags.flags_queued();
        }
        Ok(json!({"ok": true, "thread_id": thread_id}))
    }

    /// `POST /api/unmute`.
    pub fn unmute(&self, named: &Named) -> Result<Value, Failure> {
        let Some((account, thread_id)) = self.threads.target(named)? else {
            return Err(Problem::refused("bad mute target").into());
        };
        self.book.unmute(&account, &thread_id)?;
        self.events.publish(AttentionEvent::ThreadUnmuted { account, thread_id: thread_id.clone() });
        Ok(json!({"ok": true, "thread_id": thread_id}))
    }

    /// Undo of a mute: unmuted, the thread the entry names and the one its member is in now, and unread again what
    /// it marked read, here and on its server. (An entry from before muting told the server, which kept each member's
    /// `prev_seen`, is a day past what the stack keeps.) A read-only process refuses one that marked mail read
    /// (`READ_ONLY`), with nothing changed: those marks go back on the server.
    pub fn reverse(&self, entry: &Value) -> Result<(), Failure> {
        let text = |name: &str| entry.get(name).and_then(Value::as_str).unwrap_or_default();
        let member = entry.get("member").and_then(copy_named);
        let marked: Vec<Copy> = entry
            .get("unread")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(copy_named).collect())
            .unwrap_or_default();
        if self.read_only && !marked.is_empty() {
            return Err(READ_ONLY.into());
        }
        let when = mm_kernel::when::iso(self.clock.now());
        if self.book.unmute_reversed(text("account"), text("thread_id"), member.as_ref(), &marked, &when)? {
            self.flags.flags_queued();
        }
        Ok(())
    }
}

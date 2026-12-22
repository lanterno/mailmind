//! What Attention and Curation ask of the Mailbox's filing, and what the Mailbox's Undo and sync ask of them: a mute
//! or a woken snooze tells the change queue, a block trashes the copy it names, and Undo takes back a snooze, a mute
//! and a cleaned-up sender.

use std::sync::{Arc, OnceLock, Weak};

use mm_attention::muting::Muting;
use mm_attention::snoozing::Snoozing;
use mm_curation::ports::Trashed;
use mm_curation::screener::Screener;
use mm_kernel::errors::{Failure, Fault};
use mm_kernel::events::Topic;
use mm_kernel::log;
use mm_kernel::{MessageCopy, RowName};
use mm_mailbox::commands::MailCommands;
use mm_mailbox::filing::{Filed, Filing};
use mm_mailbox::folders::Folders;
use mm_mailbox::realtime::Realtime;
use mm_mailbox::stats::LiveStats;
use mm_mailbox::sync_ports::{AroundSync, Events, MailboxEvent};
use mm_mailbox::undo::Reverser;
use mm_store::curation::CurationStore;
use serde_json::{Value, json};

use crate::workers::Jobs;

/// What Attention queued on the change queue in its own block (a mute marking its thread read, a snooze waking read
/// mail unread), told to the Mailbox's filing: the worker starts on it, and the tray shows it.
#[derive(Debug)]
pub(crate) struct FilingFlags(pub(crate) Arc<Filing>);

impl mm_attention::ports::Flags for FilingFlags {
    fn flags_queued(&self) {
        self.0.left_to_the_worker();
    }
}

/// What Curation asks of the Mailbox: a blocked sender's copy trashed with nothing for Undo; a cleanup's trashing,
/// under its undo group, and the block's reversal on the undo stack beside it; the counts let go once a rule moved
/// them; and what expiry moved on a server told as a reconcile's prune.
#[derive(Debug)]
pub(crate) struct CurationFiling {
    pub(crate) filing: Arc<Filing>,
    pub(crate) stats: Arc<LiveStats>,
    /// Where the undo stack is kept.
    pub(crate) store: Arc<CurationStore>,
    pub(crate) folders: Arc<Folders>,
    pub(crate) events: Arc<dyn Events>,
}

impl mm_curation::ports::Filing for CurationFiling {
    fn trash_now(&self, pk: i64) -> Result<bool, Fault> {
        self.filing.trash_now(pk)
    }

    fn trash(&self, copies: &[MessageCopy], group: &str) -> Result<Trashed, Fault> {
        let rows: Vec<RowName> = copies.iter().cloned().map(RowName::from).collect();
        let Filed { taken, queued, failed, .. } = self.filing.file_rows_now("trash", &rows, group, None)?;
        Ok(Trashed { taken, queued, failed })
    }

    fn undo_push(&self, entries: &[Value], group: &str) -> Result<(), Fault> {
        self.store.push_undo(entries, group)
    }

    fn stats_changed(&self) {
        self.stats.invalidate();
    }

    fn folders_changed(&self, account: &str, moved: usize) -> Result<(), Fault> {
        self.stats.invalidate();
        self.folders.invalidate(Some(account))?;
        // The same refresh as a ghost prune: open lists drop the rows.
        self.events.publish(MailboxEvent::Page {
            topic: Topic::Reconcile,
            data: json!({"account": account, "pruned": moved}),
        });
        Ok(())
    }
}

/// Whether a reversal went back, as Undo hears it: one a refusal stopped didn't, and a fault goes on up.
fn went_back(done: Result<(), Failure>) -> Result<bool, Fault> {
    match done {
        Ok(()) => Ok(true),
        Err(Failure::Problem(_)) => Ok(false),
        Err(Failure::Fault(fault)) => Err(fault),
    }
}

/// Undo of a snooze (`Snoozing::reverse`).
#[derive(Debug)]
pub(crate) struct SnoozeReverser(pub(crate) Arc<Snoozing>);

impl Reverser for SnoozeReverser {
    fn reverses(&self, kind: &str) -> bool {
        kind == "snooze"
    }

    fn reverse(&self, entry: &Value) -> Result<bool, Fault> {
        went_back(self.0.reverse(entry))
    }
}

/// Undo of a mute (`Muting::reverse`).
#[derive(Debug)]
pub(crate) struct MuteReverser(pub(crate) Arc<Muting>);

impl Reverser for MuteReverser {
    fn reverses(&self, kind: &str) -> bool {
        kind == "mute"
    }

    fn reverse(&self, entry: &Value) -> Result<bool, Fault> {
        went_back(self.0.reverse(entry))
    }
}

/// Undo of a sender cleaned up (`Screener::reverse_block`, an `unblock` entry): the rule goes, and what it decided is
/// classified again.
#[derive(Debug)]
pub(crate) struct UnblockReverser(pub(crate) Arc<Screener>);

impl Reverser for UnblockReverser {
    fn reverses(&self, kind: &str) -> bool {
        kind == "unblock"
    }

    fn reverse(&self, entry: &Value) -> Result<bool, Fault> {
        let token = entry.get("token").and_then(Value::as_str).unwrap_or_default();
        Ok(self.0.reverse_block(token))
    }
}

/// What a sync round asks of the others (`Syncing`'s Attention, and its kick): what is snoozed and due wakes first,
/// new mail kicks the job that triages it, where this process runs one, a server that answers again lets the
/// changes queued for it go and has its IDLE worker connect now, and one that couldn't be reached outside a sync has
/// the sync run now.
#[derive(Debug)]
pub(crate) struct AroundRounds {
    pub(crate) snoozing: Arc<Snoozing>,
    pub(crate) jobs: Arc<Jobs>,
    pub(crate) commands: Arc<MailCommands>,
    /// IDLE's workers, made after the sync that holds this (`bind_realtime`).
    pub(crate) realtime: OnceLock<Weak<Realtime>>,
}

impl AroundRounds {
    /// IDLE's workers, once they are made: a server that answers again hurries its worker from then on.
    pub(crate) fn bind_realtime(&self, realtime: &Arc<Realtime>) {
        let _ = self.realtime.set(Arc::downgrade(realtime));
    }
}

impl AroundSync for AroundRounds {
    fn wake_due(&self) {
        if let Err(failure) = self.snoozing.wake_due() {
            let class = match &failure {
                Failure::Fault(fault) => fault.class,
                Failure::Problem(_) => "Problem",
            };
            log::warning("snooze", "tick error", &[], Some(class));
        }
    }

    fn new_mail(&self) {
        self.jobs.kick("assess");
    }

    fn older_to_read(&self) -> bool {
        self.jobs.kick(crate::workers::OLDER_MAIL);
        self.jobs.names().contains(&crate::workers::OLDER_MAIL)
    }

    fn server_back(&self, account: &str) {
        if let Err(fault) = self.commands.release(account) {
            log::warning("commands", "the changes waiting for a server weren't let go", &[], Some(fault.class));
        }
        if let Some(realtime) = self.realtime.get().and_then(Weak::upgrade) {
            realtime.hurry(account);
        }
    }

    fn sync_soon(&self) {
        self.jobs.kick("sync");
    }
}

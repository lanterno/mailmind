//! What the contexts say happened, heard: each told to the open tabs under its topic's name, and the counts
//! `/api/stats` keeps let go when it moved them.

use std::sync::Arc;

use mm_attention::events::AttentionEvent;
use mm_compose::events::ComposeEvent;
use mm_kernel::events::{Events as _, Topic};
use mm_kernel::log;
use mm_mailbox::folders::Folders;
use mm_mailbox::stats::LiveStats;
use mm_mailbox::sync_ports::MailboxEvent;
use serde_json::json;

use crate::events::Hub;

const TAG: &str = "events";

/// Where the Mailbox's and Attention's events go: the hub, and the counts and badges they move.
#[derive(Debug)]
pub(crate) struct Heard {
    pub(crate) hub: Arc<Hub>,
    pub(crate) stats: Arc<LiveStats>,
    pub(crate) folders: Arc<Folders>,
}

impl mm_mailbox::sync_ports::Events for Heard {
    fn publish(&self, event: MailboxEvent) {
        match event {
            // Mail read or starred elsewhere shows on a list that's open, and in the counts (Curate's card among them).
            MailboxEvent::FlagsChanged { account, folder, changed } => {
                self.stats.invalidate();
                self.hub.publish(Topic::FlagsChanged, json!({"account": account, "folder": folder, "count": changed}));
            }
            // A queued change landed: the counts and lists may differ.
            MailboxEvent::Applied { .. } => {
                self.stats.invalidate();
                self.hub.publish(Topic::CommandsChanged, json!({}));
            }
            // A change won't happen, and its message is back: the clients say so, in the tray's words for why.
            MailboxEvent::Restored { kind, why, .. } => {
                self.stats.invalidate();
                self.hub.publish(Topic::CommandsChanged, json!({"given_back": {"op": kind, "why": why}}));
            }
            MailboxEvent::Page { topic, data } => {
                if topic == Topic::UndoDone {
                    // Undo put a message back or took one away: the counts, and the rail's badges.
                    self.stats.invalidate();
                    if let Err(fault) = self.folders.invalidate(None) {
                        log::warning(TAG, "the rail's counts kept couldn't go", &[], Some(fault.class));
                    }
                }
                self.hub.publish(topic, data);
            }
        }
    }
}

/// What happened to an account, heard by its logins: a refusal holds its login back, and a change or a removal lets
/// the next try go. A removal stops each sync reading its mail at its next message, and the sync keeps nothing of how
/// the account's syncs went. The page hears of a removal as its route answers; IDLE's workers hear the rest after this
/// (`idle_wiring::IdleHeard`).
#[derive(Debug)]
pub(crate) struct AccountsHeard {
    pub(crate) logins: Arc<mm_accounts::logins::Logins>,
    pub(crate) flights: Arc<mm_mailbox::flights::Flights>,
    pub(crate) live_sync: Arc<crate::wiring::LiveSync>,
}

impl mm_accounts::ports::AccountEvents for AccountsHeard {
    fn publish(&self, change: mm_accounts::ports::AccountChange) {
        use mm_accounts::ports::AccountChange::{Added, Changed, CredentialsRejected, Removed};
        match &change {
            CredentialsRejected(email, login) => self.logins.rejected(email, *login),
            Changed(_) => self.logins.changed(&change),
            Removed(email) => {
                self.flights.stop(email);
                self.live_sync.removed(email);
                self.logins.changed(&change);
            }
            Added(_) => {}
        }
    }
}

impl mm_attention::ports::Events for Heard {
    fn publish(&self, event: AttentionEvent) {
        match event {
            AttentionEvent::SnoozeSet { .. } | AttentionEvent::SnoozeLifted { .. } => self.stats.invalidate(),
            // Snoozed mail pops back into an open inbox.
            AttentionEvent::SnoozeWoke { count, accounts } => {
                self.stats.invalidate();
                self.hub.publish(Topic::SnoozeWake, json!({"count": count, "accounts": accounts}));
            }
            AttentionEvent::ThreadMuted { account, .. } | AttentionEvent::ThreadUnmuted { account, .. } => {
                self.stats.invalidate();
                self.hub.publish(Topic::Mute, json!({"account": account}));
            }
            AttentionEvent::FollowUpsChanged { count } => {
                self.stats.invalidate();
                self.hub.publish(Topic::Followup, json!({"count": count}));
            }
            AttentionEvent::FollowUpDismissed { account, .. } => {
                self.stats.invalidate();
                self.hub.publish(Topic::Followup, json!({"account": account}));
            }
            AttentionEvent::ReplyLaterChanged { account, .. } => {
                self.hub.publish(Topic::Followup, json!({"account": account}));
            }
            AttentionEvent::TasksChanged => self.hub.publish(Topic::TasksChanged, json!({})),
        }
    }
}

impl mm_compose::sending_ports::Events for Heard {
    fn publish(&self, event: ComposeEvent) {
        match event {
            // A queued send went out or failed a try: the tray and the counts.
            ComposeEvent::Sent { .. } | ComposeEvent::Failed { .. } => {
                self.stats.invalidate();
                self.hub.publish(Topic::Outbox, json!({}));
            }
            // A send's draft left the server: a list of its folder on screen loads again.
            ComposeEvent::DraftCopyRemoved { account, folder } => {
                self.hub.publish(Topic::Reconcile, json!({"account": account, "folder": folder, "pruned": 1}));
            }
        }
    }
}

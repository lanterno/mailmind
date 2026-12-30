//! The reads a person waits on, as the app holds them: the lists and a conversation, a message opened, the digest,
//! an export, the outbox, the documents. `App` holds one `Reading`, which `App::assemble` makes
//! here from the adapters it made.

use std::sync::Arc;

use mm_compose::drafts::Drafts;
use mm_compose::outbox::Outbox;
use mm_discovery::documents::DocumentHub;
use mm_discovery::senders::SenderFacts;
use mm_mailbox::bodies::Bodies;
use mm_mailbox::digest::Digest;
use mm_mailbox::folders::Folders;
use mm_mailbox::lists::Lists;
use mm_mailbox::ports::{BodyFetch, FolderSyncs};
use mm_store::Database;
use mm_store::discovery::DiscoveryStore;
use mm_store::export::Exports;

use crate::app::Seams;
use crate::environment::Environment;
use crate::wiring::{DraftsFolder, KnownAccounts, MessageOpening};

#[derive(Debug)]
pub struct Reading {
    pub lists: Lists,
    pub bodies: Bodies,
    pub digest: Digest,
    pub exports: Exports,
    pub outbox: Outbox,
    pub documents: DocumentHub,
}

/// What `Reading::assemble` binds: the adapters `App::assemble` made.
pub(crate) struct Adapters {
    pub(crate) accounts: Arc<KnownAccounts>,
    pub(crate) database: Arc<Database>,
    /// A folder's sync as it opens.
    pub(crate) syncs: Arc<dyn FolderSyncs>,
    /// How AI stands, which the digest says.
    pub(crate) ai: Arc<dyn mm_mailbox::ports::AiStatus>,
    pub(crate) folders: Arc<Folders>,
    /// The calendar's reading of the invite a message opens with.
    pub(crate) invites: mm_calendar::invites::Invites,
    /// A message's body, fetched from its server where it isn't stored.
    pub(crate) fetch: Arc<dyn BodyFetch>,
    /// How the sync stands now, for the digest.
    pub(crate) live_sync: Arc<crate::wiring::LiveSync>,
    /// The person's, whose days the lists' "yesterday" counts.
    pub(crate) zone: Arc<dyn mm_kernel::zone::Zone>,
    /// The senders whose images load without asking, which a message opened says of its own.
    pub(crate) image_senders: Arc<mm_mailbox::image_senders::ImageSenders>,
    /// Whether the database itself may be downloaded: not by a webmail person (`Exports::without_snapshots`).
    pub(crate) snapshots: bool,
    /// The mail server whose word is taken on who sent a message (`Assembly::verdicts_by`).
    pub(crate) verdicts_by: Option<String>,
}

impl Reading {
    pub(crate) fn assemble(made: Adapters, environment: &Environment, seams: &Seams) -> Reading {
        let Adapters {
            accounts,
            database,
            syncs,
            ai,
            folders,
            invites,
            fetch,
            live_sync,
            zone,
            image_senders,
            snapshots,
            verdicts_by,
        } = made;
        let clock = seams.clock.clone();
        let opening = MessageOpening {
            drafts: Drafts::new(database.clone(), Arc::new(DraftsFolder(folders)), clock.clone()),
            senders: SenderFacts::new(Arc::new(DiscoveryStore::new(database.clone(), clock.clone())), clock.clone()),
            invites,
        };
        let exports = Exports::new(database.clone(), seams.outside.clone(), clock.clone(), environment.temporary());
        let exports = if snapshots { exports } else { exports.without_snapshots() };
        exports.sweep_left_behind();
        Reading {
            exports,
            lists: Lists::new(accounts.clone(), database.clone(), database.clone(), syncs, clock.clone(), zone.clone()),
            bodies: Bodies::new(
                database.clone(),
                fetch,
                Arc::new(opening),
                seams.sanitizer.clone(),
                image_senders,
                crate::pdf_pages::renderer(),
                verdicts_by,
            ),
            documents: DocumentHub::new(database.clone(), accounts.clone(), clock.clone(), zone.clone()),
            outbox: Outbox::new(database.clone(), clock.clone(), environment.profile() == "full"),
            digest: Digest::new(accounts, database, live_sync, ai, environment.profile(), clock, zone),
        }
    }
}

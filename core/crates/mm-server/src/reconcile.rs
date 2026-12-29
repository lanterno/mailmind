//! A webmail install's people kept in step with its directory, Stalwart's accounts as the read-only API key lists them
//! (`mm_stalwart::directory`): as the install starts, and nightly at 03:00 UTC (the containers run in UTC) with a
//! jitter of up to half an hour.
//!
//! A listing that is in doubt changes nothing: one that errors, one the directory couldn't give whole, or one that is
//! empty while people are known here. One that leaves out more than one in five of the people known here (and more
//! than one) is a large drop: the people it lists are seen to as below, and those it leaves out are left as they were,
//! unless the admin has said the drop is real (`InstallConfig::accept_drop_until`, a day at most a week ahead). The
//! watch code `reconcile_refused` is raised for the health check instead, until a run is trusted again. A refused run
//! is tried again a few times within the half hour (`retry_after`), so a mail server still starting doesn't hold it
//! until the next night.
//!
//! A trusted listing, for each person with a folder here (a person is named in it by `People::id` of its `sub`):
//! - Disabled: their sessions ended and their App closed; their folder kept. Re-enabled, they open again at their next
//!   sign-in, or as the install starts.
//! - Named by another address than their folder is bound to: their sessions ended, their App closed, and the folder
//!   marked `identity_conflict`, which the install's start leaves closed; nothing is ever deleted for it. The mark goes
//!   once the directory names their address again.
//! - Absent: the first run marks them `absent` (the day, and a count); the next run that finds them absent too, on a
//!   later day than the first, writes the tombstone `removed` with the day, ends their sessions and closes their App. Listed again before that, the mark
//!   goes. A tombstone stays: the folder is deleted once `retention_days` (never under 7, 30 when unset) have passed
//!   since its day, by a nightly run, never by the run as the install starts.
//!
//! The log says how many, never who.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use mm_kernel::log::{self, Field};
use mm_kernel::seams::Moment;
use mm_kernel::when::{civil, days_from_civil};
use mm_stalwart::directory::{Directory, DirectoryError, Listing};
use mm_stalwart::oidc::Issuer;
use serde_json::{Value, json};

use crate::app::Seams;
use crate::front::Front;
use crate::people::{ABSENT, IDENTITY_CONFLICT, People, PersonId, REMOVED};

const TAG: &str = "reconcile";
/// The watch code raised while the directory's listing is in doubt.
pub const REFUSED: &str = "reconcile_refused";
/// The install's sealed item holding the read-only API key the directory is listed with.
pub const API_KEY_ITEM: &str = "stalwart-api-key";
/// The hour of the day, UTC, the nightly run is due at.
pub const NIGHTLY_HOUR: i64 = 3;
/// The longest the nightly run waits past its hour, so installs don't all ask at once.
pub const JITTER: Duration = Duration::from_secs(30 * 60);
/// How many absences in a row, the last on a later day than the first, tombstone a person.
const ABSENCES: u32 = 2;
/// How many times a refused run is tried again before the next night's.
pub const RETRIES: u32 = 5;
/// The furthest ahead an admin's acceptance of a large drop may name a day and still count.
const ACCEPT_DAYS: i64 = 7;
const DAY: i64 = 86_400;

/// Where a listing of the install's people comes from: Stalwart's directory, or a test's.
pub trait PeopleDirectory: Send + Sync + fmt::Debug {
    fn list(&self) -> Result<Listing, DirectoryError>;
}

impl PeopleDirectory for Directory {
    fn list(&self) -> Result<Listing, DirectoryError> {
        Directory::list(self)
    }
}

/// Which run: the one as the install starts deletes no folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    Start,
    Nightly,
}

/// What one run did, in counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reconciled {
    /// Why the listing was in doubt and nothing was done: a fixed class.
    pub refused: Option<&'static str>,
    /// People with a folder here, tombstoned or not.
    pub known: usize,
    /// Disabled people whose App was closed this run.
    pub disabled: usize,
    /// People named by another address than their folder is bound to.
    pub conflicts: usize,
    /// People found absent for the first time.
    pub absent: usize,
    /// People listed again after an absence.
    pub back: usize,
    /// People tombstoned this run.
    pub removed: usize,
    /// Tombstoned folders deleted this run.
    pub deleted: usize,
}

impl Reconciled {
    /// As JSON, for the test server's line.
    pub fn to_json(&self) -> Value {
        json!({
            "refused": self.refused, "known": self.known, "disabled": self.disabled, "conflicts": self.conflicts,
            "absent": self.absent, "back": self.back, "removed": self.removed, "deleted": self.deleted,
        })
    }
}

/// Reconcile, for an install's people against its directory.
pub struct Reconcile {
    people: Arc<People>,
    directory: Option<Arc<dyn PeopleDirectory>>,
    /// The issuer people's ids are drawn under, as the front draws them.
    issuer: String,
    /// What ends every session of a person, and their event streams.
    end_sessions: Arc<dyn Fn(&PersonId) + Send + Sync>,
}

impl fmt::Debug for Reconcile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reconcile").field("directory", &self.directory).finish_non_exhaustive()
    }
}

impl Reconcile {
    /// Reconcile for `people` against `directory`, their ids drawn under `issuer`; `end_sessions` ends a person's
    /// sessions. With no directory (the API key isn't sealed) every run is refused.
    pub fn new(
        people: Arc<People>,
        directory: Option<Arc<dyn PeopleDirectory>>,
        issuer: &str,
        end_sessions: Arc<dyn Fn(&PersonId) + Send + Sync>,
    ) -> Reconcile {
        Reconcile { people, directory, issuer: issuer.to_owned(), end_sessions }
    }

    /// Reconcile for `front`'s people against the directory of `issuer`, reached on its back channel `via` with the
    /// install's sealed API key, each person's sessions ended through the front. Without the key, or with a directory
    /// that can't be made, every run is refused, which the health check shows.
    pub fn for_front(front: &Arc<Front>, issuer: &str, via: &str, seams: &Seams) -> Reconcile {
        let key = seams.keychain.find(API_KEY_ITEM).ok().flatten();
        if key.is_none() {
            log::warning(
                TAG,
                "the mail server's API key isn't sealed: people won't be reconciled",
                &[],
                Some("no_api_key"),
            );
        }
        let directory = key.and_then(|key| {
            let named = Issuer::new(issuer, via).ok()?;
            let directory = Directory::new(&named, key, seams.outside.clone()).ok()?;
            Some(Arc::new(directory) as Arc<dyn PeopleDirectory>)
        });
        // The admin routes ask the same directory who is an admin, and see each listing reconcile makes.
        let directory = directory.map(|directory| front.admin().watch(directory));
        let ending = front.clone();
        let end_sessions = Arc::new(move |id: &PersonId| {
            ending.sessions().end_person(id.expose());
        });
        Reconcile::new(front.people().clone(), directory, issuer, end_sessions)
    }

    /// One run. It blocks: call it off the runtime.
    pub fn run(&self, run: Run) -> Reconciled {
        let known: Vec<PersonId> = self.people.ids();
        let mut done = Reconciled { known: known.len(), ..Reconciled::default() };
        let live: Vec<&PersonId> = known.iter().filter(|id| !self.people.removed(id)).collect();
        let listing = match &self.directory {
            None => Err("no_api_key"),
            Some(directory) => directory.list().map_err(|error| match error {
                DirectoryError::Unreachable(_) => "unreachable",
                DirectoryError::Refused(_) => "refused",
            }),
        };
        let listing = match listing {
            Ok(listing) if !listing.complete => Err("incomplete"),
            Ok(listing) if listing.people.is_empty() && !live.is_empty() => Err("empty"),
            other => other,
        };
        let listing = match listing {
            Ok(listing) => listing,
            Err(class) => return self.refused(done, class),
        };
        let listed: HashMap<PersonId, &mm_stalwart::directory::Person> =
            listing.people.iter().map(|person| (self.people.id(&self.issuer, &person.sub), person)).collect();
        let today = day_of(self.people.seams().clock.now());
        let missing = live.iter().filter(|id| !listed.contains_key(**id)).count();
        let large = missing > (live.len() / 5).max(1) && !self.drop_accepted(today);
        for id in live {
            match listed.get(id) {
                Some(person) => self.present(id, person, &mut done),
                None if !large => self.absent(id, today, &mut done),
                None => {}
            }
        }
        if large {
            self.logged(&done);
            return self.refused(done, "large_drop");
        }
        self.people.set_watch(REFUSED, false);
        if run == Run::Nightly {
            let keep = i64::from(self.people.install_config().retention_days());
            for id in known.iter().filter(|id| self.people.removed(id)) {
                let Some(since) = read_day(&self.people.folder(id).join(REMOVED)) else { continue };
                if today - since >= keep && self.delete(id) {
                    done.deleted += 1;
                }
            }
        }
        self.logged(&done);
        done
    }

    /// Whether the admin has said a large drop is real, through a day no earlier than `today` and at most a week on.
    fn drop_accepted(&self, today: i64) -> bool {
        let until = self.people.install_config().accept_drop_until().as_deref().and_then(parse_day);
        until.is_some_and(|until| (today..=today + ACCEPT_DAYS).contains(&until))
    }

    /// A run that removed no one: the watch code raised, and the class logged.
    fn refused(&self, mut done: Reconciled, class: &'static str) -> Reconciled {
        self.people.set_watch(REFUSED, true);
        log::warning(
            TAG,
            "the directory's listing was in doubt: %(count)s people were left as they were",
            &[(Field::Count, &done.known.to_string())],
            Some(class),
        );
        done.refused = Some(class);
        done
    }

    /// `id`, whom the directory lists as `person`.
    fn present(&self, id: &PersonId, person: &mm_stalwart::directory::Person, done: &mut Reconciled) {
        let folder = self.people.folder(id);
        if self.remove_file(&folder.join(ABSENT)) {
            done.back += 1;
        }
        let conflict = folder.join(IDENTITY_CONFLICT);
        match self.people.bound_to(id) {
            Some((_, email)) if !email.eq_ignore_ascii_case(&person.email) => {
                done.conflicts += 1;
                if !self.people.conflicted(id) {
                    let _ = self.write_file(&conflict, &day_text(day_of(self.people.seams().clock.now())));
                }
                self.shut(id);
                return;
            }
            Some(_) => {
                self.remove_file(&conflict);
            }
            None => {}
        }
        if person.disabled && self.shut(id) {
            done.disabled += 1;
        }
    }

    /// `id`, whom the directory doesn't list: marked absent, or tombstoned when they were already.
    fn absent(&self, id: &PersonId, today: i64, done: &mut Reconciled) {
        let folder = self.people.folder(id);
        let marked = std::fs::read(folder.join(ABSENT)).ok().and_then(|raw| serde_json::from_slice::<Value>(&raw).ok());
        let count = marked.as_ref().and_then(|m| m.get("count")).and_then(Value::as_u64).unwrap_or(0);
        let count = u32::try_from(count).unwrap_or(u32::MAX).saturating_add(1);
        let since = marked.as_ref().and_then(|m| m.get("since")).and_then(Value::as_str).and_then(parse_day);
        let since = since.unwrap_or(today);
        if count < ABSENCES || today <= since {
            let mark = json!({"since": day_text(since), "count": count.min(ABSENCES)});
            if self.write_file(&folder.join(ABSENT), &mark.to_string()) && marked.is_none() {
                done.absent += 1;
            }
            return;
        }
        if self.write_file(&folder.join(REMOVED), &day_text(today)) {
            self.remove_file(&folder.join(ABSENT));
            self.shut(id);
            done.removed += 1;
        }
    }

    /// `id`'s sessions ended and their App closed: whether one was open.
    fn shut(&self, id: &PersonId) -> bool {
        (self.end_sessions)(id);
        self.people.close(id)
    }

    /// `id`'s tombstoned folder deleted, their App closed first should one be open.
    fn delete(&self, id: &PersonId) -> bool {
        self.shut(id);
        let folder = self.people.folder(id);
        if self.people.seams().outside.open(&folder).is_err() {
            return false;
        }
        std::fs::remove_dir_all(&folder).is_ok()
    }

    fn write_file(&self, path: &Path, text: &str) -> bool {
        if self.people.seams().outside.open(path).is_err() {
            return false;
        }
        let written = std::fs::write(path, text.as_bytes());
        if written.is_err() {
            log::warning(TAG, "a person's mark couldn't be written", &[], Some("not_written"));
        }
        written.is_ok()
    }

    /// `path` removed: whether it was there.
    fn remove_file(&self, path: &Path) -> bool {
        if path.symlink_metadata().is_err() || self.people.seams().outside.open(path).is_err() {
            return false;
        }
        std::fs::remove_file(path).is_ok()
    }

    fn logged(&self, done: &Reconciled) {
        let lines: [(usize, &'static str); 6] = [
            (done.disabled, "%(count)s disabled people's mail was closed"),
            (done.conflicts, "%(count)s people are named by another address than their mail was opened for"),
            (done.absent, "%(count)s people are missing from the directory for the first time"),
            (done.back, "%(count)s people missing before are in the directory again"),
            (done.removed, "%(count)s people missing twice were removed"),
            (done.deleted, "%(count)s removed people's folders were deleted, their days kept up"),
        ];
        for (count, message) in lines.into_iter().filter(|(count, _)| *count > 0) {
            log::info(TAG, message, &[(Field::Count, &count.to_string())]);
        }
        log::info(
            TAG,
            "%(count)s people were reconciled with the directory",
            &[(Field::Count, &done.known.to_string())],
        );
    }

    /// `run`, and again after each refusal as `retry_after` says.
    async fn run_retrying(self: &Arc<Self>, run: Run) {
        for attempt in 0.. {
            let running = self.clone();
            let done = tokio::task::spawn_blocking(move || running.run(run)).await;
            let refused = done.map_or(true, |done| done.refused.is_some());
            match retry_after(attempt).filter(|_| refused) {
                Some(wait) => tokio::time::sleep(wait).await,
                None => return,
            }
        }
    }

    /// The run as the install starts, then each night's until the task is aborted.
    pub fn nightly(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            self.run_retrying(Run::Start).await;
            loop {
                let mut drawn = [0u8; 8];
                let jitter = match getrandom::fill(&mut drawn) {
                    Ok(()) => u64::from_le_bytes(drawn) % JITTER.as_secs().max(1),
                    Err(_) => 0,
                };
                tokio::time::sleep(until_next(self.people.seams().clock.now(), Duration::from_secs(jitter))).await;
                self.run_retrying(Run::Nightly).await;
            }
        })
    }
}

/// How long to wait before trying again a run refused after `attempt` tries again (0 for the first run): 30 seconds,
/// in which a mail server that started beside MailMind is up (Stalwart takes 15 where the server's DNS resolver doesn't
/// validate DNSSEC, which it waits to find out), then two minutes after the first, then 4, 8 and 16 minutes more, then
/// None, and the run waits for the next night.
pub fn retry_after(attempt: u32) -> Option<Duration> {
    match attempt {
        0 => Some(Duration::from_secs(30)),
        1 => Some(Duration::from_secs(90)),
        _ => (attempt < RETRIES).then(|| Duration::from_secs(60 << attempt)),
    }
}

/// How long from `now` until the next 03:00 UTC after it, and `jitter` past that.
pub fn until_next(now: Moment, jitter: Duration) -> Duration {
    let seconds = now.whole_seconds();
    let due = seconds.div_euclid(DAY) * DAY + NIGHTLY_HOUR * 3600;
    let due = if due > seconds { due } else { due + DAY };
    Duration::from_secs(u64::try_from(due - seconds).unwrap_or(0)) + jitter
}

/// The day `at` is in, UTC, as days since 1970-01-01.
fn day_of(at: Moment) -> i64 {
    at.whole_seconds().div_euclid(DAY)
}

/// `2026-12-06`.
fn day_text(day: i64) -> String {
    let (year, month, date) = civil(day);
    format!("{year:04}-{month:02}-{date:02}")
}

/// The day a mark's file holds, written `2026-12-06`; None for one that holds none.
fn read_day(path: &Path) -> Option<i64> {
    parse_day(&std::fs::read_to_string(path).ok()?)
}

/// The day `text` says, written `2026-12-06`.
fn parse_day(text: &str) -> Option<i64> {
    let mut parts = text.trim().splitn(3, '-');
    let year = parts.next()?.parse::<i64>().ok()?;
    let month = parts.next()?.parse::<u32>().ok().filter(|m| (1..=12).contains(m))?;
    let date = parts.next()?.parse::<u32>().ok().filter(|d| (1..=31).contains(d))?;
    Some(days_from_civil(year, month, date))
}

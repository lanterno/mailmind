//! The database as this server opens it: its key, made with the database when there is neither, and the database
//! itself, made over a data directory with none and brought to the newest version by the core's migrations
//! (`mm_store::migrate`). One the core can't upgrade (older than the Python app's version 51, or newer than the core)
//! is refused, in words a person can act on, with the kind of way on it has (`NotStarted`), which a shell offers its
//! buttons by: its words may change, the kind doesn't.

use std::path::Path;
use std::sync::Arc;

use mm_accounts::credential::DATABASE_KEY_ITEM;
use mm_kernel::seams::{Clock, Keychain, Outside, Secret};
use mm_store::migrate::{BASE, NotReady, SQLITE_NEEDED};
use mm_store::schema::VERSION;
use mm_store::{Database, DbKey};

use crate::app::Seams;
use crate::environment::Environment;
use crate::people::PersonId;
use crate::sealed_keychain::{FOLDER as SEALED, SealedKeychain};

/// What `db check-upgrade`, which only a developer runs, says of a key it can't find.
const NO_KEY: &str = "no database key: MAILMIND_DB_KEY isn't set, and the Keychain can't give one";
/// What a start says of a key it can't have, in a person's words, since the Mac app's window shows them as they are:
/// the database is there and the Keychain has no key to it, or didn't answer, or wouldn't keep a new one; or what it
/// holds isn't a key.
const NOT_KEPT: &str = "MailMind's key to this Mac's copy of your mail isn't in your Keychain, so the copy can't be \
                        read. Start Fresh makes a new copy from your mail's servers.";
const NOT_GIVEN: &str = "Your Keychain didn't give MailMind the key to this Mac's copy of your mail. Unlock your \
                         login Keychain when macOS asks, then open MailMind again.";
const NOT_TAKEN: &str = "Your Keychain wouldn't keep MailMind's key, so no copy of your mail was made on this Mac. \
                         Unlock your login Keychain when macOS asks, then open MailMind again.";
const NOT_A_KEY: &str = "What your Keychain holds as MailMind's key to this Mac's copy of your mail isn't one, so the \
                         copy can't be read. Start Fresh makes a new copy from your mail's servers.";
/// What MAILMIND_DB_KEY holds isn't a key: only a developer, a test or the demo sets it.
const NOT_A_VARIABLE_KEY: &str = "MAILMIND_DB_KEY isn't 64 hex digits.";

/// What way on a start that failed has, as a shell offers it. A shell chooses its buttons by this, never by the words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FailureKind {
    /// A new copy of the mail fixes it: this copy can't be read, or is too old to upgrade. Start Fresh moves it aside
    /// and makes a new one, and opening again without that changes nothing.
    StartFresh,
    /// Opening again may work once the step the words name is taken: the Keychain unlocked, room made on the disk, an
    /// upgrade tried again. A new copy wouldn't help, or would leave behind what the copy holds.
    TryAgain,
    /// Neither: a copy a newer MailMind made, a build that can't run, or what only a developer or a test meets.
    Other,
}

/// Why the app didn't start: the kind of way on, and words a person can act on, naming no secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotStarted {
    pub kind: FailureKind,
    pub why: String,
}

impl NotStarted {
    fn start_fresh(why: &str) -> NotStarted {
        NotStarted { kind: FailureKind::StartFresh, why: why.into() }
    }

    pub fn try_again(why: &str) -> NotStarted {
        NotStarted { kind: FailureKind::TryAgain, why: why.into() }
    }
}

impl std::fmt::Display for NotStarted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

/// Words with no way on of their own: what only a developer or a test meets, or a build that can't run.
impl From<String> for NotStarted {
    fn from(why: String) -> NotStarted {
        NotStarted { kind: FailureKind::Other, why }
    }
}

impl From<&str> for NotStarted {
    fn from(why: &str) -> NotStarted {
        NotStarted::from(why.to_owned())
    }
}

/// The words alone, for what only says them (`mailmind-server` on the command line).
impl From<NotStarted> for String {
    fn from(not: NotStarted) -> String {
        not.why
    }
}

/// The database's key: MAILMIND_DB_KEY's, else the Keychain's. With neither, and no database yet, a new one, kept in
/// the Keychain first. A database that is there and has no key stays unread: a key made for it would
/// open nothing. An item that isn't a key opens no database: with none there (Start Fresh moved it aside), it gives way
/// to a new key, so a start after Start Fresh doesn't refuse again over the same item.
pub(crate) fn key(environment: &Environment, path: &Path, seams: &Seams) -> Result<DbKey, NotStarted> {
    if let Some(given) = environment.db_key() {
        return DbKey::from_hex(given.expose()).map_err(|_| NOT_A_VARIABLE_KEY.into());
    }
    let held = match seams.keychain.find(DATABASE_KEY_ITEM) {
        Ok(Some(key)) if is_a_key(&key) => key,
        Ok(Some(_)) if no_database(path, &*seams.outside) => replaced(&*seams.keychain)?,
        Ok(Some(_)) => return Err(NotStarted::start_fresh(NOT_A_KEY)),
        Ok(None) if no_database(path, &*seams.outside) => made(&*seams.keychain)?,
        Ok(None) => return Err(NotStarted::start_fresh(NOT_KEPT)),
        Err(_) => return Err(NotStarted::try_again(NOT_GIVEN)),
    };
    DbKey::from_hex(held.expose()).map_err(|_| NotStarted::start_fresh(NOT_A_KEY))
}

fn is_a_key(held: &Secret) -> bool {
    DbKey::from_hex(held.expose()).is_ok()
}

/// `said`, a start's refusal, as `mailmind-server` says it on the command line: a key's words with where a developer
/// gives one in the Keychain's place.
pub fn on_the_command_line(said: &str) -> String {
    if [NOT_KEPT, NOT_GIVEN, NOT_TAKEN, NOT_A_KEY].contains(&said) {
        format!("{said} (MAILMIND_DB_KEY, when it is set, gives the key in the Keychain's place.)")
    } else {
        said.to_owned()
    }
}

/// The database's key as `key` finds it, but never made: for what only reads a database (`db check-upgrade`).
pub(crate) fn existing_key(environment: &Environment, seams: &Seams) -> Result<DbKey, String> {
    let held = match environment.db_key() {
        Some(key) => key,
        None => seams.keychain.find(DATABASE_KEY_ITEM).ok().flatten().ok_or(NO_KEY)?,
    };
    DbKey::from_hex(held.expose()).map_err(|_| "the database key isn't 64 hex digits".into())
}

/// A webmail person's database key as their App finds it, but never made: the item in their own sealed items
/// (`folder`'s `sealed`), under the key derived for `id` from the install's in `key_file`
/// (`SealedKeychain::open_for`). A person with no sealed items has no key: none are made for them. What it says
/// names neither the person nor their folder.
pub(crate) fn existing_person_key(
    key_file: &Path,
    folder: &Path,
    id: &PersonId,
    outside: Arc<dyn Outside>,
) -> Result<DbKey, String> {
    const NO_PERSON_KEY: &str = "their database key isn't in their sealed items";
    let sealed = folder.join(SEALED);
    if !sealed.is_dir() {
        return Err(NO_PERSON_KEY.into());
    }
    let keychain = SealedKeychain::open_for(key_file, &sealed, id.expose().as_bytes(), outside)?;
    let held = keychain.find(DATABASE_KEY_ITEM).ok().flatten().ok_or(NO_PERSON_KEY)?;
    DbKey::from_hex(held.expose()).map_err(|_| "their database key isn't 64 hex digits".into())
}

/// Whether there is no database at `path` yet: no file, or an empty one.
fn no_database(path: &Path, outside: &dyn Outside) -> bool {
    outside.open(path).is_ok() && std::fs::metadata(path).map_or(true, |found| found.len() == 0)
}

/// A new key from the system's random source, kept in the Keychain only where it holds none (`Keychain::put_new`),
/// never in place of one. What the Keychain holds after is the key, whoever put it there: of two servers starting at
/// once over a Mac with neither key nor database, the second finds the first's kept already, leaves it, and opens the
/// database with it. A key that replaced the first's would leave the database the first made with no key anywhere.
fn made(keychain: &dyn Keychain) -> Result<Secret, NotStarted> {
    let key = DbKey::filled(getrandom::fill).map_err(|_| "the system's random source failed")?;
    keychain.put_new(DATABASE_KEY_ITEM, &key.hex()).map_err(|_| NotStarted::try_again(NOT_TAKEN))?;
    keychain.find(DATABASE_KEY_ITEM).ok().flatten().ok_or_else(|| NotStarted::try_again(NOT_TAKEN))
}

/// The Keychain's item that isn't a key taken out, and a new key made in its place, as `made` makes one where there is
/// none. Read again first: another start at once may have put a key there already, and that one stays.
fn replaced(keychain: &dyn Keychain) -> Result<Secret, NotStarted> {
    match keychain.find(DATABASE_KEY_ITEM) {
        Ok(Some(key)) if is_a_key(&key) => return Ok(key),
        Ok(_) => {}
        Err(_) => return Err(NotStarted::try_again(NOT_GIVEN)),
    }
    keychain.delete(DATABASE_KEY_ITEM).map_err(|_| NotStarted::try_again(NOT_TAKEN))?;
    made(keychain)
}

/// Nothing when the database is ready: made if there was none, and upgraded to `VERSION`, a copy taken first and
/// named for `clock`'s time. Otherwise what to do, and its kind.
pub(crate) fn ready(database: &Database, clock: &dyn Clock) -> Result<(), NotStarted> {
    database.ready(clock).map(|_| ()).map_err(|not| NotStarted { kind: kind(&not), why: said(&not) })
}

/// The way on from a database that isn't ready: a new copy for one this MailMind can't read or upgrade, opening again
/// for what may pass (the disk, a backup, an upgrade that failed and left the copy as it was), and neither for a copy
/// a newer MailMind made or a build whose SQLite is too old.
fn kind(not: &NotReady) -> FailureKind {
    match not {
        NotReady::Older(_) | NotReady::KeyDoesNotFit => FailureKind::StartFresh,
        NotReady::Tripped | NotReady::Storage | NotReady::NoBackup | NotReady::Failed(_) => FailureKind::TryAgain,
        NotReady::Newer(_) | NotReady::SqliteTooOld(_) => FailureKind::Other,
    }
}

/// What a person is told of a database that isn't ready: the Mac app's window shows it as it is, so it names what
/// to do in MailMind's own words, never a developer's program or command, in sentences as the window sets them.
fn said(not: &NotReady) -> String {
    let (major, minor) = SQLITE_NEEDED;
    match not {
        NotReady::SqliteTooOld(found) => {
            format!("MailMind needs SQLite {major}.{minor} or newer, and this build has {found}. Nothing was changed.")
        }
        NotReady::Older(version) => format!(
            "This Mac's copy of your mail is at version {version}, older than version {BASE}, the oldest this \
             MailMind can upgrade, so it was left as it is. Start Fresh makes a new copy from your mail's servers."
        ),
        NotReady::Newer(version) => format!(
            "This Mac's copy of your mail is at version {version}, made by a newer MailMind than this one, which \
             reads up to version {VERSION}: install the newest MailMind to open it."
        ),
        NotReady::KeyDoesNotFit => "MailMind's key doesn't open this Mac's copy of your mail, so the copy can't be \
                                    read. Start Fresh makes a new copy from your mail's servers."
            .into(),
        NotReady::Tripped | NotReady::Storage => "MailMind can't make or read this Mac's copy of your mail. Check \
                                                  that your Mac's disk has room, then open MailMind again."
            .into(),
        NotReady::NoBackup => "This Mac's copy of your mail couldn't be backed up before its upgrade, so it wasn't \
                               upgraded. Check that your Mac's disk has room, then open MailMind again."
            .into(),
        NotReady::Failed(version) => format!(
            "The upgrade of this Mac's copy of your mail to version {version} failed, and the copy is as it was \
             before. Open MailMind again to try it again."
        ),
    }
}

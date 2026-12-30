//! The people a webmail install serves, each in a folder and an App of their own, in one process.
//!
//! A person is named by `PersonId`: HMAC-SHA256 of the issuer and the provider's subject under the install's salt
//! (the sealed item `people-salt`), its first 16 bytes in hex. The id names their folder, `people/<id>`, and says
//! nothing of who they are without the salt; it never prints (`Debug` says `PersonId(..)`) and is never logged.
//!
//! Their folder holds their database, their `mailmind.config.json`, their sealed secrets (`sealed`, under a key derived
//! from the install's for them alone) and their temporary files (`tmp`), and is readable by the install's user alone.
//! Their App is assembled as `Mode::Person`, sees only what `Environment::for_person` keeps, and meets the world
//! through `PersonOutside` and a `LayeredKeychain`: the install's AI keys to read, and their own secrets.
//!
//! The first sign-in binds the folder to who signed in (`bind`): their subject and address, sealed as `identity`. A
//! later sign-in by the same subject with another address is refused (`IdentityChanged`) and opens nothing, so a
//! subject the provider handed out again (after a restore, say) never opens someone else's mail.
//!
//! Each App is opened once, however many ask at once (`person`), and its background work started; `close` stops it.
//! Once the front has said how people sign in (`sign_in_with`), each App opens with its person's tokens bound
//! (`InstallTokens`): refreshed from the refresh token sealed in their folder, and, should the provider end their grant,
//! their sessions ended and their App closed.
//! A folder with a tombstone (`removed`) is never opened. Nothing here writes the log's file: the process does that
//! once, for everyone (`logging::keep_in`).
//!
//! Reconcile (`reconcile`) keeps the folders in step with the install's directory: it marks a person absent
//! (`absent`), tombstones one absent twice, marks one whose address no longer matches what their folder is bound to
//! (`identity_conflict`, which `open_known` leaves closed), and deletes a tombstoned folder once its days are up. What
//! it finds in doubt it raises as a watch code (`watch`), which the install's health check reads.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use mm_accounts::credential::api_key_item;
use mm_accounts::directory::InstallMail;
use mm_kernel::ai_provider::AiProvider;
use mm_kernel::log::{self, Field};
use mm_kernel::seams::{Keychain, KeychainProblem, Secret};
use ring::hmac;

use crate::app::{App, Assembly, Mode, Seams};
use crate::environment::{Environment, Settings};
use crate::held_tokens::TokenGrant;
use crate::install_config::{AdminLimit, InstallConfig};
use crate::perimeter::Own;
use crate::sealed_keychain::make_private_folder;
use crate::workers::Workers;

const TAG: &str = "people";
/// The folder in the data directory that holds each person's.
pub const FOLDER: &str = "people";
/// The install's sealed item the ids are drawn with: 32 random bytes, as 64 hex digits.
pub const SALT_ITEM: &str = "people-salt";
/// The person's sealed item that says who their folder is bound to.
pub const IDENTITY_ITEM: &str = "identity";
/// The file in a person's folder that says they were removed: their folder is never opened again.
pub const REMOVED: &str = "removed";
/// The file in a person's folder that says reconcile found them missing from the directory, and since when.
pub const ABSENT: &str = "absent";
/// The file in a person's folder that says the directory names another address for them than their folder is bound to.
pub const IDENTITY_CONFLICT: &str = "identity_conflict";
/// How long a close waits for the requests a person's App is answering.
const GRACE: Duration = Duration::from_secs(3);
/// The bytes of the HMAC an id keeps.
const ID_BYTES: usize = 16;

/// A person, as their folder is named: 32 lowercase hex digits. It never prints.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PersonId(String);

impl PersonId {
    /// The id a folder's name is, or None for a name that is no id.
    pub fn parse(name: &str) -> Option<PersonId> {
        let hex = name.len() == ID_BYTES * 2 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        hex.then(|| PersonId(name.to_owned()))
    }

    /// The id itself, for the folder it names and the key derived for it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PersonId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PersonId(..)")
    }
}

/// Why a person's App isn't open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unopened {
    /// Their folder has a tombstone: they were removed.
    Removed,
    /// It was closed as it opened, or is closing.
    Closed,
    /// It couldn't be assembled: words naming no secret and no person.
    Failed(String),
}

/// Why a sign-in wasn't bound to a person's folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindRefused {
    /// Their folder is bound to another address for the same subject.
    IdentityChanged,
    /// What their folder is bound to couldn't be read or kept.
    NotKept,
}

/// What a People is made of.
#[derive(Clone, Debug)]
pub struct PeopleParts {
    /// The install's data directory, which holds `people`.
    pub home: PathBuf,
    /// The install's environment: each App sees only `for_person`'s part of it.
    pub environment: Environment,
    /// The install's own sealed items: the salt, and the AI keys every person reads.
    pub install: Arc<dyn Keychain>,
    /// The file holding the install's key, from which each person's is derived.
    pub key_file: PathBuf,
    /// The page's build each App serves.
    pub dist: PathBuf,
    /// The names every App answers to.
    pub own: Own,
    /// The process's seams: each person's are made from them (`real::seams_for_person`).
    pub seams: Seams,
    /// Whether each App's background work starts as it opens: a test that runs its jobs by hand says no.
    pub workers: bool,
    /// The hosts each App reaches (`PersonOutside`): public ones, and the install's mail host, on any port. Never the
    /// back channel, which no person's App uses. A test adds its fakes on loopback here, never through a variable.
    pub reach: crate::person_outside::Reach,
}

/// One person's open App, its routes and its background work.
pub struct Person {
    pub app: Arc<App>,
    pub routes: Router,
    workers: Mutex<Option<Workers>>,
    /// Set once a close began: it is never handed out again.
    closing: AtomicBool,
}

impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Person").finish_non_exhaustive()
    }
}

impl Person {
    fn stop(&self) {
        let workers = self.workers.lock().unwrap_or_else(PoisonError::into_inner).take();
        self.app.stop(workers, GRACE);
    }
}

type Opened = Result<Arc<Person>, Unopened>;

/// How people sign in, as the front says once: the grant their tokens are refreshed through, and what is done when
/// the provider ends a person's grant (their sessions ended, their App closed), which must not wait for their App.
pub struct SigningIn {
    pub grant: Arc<dyn TokenGrant>,
    pub signed_out: Arc<dyn Fn(&PersonId) + Send + Sync>,
}

impl fmt::Debug for SigningIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SigningIn").field("grant", &self.grant).finish_non_exhaustive()
    }
}

/// The people an install serves, and the Apps open for them.
pub struct People {
    root: PathBuf,
    parts: PeopleParts,
    salt: hmac::Key,
    open: Mutex<HashMap<PersonId, Arc<OnceLock<Opened>>>>,
    signing_in: OnceLock<SigningIn>,
    /// The install's own settings, which its admin sets: each person's AI limit among them.
    install: Arc<InstallConfig>,
    /// What the install's health check should look at: fixed codes, never a person's.
    watch: Mutex<BTreeSet<&'static str>>,
    /// How many people's mail couldn't be opened as the install started (`open_known`).
    unopened: AtomicUsize,
}

impl fmt::Debug for People {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("People").field("root", &self.root).finish_non_exhaustive()
    }
}

impl People {
    /// The people in `parts.home`'s `people` folder, made if there is none. The install's salt is read, or drawn and
    /// kept where there is none (a test's install, which no install script made).
    pub fn open(parts: PeopleParts) -> Result<People, String> {
        let root = parts.home.join(FOLDER);
        parts.seams.outside.open(&root).map_err(|_| "the people's folder can't be made")?;
        make_private_folder(&root).map_err(|_| "the people's folder can't be made")?;
        let salt = salt(&*parts.install)?;
        let salt = hmac::Key::new(hmac::HMAC_SHA256, salt.expose().as_bytes());
        let install = Arc::new(InstallConfig::new(&parts.home, parts.seams.outside.clone()));
        Ok(People {
            root,
            parts,
            salt,
            open: Mutex::new(HashMap::new()),
            signing_in: OnceLock::new(),
            install,
            watch: Mutex::new(BTreeSet::new()),
            unopened: AtomicUsize::new(0),
        })
    }

    /// The install's own settings, in its home's mailmind.config.json: what each person's App reads its AI limit from.
    pub fn install_config(&self) -> &Arc<InstallConfig> {
        &self.install
    }

    /// The install's own sealed items: the salt, and the AI key every person's App reads, which only an admin sets.
    pub fn install_keychain(&self) -> &Arc<dyn Keychain> {
        &self.parts.install
    }

    /// The names every App answers to.
    pub fn own(&self) -> &Own {
        &self.parts.own
    }

    /// How people sign in, said once by the front before any App opens with tokens: false when it was said already.
    pub fn sign_in_with(&self, signing_in: SigningIn) -> bool {
        self.signing_in.set(signing_in).is_ok()
    }

    /// Where the install's own mail server is (MAILMIND_MAIL_HOST, MAILMIND_MAIL_IMAP_PORT, MAILMIND_MAIL_SMTP_PORT),
    /// which each person's mailbox is provisioned at: None when the install signs no one in.
    pub fn install_mail(&self) -> Option<InstallMail> {
        let sign_in = self.parts.environment.sign_in().ok().flatten()?;
        Some(InstallMail { host: sign_in.mail_host, imap_port: sign_in.imap_port, smtp_port: sign_in.smtp_port })
    }

    /// The install's mail server's admin page, on the issuer's public origin (`/admin`): where the install's admin
    /// adds and removes people. None when the install signs no one in.
    pub fn admin_url(&self) -> Option<String> {
        let sign_in = self.parts.environment.sign_in().ok().flatten()?;
        Some(format!("{}/admin", sign_in.issuer))
    }

    /// Whether each App's background work runs: a test that runs its jobs by hand says no.
    pub fn working(&self) -> bool {
        self.parts.workers
    }

    /// The id of whom `issuer` names `subject`.
    pub fn id(&self, issuer: &str, subject: &str) -> PersonId {
        let named = [issuer.as_bytes(), &[0], subject.as_bytes()].concat();
        let tag = hmac::sign(&self.salt, &named);
        PersonId(hex(&tag.as_ref()[..ID_BYTES]))
    }

    /// `id`'s folder, `people/<id>`, whether it exists or not.
    pub fn folder(&self, id: &PersonId) -> PathBuf {
        self.root.join(id.expose())
    }

    /// The process's clock and outside, which reconcile dates its marks by and writes them through.
    pub fn seams(&self) -> &Seams {
        &self.parts.seams
    }

    /// What the install's health check should look at now: fixed codes, in order.
    pub fn watch(&self) -> Vec<&'static str> {
        self.watch.lock().unwrap_or_else(PoisonError::into_inner).iter().copied().collect()
    }

    /// How many people's mail couldn't be opened as the install started, which the health check says: an update's
    /// rollback reads it, since a database a later version has migrated opens for no earlier one.
    pub fn unopened(&self) -> usize {
        self.unopened.load(Ordering::SeqCst)
    }

    /// Raise `code` for the health check, or with `raised` false lower it.
    pub fn set_watch(&self, code: &'static str, raised: bool) {
        let mut watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        if raised {
            watch.insert(code);
        } else {
            watch.remove(code);
        }
    }

    /// Whether the directory named another address for `id` than their folder is bound to, when reconcile last looked.
    pub fn conflicted(&self, id: &PersonId) -> bool {
        self.folder(id).join(IDENTITY_CONFLICT).symlink_metadata().is_ok()
    }

    /// The subject and address `id`'s folder is bound to, or None when it is bound to no one or can't be read.
    pub fn bound_to(&self, id: &PersonId) -> Option<(String, String)> {
        let folder = self.folder(id);
        if !folder.is_dir() {
            return None;
        }
        let sealed = crate::real::person_keychain(&self.parts, &folder, id).ok()?;
        read_identity(sealed.find(IDENTITY_ITEM).ok()??.expose())
    }

    /// Whether `id` was removed: their folder holds a tombstone.
    pub fn removed(&self, id: &PersonId) -> bool {
        self.folder(id).join(REMOVED).symlink_metadata().is_ok()
    }

    /// Bind `id`'s folder to `subject` and `email` at their first sign-in, or check it is bound to them: the same
    /// subject with another address is refused, and nothing is opened.
    pub fn bind(&self, id: &PersonId, subject: &str, email: &str) -> Result<(), BindRefused> {
        let folder = self.made(id).map_err(|_| BindRefused::NotKept)?;
        let sealed = crate::real::person_keychain(&self.parts, &folder, id).map_err(|_| BindRefused::NotKept)?;
        let record = Secret::new(identity(subject, email));
        sealed.put_new(IDENTITY_ITEM, &record).map_err(|_| BindRefused::NotKept)?;
        let kept = sealed.find(IDENTITY_ITEM).map_err(|_| BindRefused::NotKept)?.ok_or(BindRefused::NotKept)?;
        let (kept_subject, kept_email) = read_identity(kept.expose()).ok_or(BindRefused::NotKept)?;
        if kept_subject != subject || !kept_email.eq_ignore_ascii_case(email) {
            return Err(BindRefused::IdentityChanged);
        }
        Ok(())
    }

    /// `id`'s folder, made readable by the install's user alone if there is none.
    fn made(&self, id: &PersonId) -> Result<PathBuf, String> {
        let folder = self.folder(id);
        self.parts.seams.outside.open(&folder).map_err(|_| "a person's folder can't be made")?;
        make_private_folder(&folder).map_err(|_| "a person's folder can't be made")?;
        Ok(folder)
    }

    /// `id`'s App, opened if it isn't yet: once, however many ask at once, the others waiting for it. One that
    /// fails to open is tried again by the next to ask. One closing is refused (`Closed`) until its close is done, so
    /// no second App opens over the same folder while the first is still stopping.
    pub fn person(&self, id: &PersonId) -> Opened {
        if self.removed(id) {
            return Err(Unopened::Removed);
        }
        let cell = self.held().entry(id.clone()).or_default().clone();
        let opened = cell.get_or_init(|| self.opening(id)).clone();
        if let Ok(person) = &opened
            && person.closing.load(Ordering::SeqCst)
        {
            return Err(Unopened::Closed);
        }
        if opened.is_err() {
            let mut open = self.held();
            if open.get(id).is_some_and(|held| Arc::ptr_eq(held, &cell)) {
                open.remove(id);
            }
        }
        opened
    }

    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<PersonId, Arc<OnceLock<Opened>>>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn opening(&self, id: &PersonId) -> Opened {
        let folder = self.made(id).map_err(Unopened::Failed)?;
        let temporary = folder.join(crate::person_outside::TMP);
        self.parts
            .seams
            .outside
            .open(&temporary)
            .map_err(|_| Unopened::Failed("a person's folder can't be made".into()))?;
        make_private_folder(&temporary).map_err(|_| Unopened::Failed("a person's folder can't be made".into()))?;
        let seams = crate::real::seams_for_person(&self.parts, &folder, id).map_err(Unopened::Failed)?;
        let environment = self.parts.environment.for_person().with_temporary(temporary);
        let settings = Settings { home: folder.clone() };
        let limit = Some(AdminLimit::new(self.install.clone(), id.clone()));
        let verdicts_by = self.parts.environment.sign_in().ok().flatten().map(|sign_in| sign_in.mail_name);
        let assembly = Assembly { own: self.parts.own.clone(), mode: Mode::Person, limit, verdicts_by };
        let mut app = App::assemble_with(&environment, &settings, self.parts.dist.clone(), &assembly, &seams)
            .map_err(|not| Unopened::Failed(not.why))?;
        app.stalwart_admin_url = self.admin_url();
        let app = Arc::new(app);
        self.bind_tokens(id, &folder, &app);
        let routes = crate::routes::router(app.clone());
        let workers = self.parts.workers.then(|| {
            Workers::start(&app, environment.read_only(), environment.reconcile_secs(), environment.expire_secs())
        });
        Ok(Arc::new(Person { app, routes, workers: Mutex::new(workers), closing: AtomicBool::new(false) }))
    }

    /// `app`'s tokens bound to the address `id`'s folder is bound to, refreshed through the front's grant. Unbound
    /// (every login then needs a sign-in) when the front hasn't said how people sign in, or the folder is bound to no
    /// one.
    fn bind_tokens(&self, id: &PersonId, folder: &Path, app: &App) {
        let (Some(signing_in), Some(tokens)) = (self.signing_in.get(), &app.tokens) else { return };
        let Some(email) = crate::real::person_keychain(&self.parts, folder, id)
            .ok()
            .and_then(|sealed| sealed.find(IDENTITY_ITEM).ok().flatten())
            .and_then(|kept| read_identity(kept.expose()))
            .map(|(_, email)| email)
        else {
            return;
        };
        let (signed_out, id) = (signing_in.signed_out.clone(), id.clone());
        tokens.bind(signing_in.grant.clone(), &email, Box::new(move || signed_out(&id)));
    }

    /// `id`'s App if it is open, without opening it.
    pub fn get(&self, id: &PersonId) -> Option<Arc<Person>> {
        let cell = self.held().get(id)?.clone();
        cell.get()?.as_ref().ok().filter(|person| !person.closing.load(Ordering::SeqCst)).cloned()
    }

    /// Every App open now, none of them closing, in no order: what the health check counts.
    pub fn opened(&self) -> Vec<Arc<Person>> {
        let cells: Vec<Arc<OnceLock<Opened>>> = self.held().values().cloned().collect();
        cells
            .iter()
            .filter_map(|cell| cell.get()?.as_ref().ok().filter(|person| !person.closing.load(Ordering::SeqCst)))
            .cloned()
            .collect()
    }

    /// Every person with a folder, removed or not.
    pub fn ids(&self) -> Vec<PersonId> {
        ids_in(&self.root)
    }

    /// Open every person's App but those removed or in conflict with the directory, as the install starts: how many
    /// opened. Those that didn't are logged by their count alone, kept for the health check (`unopened`), and are tried
    /// again as each signs in.
    pub fn open_known(&self) -> usize {
        let (mut opened, mut failed) = (0usize, 0usize);
        for id in self.ids().iter().filter(|id| !self.removed(id) && !self.conflicted(id)) {
            match self.person(id) {
                Ok(_) => opened += 1,
                Err(_) => failed += 1,
            }
        }
        self.unopened.store(failed, Ordering::SeqCst);
        if failed > 0 {
            log::warning(
                TAG,
                "%(count)s people's mail couldn't be opened",
                &[(Field::Count, &failed.to_string())],
                None,
            );
        }
        opened
    }

    /// Close `id`'s App: its background work stopped, the requests it answers waited for, its connections logged out.
    /// An App opening now is closed once it has. It stays in the registry, refused to whoever asks, until it has
    /// stopped. False when none was open, or another close has it. It blocks: call it off the runtime.
    pub fn close(&self, id: &PersonId) -> bool {
        let Some(cell) = self.held().get(id).cloned() else { return false };
        let closed = match cell.get_or_init(|| Err(Unopened::Closed)) {
            Ok(person) if !person.closing.swap(true, Ordering::SeqCst) => {
                person.stop();
                true
            }
            // Another close has it, and takes it out of the registry once it has stopped.
            Ok(_) => return false,
            Err(_) => false,
        };
        let mut open = self.held();
        if open.get(id).is_some_and(|held| Arc::ptr_eq(held, &cell)) {
            open.remove(id);
        }
        closed
    }

    /// Close every App open, all at once: each waits a few seconds for the install's mail server where it says nothing.
    pub fn close_all(&self) {
        let ids: Vec<PersonId> = self.held().keys().cloned().collect();
        std::thread::scope(|scope| {
            for id in &ids {
                // Where no thread can be had, in turn.
                if std::thread::Builder::new().spawn_scoped(scope, || self.close(id)).is_err() {
                    self.close(id);
                }
            }
        });
    }

    /// Wait up to `grace` for the requests every open App is answering.
    pub fn settle(&self, grace: Duration) {
        let until = Instant::now() + grace;
        let open: Vec<Arc<OnceLock<Opened>>> = self.held().values().cloned().collect();
        for cell in open {
            if let Some(Ok(person)) = cell.get() {
                person.app.work.settle(until.saturating_duration_since(Instant::now()));
            }
        }
    }
}

/// The install's salt, drawn and kept where there is none; of two processes drawing one at once, the first's.
fn salt(install: &dyn Keychain) -> Result<Secret, String> {
    const NOT_KEPT: &str = "the install's salt for people's ids can't be read or kept";
    if let Some(salt) = install.find(SALT_ITEM).map_err(|_| NOT_KEPT)? {
        return Ok(salt);
    }
    let mut bytes = zeroize::Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut bytes[..]).map_err(|_| NOT_KEPT)?;
    install.put_new(SALT_ITEM, &Secret::new(hex(&bytes[..]))).map_err(|_| NOT_KEPT)?;
    let salt = install.find(SALT_ITEM).map_err(|_| NOT_KEPT)?.ok_or(NOT_KEPT)?;
    log::info(TAG, "the install's salt for people's ids was drawn", &[]);
    Ok(salt)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<String> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> =
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect();
    String::from_utf8(bytes?).ok()
}

/// What `identity` holds: `1:` and the subject and the address, each in hex, so any of their characters keeps.
fn identity(subject: &str, email: &str) -> String {
    format!("1:{}:{}", hex(subject.as_bytes()), hex(email.as_bytes()))
}

fn read_identity(kept: &str) -> Option<(String, String)> {
    let mut parts = kept.split(':');
    let (Some("1"), Some(subject), Some(email), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    Some((unhex(subject)?, unhex(email)?))
}

/// Every person with a folder in `root` (an install's `people`), removed or not, in the order of their ids.
pub(crate) fn ids_in(root: &Path) -> Vec<PersonId> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut ids: Vec<PersonId> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| PersonId::parse(entry.file_name().to_str()?))
        .collect();
    ids.sort_unstable();
    ids
}

/// The keychain a person's App reads: the install's AI providers' keys, which it may read but never keep or take
/// out, and every other item from the person's own sealed items.
#[derive(Debug)]
pub struct LayeredKeychain {
    install: Arc<dyn Keychain>,
    own: Arc<dyn Keychain>,
}

impl LayeredKeychain {
    pub fn new(install: Arc<dyn Keychain>, own: Arc<dyn Keychain>) -> LayeredKeychain {
        LayeredKeychain { install, own }
    }

    /// Whether `item` is an AI provider's key, which only the install keeps.
    pub fn install_item(item: &str) -> bool {
        AiProvider::ALL.into_iter().any(|provider| api_key_item(provider) == item)
    }
}

impl Keychain for LayeredKeychain {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        match LayeredKeychain::install_item(item) {
            true => self.install.find(item),
            false => self.own.find(item),
        }
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        match LayeredKeychain::install_item(item) {
            true => Err(KeychainProblem),
            false => self.own.put(item, secret),
        }
    }

    fn put_new(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        match LayeredKeychain::install_item(item) {
            true => Err(KeychainProblem),
            false => self.own.put_new(item, secret),
        }
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        match LayeredKeychain::install_item(item) {
            true => Err(KeychainProblem),
            false => self.own.delete(item),
        }
    }
}

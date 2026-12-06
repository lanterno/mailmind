//! A webmail person's tokens for the install's mailbox: what their session credential (`{"session": "install"}`)
//! logs in to IMAP and SMTP with (`mm_accounts::ports::AccessTokens`).
//!
//! - The access token and when it ends are held in memory alone. One with less than `REFRESH_AHEAD` left is refreshed
//!   before it is handed out, and one the mail server refused (`refused`) is refreshed at the next ask.
//! - One refresh at a time: the provider rotates the refresh token at each refresh, and a second refresh with the old
//!   one would end the grant, so every caller waits on the person's lock while one refreshes, and then takes its token.
//! - The rotated refresh token is sealed as `REFRESH_ITEM`, in the person's own sealed items, before the access token
//!   that came with it is handed out. One that couldn't be sealed is held in memory and sealed at the next ask; until
//!   it is, no token is handed out (`RefreshTokenNotKept`).
//! - A refresh the provider refuses (`invalid_grant`: revoked, the person disabled or gone) ends the sign-in: the
//!   sealed item is deleted, every login says `SignInNeeded` until the person signs in again, the mailbox's logins hear
//!   `CredentialsRejected`, and the person's sessions end and their App closes (`bind`'s `signed_out`).
//!
//! A token, a refresh token and what the provider said never reach the log or an error: the log names the class.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use mm_accounts::Directory;
use mm_accounts::logins::Logins;
use mm_accounts::ports::{AccessTokens, AccountChange, AccountEvents};
use mm_kernel::errors::Fault;
use mm_kernel::log;
use mm_kernel::seams::{Clock, Keychain, Outside, Secret};
use mm_stalwart::oidc::{Client, Issuer, OidcError, Provider, Tokens};

const TAG: &str = "sign-in";
/// The person's sealed item holding their refresh token.
pub const REFRESH_ITEM: &str = "oauth-refresh-token";
/// An access token this close to its end is refreshed before it is handed out.
pub const REFRESH_AHEAD: Duration = Duration::from_secs(5 * 60);
/// The person must sign in again: there is no grant to refresh, or the provider ended it.
pub const SIGN_IN_NEEDED: Fault = Fault::new("SignInNeeded");
/// A rotated refresh token couldn't be sealed: no token is handed out until it is.
pub const NOT_KEPT: Fault = Fault::new("RefreshTokenNotKept");
/// The person's sealed refresh token couldn't be read.
const NOT_READ: Fault = Fault::new("RefreshTokenNotRead");
/// The token asked for is for an address that isn't this person's mailbox.
const NOT_THEIRS: Fault = Fault::new("UnknownAccount");

/// The provider's token endpoint, for this install's client: a refresh token's new tokens.
pub trait TokenGrant: Send + Sync + fmt::Debug {
    /// New tokens for `refresh`; Stalwart answers a new refresh token each time. It blocks.
    fn refresh(&self, refresh: &Secret) -> Result<Tokens, OidcError>;
}

/// The install's provider, as discovery describes it, and the client it knows this server by: the front's sign-in and
/// every person's refresh go through it.
pub struct Grant {
    issuer: Issuer,
    client: Client,
    outside: Arc<dyn Outside>,
    /// The provider as discovery described it, once it has.
    provider: Mutex<Option<Arc<Provider>>>,
}

impl fmt::Debug for Grant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Grant").field("issuer", &self.issuer).finish_non_exhaustive()
    }
}

impl Grant {
    /// The provider `issuer` names, for `client`, reached on `outside`: the process's, never a person's.
    pub fn new(issuer: Issuer, client: Client, outside: Arc<dyn Outside>) -> Grant {
        Grant { issuer, client, outside, provider: Mutex::new(None) }
    }

    pub fn issuer(&self) -> &Issuer {
        &self.issuer
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    /// The provider, as discovery describes it: asked once, and again after a failure. It blocks: call it off the
    /// runtime.
    pub fn provider(&self) -> Result<Arc<Provider>, OidcError> {
        if let Some(provider) = self.known() {
            return Ok(provider);
        }
        let provider = Arc::new(Provider::discover(self.issuer.clone(), self.outside.clone())?);
        *self.provider.lock().unwrap_or_else(PoisonError::into_inner) = Some(provider.clone());
        Ok(provider)
    }

    /// The provider if discovery has described it, asking nothing.
    pub fn known(&self) -> Option<Arc<Provider>> {
        self.provider.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl TokenGrant for Grant {
    fn refresh(&self, refresh: &Secret) -> Result<Tokens, OidcError> {
        self.provider()?.refresh(&self.client, refresh)
    }
}

/// Whom an App's tokens are for, and what ends their sign-in.
struct Bound {
    grant: Arc<dyn TokenGrant>,
    email: String,
    /// Asked once their grant is gone: their sessions end and their App closes. It must not wait for the App.
    signed_out: Box<dyn Fn() + Send + Sync>,
}

/// Who hears that a grant is gone: the mailbox's logins, through its account events.
struct Told {
    directory: Weak<Directory>,
    logins: Arc<Logins>,
    events: Arc<dyn AccountEvents>,
}

/// What is held of a person's tokens.
#[derive(Default)]
struct Held {
    access: Option<Secret>,
    /// When the access token ends, in microseconds since the epoch, if the provider said.
    ends: Option<i64>,
    /// The latest refresh token, as sealed (or still to be).
    refresh: Option<Secret>,
    /// The latest refresh token isn't sealed yet.
    unsealed: bool,
    /// The provider ended the grant: nothing is refreshed until the person signs in again.
    gone: bool,
}

/// A webmail person's tokens for their mailbox, held for their App.
pub struct InstallTokens {
    /// The person's own sealed items, where the refresh token is kept.
    keychain: Arc<dyn Keychain>,
    clock: Arc<dyn Clock>,
    held: Mutex<Held>,
    bound: OnceLock<Bound>,
    told: OnceLock<Told>,
}

impl fmt::Debug for InstallTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstallTokens").finish_non_exhaustive()
    }
}

fn copy(secret: &Secret) -> Secret {
    Secret::new(secret.expose().to_owned())
}

/// The class a refresh that failed comes to, other than `invalid_grant`.
fn class_of(error: OidcError) -> Fault {
    match error {
        OidcError::InvalidGrant => SIGN_IN_NEEDED,
        OidcError::InvalidClient => Fault::new("SignInClientRefused"),
        OidcError::Unreachable(_) => Fault::new("SignInUnreachable"),
        OidcError::Refused(_) => Fault::new("SignInRefused"),
    }
}

impl InstallTokens {
    /// Tokens kept in `keychain`, the person's own sealed items, timed by `clock`. None is handed out until `bind`.
    pub fn new(keychain: Arc<dyn Keychain>, clock: Arc<dyn Clock>) -> InstallTokens {
        InstallTokens {
            keychain,
            clock,
            held: Mutex::new(Held::default()),
            bound: OnceLock::new(),
            told: OnceLock::new(),
        }
    }

    /// The tokens are `email`'s, refreshed through `grant`; `signed_out` is asked once the provider ends their grant,
    /// and must not wait for the App. Once: false when they were bound already.
    pub fn bind(&self, grant: Arc<dyn TokenGrant>, email: &str, signed_out: Box<dyn Fn() + Send + Sync>) -> bool {
        let email = mm_kernel::text::strip(email).to_owned();
        self.bound.set(Bound { grant, email, signed_out }).is_ok()
    }

    /// The address the tokens are bound to: who signed in. None until `bind`.
    pub fn email(&self) -> Option<&str> {
        self.bound.get().map(|bound| bound.email.as_str())
    }

    /// Who hears that the grant is gone: the account's logins, through `events`.
    pub(crate) fn tell(&self, directory: &Arc<Directory>, logins: Arc<Logins>, events: Arc<dyn AccountEvents>) {
        let _ = self.told.set(Told { directory: Arc::downgrade(directory), logins, events });
    }

    /// The person signed in and the provider gave `tokens`: their refresh token sealed, and their access token held.
    /// Without a refresh token, or one that couldn't be sealed, nothing is held (`NOT_KEPT`).
    pub fn signed_in(&self, tokens: Tokens) -> Result<(), Fault> {
        let refresh = tokens.refresh.ok_or(NOT_KEPT)?;
        let mut held = self.held();
        self.keychain.put(REFRESH_ITEM, &refresh).map_err(|_| NOT_KEPT)?;
        let now = self.clock.now().micros();
        *held = Held {
            access: Some(tokens.access),
            ends: ends(now, tokens.expires_in),
            refresh: Some(refresh),
            unsealed: false,
            gone: false,
        };
        Ok(())
    }

    /// An access token good for a login now: the one held, or a fresh one, its rotated refresh token sealed first.
    /// `SignInNeeded` when there is no grant to refresh, or the provider ended it. It blocks while one refreshes.
    pub fn access(&self) -> Result<Secret, Fault> {
        let bound = self.bound.get().ok_or(SIGN_IN_NEEDED)?;
        let mut held = self.held();
        if held.gone {
            return Err(SIGN_IN_NEEDED);
        }
        if held.unsealed {
            let refresh = held.refresh.as_ref().ok_or(NOT_KEPT)?;
            self.keychain.put(REFRESH_ITEM, refresh).map_err(|_| NOT_KEPT)?;
            held.unsealed = false;
        }
        let now = self.clock.now().micros();
        if let Some(access) = &held.access
            && !ending(held.ends, now)
        {
            return Ok(copy(access));
        }
        let refresh = match &held.refresh {
            Some(refresh) => copy(refresh),
            None => self.keychain.find(REFRESH_ITEM).map_err(|_| NOT_READ)?.ok_or(SIGN_IN_NEEDED)?,
        };
        match bound.grant.refresh(&refresh) {
            Ok(tokens) => {
                let rotated = tokens.refresh.unwrap_or(refresh);
                let now = self.clock.now().micros();
                let sealed = self.keychain.put(REFRESH_ITEM, &rotated).is_ok();
                held.access = Some(copy(&tokens.access));
                held.ends = ends(now, tokens.expires_in);
                held.refresh = Some(rotated);
                held.unsealed = !sealed;
                if !sealed {
                    log::warning(
                        TAG,
                        "a refreshed sign-in couldn't be sealed: its token waits",
                        &[],
                        Some(NOT_KEPT.class),
                    );
                    return Err(NOT_KEPT);
                }
                Ok(tokens.access)
            }
            Err(OidcError::InvalidGrant) => {
                *held = Held { gone: true, ..Held::default() };
                let _ = self.keychain.delete(REFRESH_ITEM);
                drop(held);
                self.gone(bound);
                Err(SIGN_IN_NEEDED)
            }
            Err(error) => {
                held.refresh = Some(refresh);
                let fault = class_of(error);
                log::warning(TAG, "a sign-in couldn't be refreshed", &[], Some(fault.class));
                Err(fault)
            }
        }
    }

    /// The provider ended the grant: the account's logins hear CredentialsRejected, and the person is signed out.
    fn gone(&self, bound: &Bound) {
        log::warning(
            TAG,
            "a person's sign-in ended: their mail waits for them to sign in again",
            &[],
            Some("invalid_grant"),
        );
        if let Some(told) = self.told.get()
            && let Some(directory) = told.directory.upgrade()
            && let Ok(Some(account)) = directory.get(&bound.email)
        {
            let login = told.logins.login_id(&account);
            told.events.publish(AccountChange::CredentialsRejected(account.email, login));
        }
        (bound.signed_out)();
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn theirs(&self, email: &str) -> bool {
        self.bound.get().is_some_and(|bound| bound.email.eq_ignore_ascii_case(mm_kernel::text::strip(email)))
    }
}

impl AccessTokens for InstallTokens {
    fn access_token(&self, email: &str) -> Result<Secret, Fault> {
        if self.bound.get().is_some() && !self.theirs(email) {
            return Err(NOT_THEIRS);
        }
        self.access()
    }

    fn refused(&self, email: &str) {
        if self.theirs(email) {
            let mut held = self.held();
            held.access = None;
            held.ends = None;
        }
    }
}

/// When a token that lasts `expires_in` seconds from `now` ends.
fn ends(now: i64, expires_in: Option<u64>) -> Option<i64> {
    expires_in.map(|seconds| now.saturating_add(i64::try_from(seconds).unwrap_or(i64::MAX).saturating_mul(1_000_000)))
}

/// Whether a token ending at `ends` is too close to its end at `now` to be handed out.
fn ending(ends: Option<i64>, now: i64) -> bool {
    let ahead = i64::try_from(REFRESH_AHEAD.as_micros()).unwrap_or(i64::MAX);
    ends.is_some_and(|ends| now.saturating_add(ahead) >= ends)
}

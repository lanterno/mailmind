//! The tokens one sign-in gave, held for the logins that go by them: a webmail person's (`install_tokens`), or those of
//! an account signed in to with its provider (`account_tokens`).
//!
//! - The access token and when it ends are held in memory alone. One with less than `REFRESH_AHEAD` left is refreshed
//!   before it is handed out, and one the mail server refused (`refused`) is refreshed at the next ask.
//! - One refresh at a time: a provider gives a new refresh token at each refresh, and a second refresh with the old one
//!   may end the grant, so every caller waits on the lock while one refreshes, and then takes its token.
//! - The new refresh token is kept in the keychain before the access token that came with it is handed out. One that
//!   couldn't be is held in memory and kept at the next ask; until it is, no token is handed out
//!   (`RefreshTokenNotKept`).
//! - A refresh the provider refuses for good (revoked, expired, the person gone) ends the sign-in: what was kept is
//!   deleted, and every ask says `SignInNeeded` until they sign in again.
//!
//! A token, a refresh token and what the provider said never reach the log or an error: the log names the class.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use mm_accounts::Directory;
use mm_accounts::logins::Logins;
use mm_accounts::ports::{AccountChange, AccountEvents};
use mm_kernel::errors::Fault;
use mm_kernel::log;
use mm_kernel::seams::{Clock, Keychain, Secret};
use mm_oauth::{OAuthError, Tokens};

const TAG: &str = "sign-in";
/// An access token this close to its end is refreshed before it is handed out.
pub const REFRESH_AHEAD: Duration = Duration::from_secs(5 * 60);
/// The person must sign in again: there is no grant to refresh, or the provider ended it.
pub const SIGN_IN_NEEDED: Fault = Fault::new("SignInNeeded");
/// A new refresh token couldn't be kept: no token is handed out until it is.
pub const NOT_KEPT: Fault = Fault::new("RefreshTokenNotKept");
/// The refresh token kept couldn't be read.
const NOT_READ: Fault = Fault::new("RefreshTokenNotRead");

/// A provider's token endpoint, for the client it knows this app as: a refresh token's new tokens.
pub trait TokenGrant: Send + Sync + fmt::Debug {
    /// New tokens for `refresh`, a new refresh token among them where the provider gives one. It blocks.
    fn refresh(&self, refresh: &Secret) -> Result<Tokens, OAuthError>;
}

/// Who hears that a grant is gone: the account's logins, through its account events.
pub(crate) struct Told {
    directory: Weak<Directory>,
    logins: Arc<Logins>,
    events: Arc<dyn AccountEvents>,
}

impl Told {
    pub(crate) fn new(directory: &Arc<Directory>, logins: Arc<Logins>, events: Arc<dyn AccountEvents>) -> Told {
        Told { directory: Arc::downgrade(directory), logins, events }
    }

    /// `email`'s account can't log in with its sign-in any more.
    pub(crate) fn rejected(&self, email: &str) {
        if let Some(directory) = self.directory.upgrade()
            && let Ok(Some(account)) = directory.get(email)
        {
            let login = self.logins.login_id(&account);
            self.events.publish(AccountChange::CredentialsRejected(account.email, login));
        }
    }
}

/// What is held of a sign-in's tokens.
#[derive(Default)]
struct Held {
    access: Option<Secret>,
    /// When the access token ends, in microseconds since the epoch, if the provider said.
    ends: Option<i64>,
    /// The latest refresh token, as kept (or still to be).
    refresh: Option<Secret>,
    /// The latest refresh token isn't kept yet.
    unkept: bool,
    /// The provider ended the grant: nothing is refreshed until the person signs in again.
    gone: bool,
}

/// One sign-in's tokens.
pub struct HeldTokens {
    keychain: Arc<dyn Keychain>,
    /// The keychain's item holding the refresh token.
    item: String,
    clock: Arc<dyn Clock>,
    held: Mutex<Held>,
}

impl fmt::Debug for HeldTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeldTokens").finish_non_exhaustive()
    }
}

fn copy(secret: &Secret) -> Secret {
    Secret::new(secret.expose().to_owned())
}

/// The class a refresh that failed comes to, other than one refused for good.
fn class_of(error: OAuthError) -> Fault {
    match error {
        OAuthError::InvalidGrant => SIGN_IN_NEEDED,
        OAuthError::InvalidClient => Fault::new("SignInClientRefused"),
        OAuthError::Unreachable(_) => Fault::new("SignInUnreachable"),
        OAuthError::Refused(_) => Fault::new("SignInRefused"),
    }
}

impl HeldTokens {
    /// Tokens whose refresh token is kept in `keychain` as `item`, timed by `clock`.
    pub fn new(keychain: Arc<dyn Keychain>, item: impl Into<String>, clock: Arc<dyn Clock>) -> HeldTokens {
        HeldTokens { keychain, item: item.into(), clock, held: Mutex::new(Held::default()) }
    }

    /// The person signed in and the provider gave `tokens`: their refresh token kept, and their access token held.
    /// Without a refresh token, or one that couldn't be kept, nothing is held (`NOT_KEPT`).
    pub fn signed_in(&self, tokens: Tokens) -> Result<(), Fault> {
        let refresh = tokens.refresh.ok_or(NOT_KEPT)?;
        let mut held = self.held();
        self.keychain.put(&self.item, &refresh).map_err(|_| NOT_KEPT)?;
        let now = self.clock.now().micros();
        *held = Held {
            access: Some(tokens.access),
            ends: ends(now, tokens.expires_in),
            refresh: Some(refresh),
            unkept: false,
            gone: false,
        };
        Ok(())
    }

    /// An access token good for a login now: the one held, or a fresh one from `grant`, its new refresh token kept
    /// first. `SignInNeeded` when there is no grant to refresh, or the provider ended it, which `ended` hears once, with
    /// nothing locked. It blocks while one refreshes.
    pub fn access(&self, grant: &dyn TokenGrant, ended: impl FnOnce()) -> Result<Secret, Fault> {
        let mut held = self.held();
        if held.gone {
            return Err(SIGN_IN_NEEDED);
        }
        if held.unkept {
            let refresh = held.refresh.as_ref().ok_or(NOT_KEPT)?;
            self.keychain.put(&self.item, refresh).map_err(|_| NOT_KEPT)?;
            held.unkept = false;
        }
        let now = self.clock.now().micros();
        if let Some(access) = &held.access
            && !ending(held.ends, now)
        {
            return Ok(copy(access));
        }
        let refresh = match &held.refresh {
            Some(refresh) => copy(refresh),
            None => self.keychain.find(&self.item).map_err(|_| NOT_READ)?.ok_or(SIGN_IN_NEEDED)?,
        };
        match grant.refresh(&refresh) {
            Ok(tokens) => {
                let latest = tokens.refresh.unwrap_or(refresh);
                let now = self.clock.now().micros();
                let kept = self.keychain.put(&self.item, &latest).is_ok();
                held.access = Some(copy(&tokens.access));
                held.ends = ends(now, tokens.expires_in);
                held.refresh = Some(latest);
                held.unkept = !kept;
                if !kept {
                    log::warning(
                        TAG,
                        "a refreshed sign-in couldn't be kept: its token waits",
                        &[],
                        Some(NOT_KEPT.class),
                    );
                    return Err(NOT_KEPT);
                }
                Ok(tokens.access)
            }
            Err(OAuthError::InvalidGrant) => {
                *held = Held { gone: true, ..Held::default() };
                let _ = self.keychain.delete(&self.item);
                drop(held);
                log::warning(
                    TAG,
                    "a sign-in ended: its mail waits for its person to sign in again",
                    &[],
                    Some("invalid_grant"),
                );
                ended();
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

    /// The mail server refused the access token: the next one handed out is fresh.
    pub fn refused(&self) {
        let mut held = self.held();
        held.access = None;
        held.ends = None;
    }

    /// Let all of it go, what is kept too.
    pub fn let_go(&self) -> Result<(), Fault> {
        let mut held = self.held();
        self.keychain.delete(&self.item).map_err(|_| Fault::new("KeychainProblem"))?;
        *held = Held::default();
        Ok(())
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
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

//! A webmail person's tokens for the install's mailbox: what their session credential (`{"session": "install"}`)
//! logs in to IMAP and SMTP with (`mm_accounts::ports::AccessTokens`), held and refreshed as `held_tokens` says.
//!
//! The refresh token is sealed as `REFRESH_ITEM`, in the person's own sealed items. A refresh the provider refuses
//! (revoked, the person disabled or gone) ends the sign-in: every login says `SignInNeeded` until the person signs in
//! again, the mailbox's logins hear `CredentialsRejected`, and the person's sessions end and their App closes (`bind`'s
//! `signed_out`).

use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use mm_accounts::Directory;
use mm_accounts::logins::Logins;
use mm_accounts::ports::{AccessTokens, AccountEvents};
use mm_accounts::sign_in::SignInWith;
use mm_kernel::errors::Fault;
use mm_kernel::seams::{Clock, Keychain, Outside, Secret};
use mm_oauth::{OAuthError, Tokens};
use mm_stalwart::oidc::{Client, Issuer, Provider};

use crate::held_tokens::{HeldTokens, SIGN_IN_NEEDED, TokenGrant, Told};

/// The person's sealed item holding their refresh token.
pub const REFRESH_ITEM: &str = "oauth-refresh-token";
/// The token asked for is for an address that isn't this person's mailbox.
const NOT_THEIRS: Fault = Fault::new("UnknownAccount");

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
    pub fn provider(&self) -> Result<Arc<Provider>, OAuthError> {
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
    fn refresh(&self, refresh: &Secret) -> Result<Tokens, OAuthError> {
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

/// A webmail person's tokens for their mailbox, held for their App.
pub struct InstallTokens {
    held: HeldTokens,
    bound: OnceLock<Bound>,
    told: OnceLock<Told>,
}

impl fmt::Debug for InstallTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstallTokens").finish_non_exhaustive()
    }
}

impl InstallTokens {
    /// Tokens kept in `keychain`, the person's own sealed items, timed by `clock`. None is handed out until `bind`.
    pub fn new(keychain: Arc<dyn Keychain>, clock: Arc<dyn Clock>) -> InstallTokens {
        let held = HeldTokens::new(keychain, REFRESH_ITEM, clock);
        InstallTokens { held, bound: OnceLock::new(), told: OnceLock::new() }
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
        let _ = self.told.set(Told::new(directory, logins, events));
    }

    /// The person signed in and the provider gave `tokens`: their refresh token sealed, and their access token held.
    /// Without a refresh token, or one that couldn't be sealed, nothing is held (`NOT_KEPT`).
    pub fn signed_in(&self, tokens: Tokens) -> Result<(), Fault> {
        self.held.signed_in(tokens)
    }

    /// An access token good for a login now (`HeldTokens::access`). It blocks while one refreshes.
    pub fn access(&self) -> Result<Secret, Fault> {
        let bound = self.bound.get().ok_or(SIGN_IN_NEEDED)?;
        self.held.access(&*bound.grant, || self.gone(bound))
    }

    /// The provider ended the grant: the account's logins hear CredentialsRejected, and the person is signed out.
    fn gone(&self, bound: &Bound) {
        if let Some(told) = self.told.get() {
            told.rejected(&bound.email);
        }
        (bound.signed_out)();
    }

    fn theirs(&self, email: &str) -> bool {
        self.bound.get().is_some_and(|bound| bound.email.eq_ignore_ascii_case(mm_kernel::text::strip(email)))
    }
}

impl AccessTokens for InstallTokens {
    fn access_token(&self, email: &str, with: Option<SignInWith>) -> Result<Secret, Fault> {
        if with.is_some() || self.bound.get().is_some() && !self.theirs(email) {
            return Err(NOT_THEIRS);
        }
        self.access()
    }

    fn refused(&self, email: &str) {
        if self.theirs(email) {
            self.held.refused();
        }
    }

    /// The mailbox goes with its person, and so do their sealed items.
    fn let_go(&self, _email: &str) -> Result<(), Fault> {
        Ok(())
    }
}

//! The tokens of the accounts a person signed in to with their provider (`{"signed_in": "microsoft"}`): what each logs
//! in to IMAP and SMTP with, held and refreshed as `held_tokens` says, for a person's own app.
//!
//! Each account's refresh token is kept in the login Keychain as an item of its own (`item_of`), in parts where it is
//! long (`kept_in_parts`). A sign-in the provider ended leaves its account where it is: every login says `SignInNeeded`,
//! and its logins hear `CredentialsRejected`, until its person signs in again (`sign_ins`).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use mm_accounts::ports::{AccessTokens, AccountEvents};
use mm_accounts::presets::Settings;
use mm_accounts::sign_in::SignInWith;
use mm_accounts::{Directory, logins::Logins};
use mm_kernel::errors::Fault;
use mm_kernel::seams::{Clock, Keychain, Secret};
use mm_oauth::installed::App;
use mm_oauth::{OAuthError, Tokens};

use crate::held_tokens::{HeldTokens, TokenGrant, Told};
use crate::kept_in_parts::InParts;

/// This app isn't registered with the provider the account signed in with: a file from another build, say.
const NOT_REGISTERED: Fault = Fault::new("SignInClientRefused");

/// The Keychain item holding what `email`'s sign-in renews its token with.
pub fn item_of(email: &str) -> String {
    format!("sign-in:{email}")
}

/// This app as each provider it can sign in with knows it.
#[derive(Clone, Debug, Default)]
pub struct SignInApps {
    pub microsoft: Option<Arc<App>>,
    /// Where a test's accounts have their mail, in place of their provider's servers.
    pub at: Option<Settings>,
}

impl SignInApps {
    pub fn with(&self, with: SignInWith) -> Option<&Arc<App>> {
        match with {
            SignInWith::Microsoft => self.microsoft.as_ref(),
        }
    }

    /// The providers there are.
    pub fn offered(&self) -> Vec<SignInWith> {
        SignInWith::ALL.into_iter().filter(|with| self.with(*with).is_some()).collect()
    }
}

#[derive(Debug)]
struct Refreshing(Arc<App>);

impl TokenGrant for Refreshing {
    fn refresh(&self, refresh: &Secret) -> Result<Tokens, OAuthError> {
        self.0.refresh(refresh)
    }
}

pub struct AccountTokens {
    keychain: Arc<dyn Keychain>,
    clock: Arc<dyn Clock>,
    apps: SignInApps,
    /// Each account's, from the first time it is asked for.
    held: Mutex<HashMap<String, Arc<HeldTokens>>>,
    told: OnceLock<Told>,
}

impl fmt::Debug for AccountTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountTokens").finish_non_exhaustive()
    }
}

impl AccountTokens {
    pub fn new(keychain: Arc<dyn Keychain>, clock: Arc<dyn Clock>, apps: SignInApps) -> AccountTokens {
        let keychain = Arc::new(InParts(keychain));
        AccountTokens { keychain, clock, apps, held: Mutex::default(), told: OnceLock::new() }
    }

    /// Who hears that a sign-in ended: the account's logins, through `events`.
    pub(crate) fn tell(&self, directory: &Arc<Directory>, logins: Arc<Logins>, events: Arc<dyn AccountEvents>) {
        let _ = self.told.set(Told::new(directory, logins, events));
    }

    /// `email`'s person signed in, and its provider gave `tokens`.
    pub fn signed_in(&self, email: &str, tokens: Tokens) -> Result<(), Fault> {
        self.of(email).signed_in(tokens)
    }

    fn of(&self, email: &str) -> Arc<HeldTokens> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let new = || Arc::new(HeldTokens::new(self.keychain.clone(), item_of(email), self.clock.clone()));
        held.entry(email.to_owned()).or_insert_with(new).clone()
    }
}

impl AccessTokens for AccountTokens {
    fn access_token(&self, email: &str, with: Option<SignInWith>) -> Result<Secret, Fault> {
        let app = with.and_then(|with| self.apps.with(with)).ok_or(NOT_REGISTERED)?;
        self.of(email).access(&Refreshing(app.clone()), || {
            if let Some(told) = self.told.get() {
                told.rejected(email);
            }
        })
    }

    fn refused(&self, email: &str) {
        self.of(email).refused();
    }

    fn let_go(&self, email: &str) -> Result<(), Fault> {
        self.of(email).let_go()
    }
}

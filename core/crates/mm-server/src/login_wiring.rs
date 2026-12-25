//! How the Rust server logs in at an account's IMAP server: TLS, a loopback server's certificate checked against its
//! pin before the password is read or sent, and the login. Every session it opens, the sync's, the change queue's,
//! reconcile's and a person's reads alike, comes through here, so a login its server refused waits out its hold
//! (`mm_accounts::logins`): nothing is sent, and it fails as the refusal did, so each caller does as it did then. A
//! connection that couldn't be made is told to the sync (`Syncing::unreached`), which says so at once when the trouble
//! may pass and its own sync isn't the one asking.
//!
//! A webmail person's mailbox, and an account signed in to with its provider, log in with an access token
//! (`LoginSecret::Bearer`), not a password. A token the
//! server refuses (`LoginTokenRefused`) is told to their tokens, and the login tried once more with a fresh one. A
//! fresh one refused too is the login's refusal: it is held back as a password refused is, and no token is refreshed
//! for it until the hold ends.

use std::sync::Arc;
use std::time::Duration;

use mm_accounts::credential::CredentialRef;
use mm_accounts::directory::{LoginSecret, Pin};
use mm_accounts::login_hold;
use mm_accounts::logins::Logins;
use mm_accounts::ports::{AccessTokens, AccountChange, AccountEvents, LoginTrouble};
use mm_accounts::{Account, Directory, tls_pin};
use mm_kernel::errors::Fault;
use mm_kernel::seams::Outside;
use mm_mailbox::ports::SessionError;
use mm_mailbox::session::ServerError;
use mm_net::Lines;

/// What `mm_imap` says of a token the server refused: a fresh one may cure it.
pub(crate) const TOKEN_REFUSED: &str = "LoginTokenRefused";

/// Why a login didn't go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// The connection's or the server's, by its class (`mm_imap`'s).
    Imap(mm_imap::Error),
    /// The certificate at a loopback endpoint isn't the one pinned for it: left before a credential went.
    PinMismatch,
    /// What the login needed couldn't be had: the account's server, its pin or its secret.
    Fault(Fault),
}

impl From<Trouble> for ServerError {
    fn from(trouble: Trouble) -> ServerError {
        match trouble {
            Trouble::Imap(e) => e.into(),
            Trouble::PinMismatch => ServerError::Unreachable("TLSPinMismatch"),
            Trouble::Fault(fault) => ServerError::Failed(fault),
        }
    }
}

impl From<Trouble> for SessionError {
    fn from(trouble: Trouble) -> SessionError {
        match trouble {
            Trouble::Imap(e) => e.into(),
            Trouble::PinMismatch => SessionError::Unreachable("TLSPinMismatch"),
            Trouble::Fault(fault) => SessionError::Failed(fault),
        }
    }
}

impl From<Trouble> for LoginTrouble {
    fn from(trouble: Trouble) -> LoginTrouble {
        match trouble {
            Trouble::Imap(mm_imap::Error::Unreachable(class) | mm_imap::Error::Refused(class)) => LoginTrouble(class),
            Trouble::PinMismatch => LoginTrouble("TLSPinMismatch"),
            Trouble::Fault(fault) => LoginTrouble(fault.class),
        }
    }
}

/// Logins at the accounts' IMAP servers, with what the Directory keeps for each, held back after a refusal.
#[derive(Debug)]
pub(crate) struct ImapLogin {
    pub(crate) directory: Arc<Directory>,
    pub(crate) outside: Arc<dyn Outside>,
    /// The database, where a GentleMail account's connection keeps the number it gives each message.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) database: Arc<mm_store::Database>,
    /// Which logins are held back.
    pub(crate) logins: Arc<Logins>,
    /// Who hears that a server refused a login (CredentialsRejected).
    pub(crate) events: Arc<dyn AccountEvents>,
    /// Who hears that a server couldn't be reached: the sync, which says so at once. None in a process that only reads,
    /// whose sync never runs on its own to see the server back.
    pub(crate) unreached: Option<Arc<crate::wiring::LiveSync>>,
    /// Its connections, which a stop may end (`Workers::stop`).
    pub(crate) lines: Arc<Lines>,
    /// What the token logins go by, told of a token the server refused.
    pub(crate) tokens: Arc<dyn AccessTokens>,
}

impl ImapLogin {
    /// A session for `account`, logged in. A login its server refused waits out its hold. One that couldn't be made
    /// is told to the sync.
    pub(crate) fn open(&self, account: &Account, timeout: Duration) -> Result<mm_imap::Session, Trouble> {
        if self.logins.held(account) {
            // One by a token was that refused: held, it still says that signing in again is what helps.
            let by_token = CredentialRef::parse(Some(&account.credential)).takes_a_token();
            let class = if by_token { TOKEN_REFUSED } else { login_hold::REFUSED };
            return Err(Trouble::Imap(mm_imap::Error::Unreachable(class)));
        }
        let opened = self.try_login(account, timeout);
        if let (Err(trouble), Some(sync)) = (&opened, &self.unreached) {
            sync.unreached(&account.email, ServerError::from(*trouble));
        }
        opened
    }

    /// A session for `account` whatever the hold says, for someone who asked. What the server answers counts as any
    /// login's does: a refusal is published (CredentialsRejected), and a login that works ends the hold.
    pub(crate) fn try_login(&self, account: &Account, timeout: Duration) -> Result<mm_imap::Session, Trouble> {
        let (host, port) = account.imap_server().ok_or(Trouble::Fault(Fault::new("NoImapServer")))?;
        let secret = || self.directory.login_secret(account).map_err(Trouble::Fault);
        match self.session_for(&account.email, (&host, port, account.starttls), secret, timeout) {
            Ok(session) => {
                self.logins.accepted(&account.email);
                Ok(session)
            }
            Err(Trouble::Imap(mm_imap::Error::Unreachable(class)))
                if login_hold::refuses(class) || class == TOKEN_REFUSED =>
            {
                let login = self.logins.login_id(account);
                self.events.publish(AccountChange::CredentialsRejected(account.email.clone(), login));
                Err(Trouble::Imap(mm_imap::Error::Unreachable(class)))
            }
            Err(trouble) => Err(trouble),
        }
    }

    /// A session at `host`:`port` for `email`, saved or not, as a draft is tried: nothing is asked of
    /// a hold, or told of how it went. The certificate is pinned for the account saved under that address, if one
    /// is (a draft's may name none), and the secret is read only once the server has passed. A token the server
    /// refused is told to the tokens, and the login tried once more with the fresh one `secret` then gives.
    pub(crate) fn session_for(
        &self,
        email: &str,
        endpoint: (&str, u16, bool),
        secret: impl Fn() -> Result<LoginSecret, Trouble>,
        timeout: Duration,
    ) -> Result<mm_imap::Session, Trouble> {
        match self.attempt(email, endpoint, &secret, timeout) {
            Err(Trouble::Imap(mm_imap::Error::Unreachable(TOKEN_REFUSED))) => {
                self.tokens.refused(email);
                self.attempt(email, endpoint, &secret, timeout)
            }
            done => done,
        }
    }

    /// `session_for`, a token refused tried no more.
    pub(crate) fn attempt(
        &self,
        email: &str,
        (host, port, starttls): (&str, u16, bool),
        secret: &impl Fn() -> Result<LoginSecret, Trouble>,
        timeout: Duration,
    ) -> Result<mm_imap::Session, Trouble> {
        let loopback = tls_pin::is_loopback(host);
        let endpoint = mm_imap::Endpoint { host, port, starttls, loopback };
        let connected = mm_imap::Server::connect(&*self.outside, endpoint, timeout, &self.lines);
        let server = connected.map_err(Trouble::Imap)?;
        if loopback {
            let seen = tls_pin::fingerprint(server.certificate());
            let pinned = self.directory.tls_pin(email, &tls_pin::endpoint(host, port), &seen);
            if pinned.map_err(Trouble::Fault)? == Pin::Other {
                return Err(Trouble::PinMismatch);
            }
        }
        match secret()? {
            LoginSecret::Password(password) => server.login(email, &password),
            LoginSecret::Bearer(token) => server.authenticate(email, &token),
        }
        .map_err(Trouble::Imap)
    }
}

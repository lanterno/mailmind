//! What the Accounts use cases need of the world.

use mm_kernel::errors::Fault;
use serde_json::{Map, Value};

use crate::sign_in::SignInWith;

/// `mailmind.config.json`: the accounts, where each one's secret is, and the top-level settings.
pub trait ConfigFile: Send + Sync + std::fmt::Debug {
    /// The file's contents, a copy of the caller's own, or `{"accounts": []}` when there is no file. A file that
    /// isn't a JSON object is a fault, every time it is read.
    fn read(&self) -> Result<Map<String, Value>, Fault>;

    /// Replace the file with `raw`, atomically and readable by its owner only.
    fn write(&self, raw: &Map<String, Value>) -> Result<(), Fault>;
}

/// 1Password, through its CLI: the secret a reference (`op://Vault/Item/Field`) names, as `op read` prints it.
pub trait OnePassword: Send + Sync + std::fmt::Debug {
    /// What op printed for `reference`, untrimmed, or the class of why it gave nothing: never what op said.
    fn read(&self, reference: &str) -> Result<mm_kernel::seams::Secret, Fault>;
}

/// The process's environment, for a credential that names a variable (`{"env": NAME}`): its value as set, or None.
pub trait Variables: Send + Sync + std::fmt::Debug {
    fn variable(&self, name: &str) -> Option<mm_kernel::seams::Secret>;
}

/// The tokens a sign-in gave, which an account logs in with in place of a password: a webmail person's for the
/// install's mailbox (a session credential), or an account's own from its provider (a signed-in one). An access token
/// for IMAP and SMTP, renewed as it nears its end, and never written in the file.
pub trait AccessTokens: Send + Sync + std::fmt::Debug {
    /// An access token for `email`'s mailbox, from the provider it signed in `with` or the install's own (None), good
    /// for a login now, or the class of why there is none (the person must sign in again, or the provider didn't
    /// answer): never what the provider said.
    fn access_token(&self, email: &str, with: Option<SignInWith>) -> Result<mm_kernel::seams::Secret, Fault>;

    /// The mail server refused the last token given for `email`: the next `access_token` is a fresh one.
    fn refused(&self, email: &str);

    /// `email`'s account is gone, or logs in otherwise now: what its sign-in with a provider left is taken out.
    fn let_go(&self, email: &str) -> Result<(), Fault>;
}

/// What an account's syncs came to, as the Mailbox recorded them, and how its sync stands now. Of an error it holds
/// the class's name and its kind, never what it said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Synced {
    pub account: String,
    pub last_ok_ts: Option<String>,
    pub last_error_ts: Option<String>,
    /// As stored, so an older row may say what no kind says now.
    pub last_error_kind: Option<String>,
    pub last_error: Option<String>,
    pub sync_count: i64,
    /// "ok", "syncing", "error", or "" when none has run since the start.
    pub live: String,
}

/// The Mailbox's record of each account's syncs.
pub trait SyncRecord: Send + Sync + std::fmt::Debug {
    fn sync_record(&self) -> Result<Vec<Synced>, Fault>;
}

/// Why a login didn't work, by the class of its trouble alone (`mm_imap`'s and `mm_net`'s, or a fault's): never
/// what a server said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoginTrouble(pub &'static str);

/// An account's server, asked whether a login works there: a login, and then a logout.
pub trait LoginProbe: Send + Sync + std::fmt::Debug {
    /// Log a saved account in at its saved server, with its saved secret.
    fn saved(&self, account: &crate::Account, timeout: std::time::Duration) -> Result<(), LoginTrouble>;

    /// Log a draft in where it was typed, with the password typed with it.
    fn draft(&self, draft: &crate::draft::Draft, timeout: std::time::Duration) -> Result<(), LoginTrouble>;

    /// Log a saved account in at its saved outgoing (SMTP) server, with its saved secret, and quit. A read-only
    /// process, which sends nothing, tries none and answers Ok.
    fn saved_outgoing(&self, account: &crate::Account, timeout: std::time::Duration) -> Result<(), LoginTrouble>;

    /// Log a draft in at the outgoing server it names, with the password typed with it, and quit; Ok in a read-only
    /// process.
    fn draft_outgoing(&self, draft: &crate::draft::Draft, timeout: std::time::Duration) -> Result<(), LoginTrouble>;

    /// Log `email` in at the IMAP server of a provider's `settings`, with the access token its sign-in there just gave.
    fn signed_in(
        &self,
        email: &str,
        settings: &crate::presets::Settings,
        access: &mm_kernel::seams::Secret,
        timeout: std::time::Duration,
    ) -> Result<(), LoginTrouble>;

    /// The same at the outgoing server they name; Ok in a read-only process.
    fn signed_in_outgoing(
        &self,
        email: &str,
        settings: &crate::presets::Settings,
        access: &mm_kernel::seams::Secret,
        timeout: std::time::Duration,
    ) -> Result<(), LoginTrouble>;
}

/// What happened to an account, once the file holds it or once its server has answered: each names the account by
/// its address, and says nothing of its credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountChange {
    Added(String),
    /// Its settings changed: endpoint, credential, alias, signature, or the certificates trusted for it.
    Changed(String),
    Removed(String),
    /// Its server answered a login with no: which login that was (`login_hold::login_id`).
    CredentialsRejected(String, crate::login_hold::LoginId),
}

/// What this Mac keeps of an account's mail: its stored copies, their bodies and attachments, what was said of them,
/// and each context's state under its address.
pub trait AccountMail: Send + Sync + std::fmt::Debug {
    /// Let all of it go, in one transaction; the server's mail is untouched. How many stored copies went.
    fn forget(&self, email: &str) -> Result<usize, Fault>;
}

/// Who hears of an account's change: its logins, and its IDLE.
pub trait AccountEvents: Send + Sync + std::fmt::Debug {
    fn publish(&self, change: AccountChange);
}

/// A domain's mail servers, as its MX records name them: none when there is no answer, the domain has none, or the
/// lookup failed. It never fails, and asks no nameserver the program may not reach.
pub trait MailHosts: Send + Sync + std::fmt::Debug {
    fn of(&self, domain: &str) -> Vec<String>;
}

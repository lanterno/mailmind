//! What the Settings page does to an account: try its login, trust its certificate again, change the file.

use std::sync::Arc;
use std::time::Duration;

use mm_kernel::errors::{Failure, Problem};
use mm_kernel::parsed::truthy;
use mm_kernel::seams::{Clock, Secret};
use serde_json::{Map, Value, json};

use crate::Directory;
use crate::draft::{self, NotTried};
use crate::login_words::{self, Said, Whose};
use crate::ports::{AccountChange, AccountEvents, AccountMail, LoginProbe, LoginTrouble};
use crate::presets::{self, Settings};
use crate::sign_in::SignInWith;

/// How long each step of a test login may take: a short wait gives quick word of a bad host.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// What a wrong App Password at a Gmail account is told.
pub const GMAIL_REFUSED: &str = "Gmail didn't accept that App Password: paste it again, or create a new one.";
/// What Gmail's refusals of a login come to.
pub const GMAIL_APP_PASSWORD: &str = "Gmail needs an App Password here, not your Google password. If Google offers \
                                      none, Advanced Protection or a Workspace admin has switched them off.";
pub const GMAIL_WEB_SIGN_IN: &str =
    "Google wants you to sign in on the web first: sign in to Gmail in your browser, then test again.";
pub const GMAIL_IMAP_OFF: &str =
    "IMAP is switched off for this account: turn it on in Gmail's settings, or ask your Workspace admin to.";
/// MailMind has no password for the account (`NoCredential`): none in the Keychain, or wherever the account says it
/// is, so nothing was sent and no server refused anything.
pub const NO_PASSWORD: &str = "no password";
/// A signed-in person's mailbox has no token to log in with: the sign-in ended (`SignInNeeded`), or the mail server
/// refused the token it was given even once it was fresh (`LoginTokenRefused`). No password helps: signing in does.
pub const SIGN_IN_NEEDED: &str = "sign in needed";

/// A connection's trouble in words that are safe to show: what went wrong, never what the server or the error said.
/// Each of Gmail's refusals (`mm_imap`'s) says what to do.
pub fn quiet(trouble: LoginTrouble) -> &'static str {
    match trouble.0 {
        "LoginNeedsAppPassword" => GMAIL_APP_PASSWORD,
        "LoginNeedsWebSignIn" => GMAIL_WEB_SIGN_IN,
        "LoginImapOff" => GMAIL_IMAP_OFF,
        "TLSPinMismatch" => "certificate changed",
        // A 1Password read that failed says what a password refused says.
        "LoginRefused" | "LoginUnavailable" | "Unsendable" | "OpReadFailed" => "AUTHENTICATIONFAILED",
        // A password the file holds itself is never used, so there is none; `login_words` says where to put it.
        "NoCredential" | "PlaintextSecret" => NO_PASSWORD,
        "SignInNeeded" | "LoginTokenRefused" => SIGN_IN_NEEDED,
        "ConnectionRefused" => "connection refused",
        "Timeout" => "timeout",
        "NameNotResolved" => "host not found",
        "CertificateNotVerified" => "certificate not trusted",
        "TlsError" | "TlsOrProtocolError" | "SpokeBeforeTls" => "no secure connection",
        "ConnectionLost" | "Abort" => "connection lost",
        other => other,
    }
}

/// `quiet`'s words for a test of an account of the type `kind`: a login refused at a Gmail account says so of its App
/// Password, where any other's says what it always said.
pub fn quiet_for(trouble: LoginTrouble, kind: Option<&str>) -> &'static str {
    if kind == Some("gmail") && trouble.0 == crate::login_hold::REFUSED { GMAIL_REFUSED } else { quiet(trouble) }
}

/// What a sign-in the Keychain wouldn't keep is told.
const NOT_KEPT: &str = "The Keychain didn't keep the sign-in. Is the login keychain locked?";
/// What one whose account couldn't be written down is told.
const NOT_SAVED: &str = "MailMind couldn't save this account: its settings file couldn't be read or written.";

/// What a request asked of an account, as its schema handed it on.
pub type Asked = Map<String, Value>;

/// Which login of a test didn't work: the IMAP server's (or the draft as typed), or the outgoing server's, tried only
/// once the IMAP server had let the account in.
#[derive(Clone, Copy, Debug)]
enum Tried {
    Login(LoginTrouble),
    Outgoing(LoginTrouble),
}

/// What a test of an account's login comes to.
#[derive(Debug)]
pub struct Connections {
    directory: Arc<Directory>,
    probe: Arc<dyn LoginProbe>,
    events: Arc<dyn AccountEvents>,
    clock: Arc<dyn Clock>,
    /// What this Mac keeps of an account's mail, which a removal may let go; None where nothing is kept.
    mail: Option<Arc<dyn AccountMail>>,
}

/// What a sign-in with an account's provider gave: who it is for, where their mail is, and the token to try it with.
#[derive(Debug)]
pub struct SignedIn<'a> {
    pub email: &'a str,
    pub with: SignInWith,
    pub at: Settings,
    pub access: &'a Secret,
}

/// What an account saved by its sign-in is: its row, as the API may show it, and what a person is told where it reads
/// mail and can't send.
#[derive(Debug)]
pub struct Saved {
    pub account: Value,
    pub but: Option<Said>,
}

/// What trusting an account's certificate again asks of the sync.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trusted {
    /// The account is enabled: its sync is to run again, which pins the certificate it meets now.
    SyncAgain(String),
    /// It is disabled, and waits until it is enabled.
    Waits(String),
}

impl Connections {
    pub fn new(
        directory: Arc<Directory>,
        probe: Arc<dyn LoginProbe>,
        events: Arc<dyn AccountEvents>,
        clock: Arc<dyn Clock>,
    ) -> Connections {
        Connections { directory, probe, events, clock, mail: None }
    }

    /// The same, with what this Mac keeps of each account's mail, for a removal that lets it go.
    #[must_use]
    pub fn keeping_mail(mut self, mail: Arc<dyn AccountMail>) -> Connections {
        self.mail = Some(mail);
        self
    }

    /// Try a saved account's login at its saved servers (`{email}`), or a draft's where it was typed (`{draft}`), and
    /// write nothing: its IMAP server's, then, once that has let it in, its outgoing (SMTP) server's. A login that
    /// didn't work is an answer (`connect: false`): its class in `quiet_for`'s words for its type (`error`), the
    /// outgoing server's after "SMTP ", and what a person is told of it and where they may go next (`says`, `link`,
    /// `login_words`); an account the file doesn't hold is NotFound, and a draft that may not be tried Refused.
    pub fn test(&self, body: &Asked) -> Result<Value, Failure> {
        let started = self.clock.now();
        let draft = body.get("draft").filter(|d| truthy(d));
        // The account's type, which says how a refusal is put: a draft's as it names one, generic IMAP's when it names
        // none.
        let kind: Option<String>;
        // Its IMAP host, by which the words name its provider.
        let host: Option<String>;
        let tried = match draft {
            // A webmail person adds no account, so a draft's servers are never tried for them.
            Some(_) if !self.directory.adds_accounts() => {
                return Err(Problem::refused(crate::directory::ONLY_PROVISIONED).into());
            }
            Some(Value::Object(draft)) => {
                kind = draft.get("type").map_or(Some("imap"), Value::as_str).map(str::to_owned);
                host = draft.get("host").and_then(Value::as_str).map(str::to_owned);
                match draft::throwaway_account(draft) {
                    Ok(draft) => self
                        .probe
                        .draft(&draft, PROBE_TIMEOUT)
                        .map_err(Tried::Login)
                        .and_then(|()| self.probe.draft_outgoing(&draft, PROBE_TIMEOUT).map_err(Tried::Outgoing))
                        .map(|()| draft.email.map_or(Value::Null, Value::from)),
                    Err(NotTried::BadPort) => Err(Tried::Login(LoginTrouble(draft::BAD_PORT))),
                    Err(NotTried::BadSmtpPort) => Err(Tried::Login(LoginTrouble(draft::BAD_SMTP_PORT))),
                    Err(NotTried::Refused(said)) => return Err(Problem::refused(said).into()),
                }
            }
            Some(_) => return Err(Problem::bad_request().into()),
            None => {
                let named = body.get("email").and_then(Value::as_str);
                let saved = match named {
                    Some(email) => self.directory.get(email)?,
                    None => None,
                };
                let saved = saved.ok_or_else(|| Problem::not_found("account not found"))?;
                kind = Some(saved.kind.clone());
                host = saved.host.as_str().map(str::to_owned);
                self.probe
                    .saved(&saved, PROBE_TIMEOUT)
                    .map_err(Tried::Login)
                    .and_then(|()| self.probe.saved_outgoing(&saved, PROBE_TIMEOUT).map_err(Tried::Outgoing))
                    .map(|()| Value::from(saved.email))
            }
        };
        Ok(match tried {
            Ok(email) => {
                let ms = (self.clock.now().micros() - started.micros()) / 1000;
                json!({"ok": true, "connect": true, "email": email, "detail": "login ok", "ms": ms})
            }
            Err(trouble) => {
                let email = body.get("email").filter(|e| truthy(e)).or_else(|| draft.and_then(|d| d.get("email")));
                let whose =
                    Whose { kind: kind.as_deref(), host: host.as_deref(), email: email.and_then(Value::as_str) };
                let (error, said) = match trouble {
                    Tried::Login(trouble) => {
                        let error = quiet_for(trouble, kind.as_deref());
                        (error.to_owned(), login_words::said_for(trouble, error, whose, false))
                    }
                    Tried::Outgoing(trouble) => {
                        let error = quiet(trouble);
                        (format!("SMTP {error}"), login_words::said_for(trouble, error, whose, true))
                    }
                };
                json!({"ok": true, "connect": false, "email": email, "error": error, "says": said.says,
                       "link": presets::link_json(said.link)})
            }
        })
    }

    /// Trust the account's servers again after its loopback certificate changed (Bridge reinstalled or reset):
    /// forget its pins (`trust_cert`). NotFound for an account the file doesn't hold.
    pub fn trust_cert(&self, email: Option<&str>) -> Result<Trusted, Failure> {
        let email = mm_kernel::text::strip(email.unwrap_or_default());
        let saved_as = self.directory.forget_tls_pins(email)?.ok_or_else(|| Problem::not_found("not found"))?;
        self.events.publish(AccountChange::Changed(saved_as));
        let enabled = self.directory.accounts()?.iter().any(|a| a.email == email);
        Ok(if enabled { Trusted::SyncAgain(email.to_owned()) } else { Trusted::Waits(email.to_owned()) })
    }

    /// Add an account (`change("add")`).
    pub fn add(&self, body: &Asked) -> Result<Value, Failure> {
        let row = self.directory.add_account(body)?;
        if let Some(email) = row.get("email").and_then(Value::as_str) {
            self.events.publish(AccountChange::Added(email.to_owned()));
        }
        Ok(json!({"ok": true, "account": row}))
    }

    /// Save the account a person signed in to with its provider (`Directory::signed_in`), once its mailbox has let them
    /// in: the provider gives its token for whichever address signed in there, and says nothing of whether its mail may
    /// be read. `keep` keeps what the sign-in renews its token with, before the file names it. What stops it is said in
    /// words for the person, and nothing is written.
    pub fn signed_in(
        &self,
        signed_in: &SignedIn<'_>,
        keep: impl FnOnce() -> Result<(), mm_kernel::errors::Fault>,
    ) -> Result<Saved, Said> {
        let SignedIn { email, with, at, access } = signed_in;
        let whose = Whose { kind: Some(at.kind), host: at.imap.map(|imap| imap.host), email: Some(email) };
        let words = |trouble, outgoing| login_words::said_for(trouble, quiet(trouble), whose, outgoing);
        self.probe.signed_in(email, at, access, PROBE_TIMEOUT).map_err(|trouble| words(trouble, false))?;
        let sends = self.probe.signed_in_outgoing(email, at, access, PROBE_TIMEOUT);
        keep().map_err(|_| Said { says: NOT_KEPT.to_owned(), link: None })?;
        let saved = self.directory.signed_in(email, *with, at);
        let (account, added) = saved.map_err(|failure| Said {
            says: match failure {
                Failure::Problem(problem) => problem.said,
                Failure::Fault(_) => NOT_SAVED.to_owned(),
            },
            link: None,
        })?;
        let changed = if added { AccountChange::Added } else { AccountChange::Changed };
        self.events.publish(changed((*email).to_owned()));
        Ok(Saved { account, but: sends.err().map(|trouble| words(trouble, true)) })
    }

    /// Change what the body names of the account saved under its `email` (`change("edit")`).
    pub fn edit(&self, body: &Asked) -> Result<Value, Failure> {
        let email = body.get("email").and_then(Value::as_str).unwrap_or_default();
        let row = self.directory.update_account(email, body)?.ok_or_else(|| Problem::not_found("not found"))?;
        if let Some(email) = row.get("email").and_then(Value::as_str) {
            self.events.publish(AccountChange::Changed(email.to_owned()));
        }
        Ok(json!({"ok": true, "account": row}))
    }

    /// Remove the account saved under the body's `email` (`change("delete")`), and with `delete_mail`, what this Mac
    /// keeps of its mail: how many stored copies went is `mail_deleted`. Its mail on the server is untouched.
    ///
    /// Who hears of the removal hears first (its logins, IDLE, a sync reading its mail, which stops), so nothing of
    /// the account is still at work as its mail goes.
    pub fn delete(&self, body: &Asked) -> Result<Value, Failure> {
        let asked = body.get("email").cloned().unwrap_or(Value::Null);
        let saved_as = self
            .directory
            .remove_account(asked.as_str().unwrap_or_default())?
            .ok_or_else(|| Problem::not_found("not found"))?;
        self.events.publish(AccountChange::Removed(saved_as.clone()));
        let forgotten = match (body.get("delete_mail").is_some_and(truthy), &self.mail) {
            (true, Some(mail)) => Some(mail.forget(&saved_as)?),
            _ => None,
        };
        Ok(match forgotten {
            Some(n) => json!({"ok": true, "removed": asked, "mail_deleted": n}),
            None => json!({"ok": true, "removed": asked}),
        })
    }

    /// Keep `typed` as the Proton Bridge's password, in the login Keychain (`set_bridge_password`). Each account that
    /// logs in with it has changed: a login its server refused is let go, and IDLE logs in afresh.
    pub fn set_bridge_password(&self, typed: Secret) -> Result<(), Failure> {
        self.directory.set_bridge_password(typed)?;
        self.bridged_changed()
    }

    /// Take the Bridge's password out of the login Keychain (`clear_bridge_password`), and say so of each account
    /// that logs in with it.
    pub fn clear_bridge_password(&self) -> Result<(), Failure> {
        self.directory.clear_bridge_password()?;
        self.bridged_changed()
    }

    fn bridged_changed(&self) -> Result<(), Failure> {
        for email in self.directory.bridged()? {
            self.events.publish(AccountChange::Changed(email));
        }
        Ok(())
    }
}

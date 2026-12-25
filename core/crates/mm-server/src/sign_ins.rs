//! Signing in to an account with its provider, in the person's browser. Settings asks for the provider's page to send
//! them to (`begin`), then how the sign-in stands (`stands`), until the account is saved or it is told why not.
//!
//! One is under way at a time: beginning another ends the one before, and so do giving up (`end`), `LONGEST` and the
//! app's stop. The browser's answer comes back to a port open for as long (`mm_oauth::installed`). Its code is exchanged
//! for tokens, and the account is saved once its mailbox has let them in (`Connections::signed_in`): the token a
//! provider gives is for whoever signed in there, which may be another of the person's addresses.
//!
//! The page's address holds the address asked for, which its provider is told so that it fills it in. Neither it, a
//! code nor a token reaches the log.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use mm_accounts::Directory;
use mm_accounts::connections::{Connections, Saved, SignedIn};
use mm_accounts::login_words::Said;
use mm_accounts::ports::AccessTokens as _;
use mm_accounts::presets;
use mm_accounts::sign_in::SignInWith;
use mm_kernel::errors::{Failure, Kind, Problem};
use mm_kernel::log;
use mm_kernel::seams::{Secret, keepable_name};
use mm_oauth::OAuthError;
use mm_oauth::installed::{App, Asking, NoCode};
use serde_json::{Value, json};

use crate::account_tokens::{AccountTokens, SignInApps, item_of};

const TAG: &str = "sign-in";
/// How long a person has to sign in: a password to find, a second factor to fetch.
pub const LONGEST: Duration = Duration::from_secs(10 * 60);

/// How a sign-in stands.
#[derive(Debug)]
enum Stands {
    /// The browser hasn't come back.
    Waiting,
    /// It has, and the account is being tried and saved.
    Checking,
    Done(Saved),
    Failed(Said),
}

#[derive(Debug)]
struct Underway {
    id: String,
    over: AtomicBool,
    stands: Mutex<Stands>,
}

impl Underway {
    fn stands(&self) -> MutexGuard<'_, Stands> {
        self.stands.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_over(&self) -> bool {
        self.over.load(Ordering::SeqCst)
    }
}

/// The sign-ins of a person's own app.
#[derive(Debug)]
pub struct SignIns {
    apps: SignInApps,
    tokens: Arc<AccountTokens>,
    directory: Arc<Directory>,
    connections: Arc<Connections>,
    underway: Mutex<Option<Arc<Underway>>>,
}

fn said(says: impl Into<String>) -> Said {
    Said { says: says.into(), link: None }
}

impl SignIns {
    pub(crate) fn new(
        apps: SignInApps,
        tokens: Arc<AccountTokens>,
        directory: Arc<Directory>,
        connections: Arc<Connections>,
    ) -> SignIns {
        SignIns { apps, tokens, directory, connections, underway: Mutex::default() }
    }

    fn underway(&self) -> MutexGuard<'_, Option<Arc<Underway>>> {
        self.underway.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begin signing in to `email` with `with`: its number, and the page to send the browser to. The one before is over.
    pub fn begin(self: &Arc<Self>, with: SignInWith, email: &str) -> Result<Value, Failure> {
        if !self.directory.adds_accounts() {
            return Err(Problem::refused(mm_accounts::directory::ONLY_PROVISIONED).into());
        }
        let unknown = || Problem::refused(format!("MailMind can't sign in with {} yet", with.name()));
        let app = self.apps.with(with).ok_or_else(unknown)?.clone();
        let invalid = || Problem::refused("a valid email is required");
        let typed = Some(mm_kernel::text::strip(email)).filter(|typed| typed.contains('@')).ok_or_else(invalid)?;
        // What renews the sign-in is kept under the address: an account's own, however it is typed this time.
        let email = self.directory.saved_as(typed)?.unwrap_or_else(|| typed.to_owned());
        if !keepable_name(&item_of(&email)) {
            return Err(invalid().into());
        }
        let no_port = |_| Problem::new(Kind::Unreachable, "MailMind couldn't get ready for the sign-in. Try again.");
        let asking = Asking::begin().map_err(no_port)?;
        let id = mm_oauth::random_value().map_err(no_port)?;
        let url = app.authorize_url(&asking, &email);
        let begun =
            Arc::new(Underway { id: id.clone(), over: AtomicBool::new(false), stands: Mutex::new(Stands::Waiting) });
        if let Some(before) = self.underway().replace(begun.clone()) {
            before.over.store(true, Ordering::SeqCst);
        }
        let signs_in = self.clone();
        let run = move || signs_in.carry_out(&begun, &app, &asking, with, &email);
        let started = std::thread::Builder::new().name("sign-in".to_owned()).spawn(run);
        started.map_err(|_| no_port(OAuthError::Unreachable("NoThread")))?;
        Ok(json!({"ok": true, "id": id, "url": url}))
    }

    /// How the sign-in `id` stands. NotFound for one that is over, and forgotten.
    pub fn stands(&self, id: &str) -> Result<Value, Failure> {
        let underway = self.underway().clone().filter(|underway| underway.id == id);
        let underway = underway.ok_or_else(|| Problem::not_found("This sign-in is over. Start it again."))?;
        let stands = underway.stands();
        let (state, account, told) = match &*stands {
            Stands::Waiting => ("waiting", None, None),
            Stands::Checking => ("checking", None, None),
            Stands::Done(saved) => ("done", Some(&saved.account), saved.but.as_ref()),
            Stands::Failed(why) => ("failed", None, Some(why)),
        };
        Ok(json!({
            "ok": true,
            "state": state,
            "account": account,
            "says": told.map(|told| &told.says),
            "link": presets::link_json(told.and_then(|told| told.link)),
        }))
    }

    /// Give the sign-in `id` up, where it is under way still.
    pub fn end(&self, id: &str) {
        let mut underway = self.underway();
        if let Some(over) = underway.take_if(|underway| underway.id == id) {
            over.over.store(true, Ordering::SeqCst);
        }
    }

    /// The app stops: no one waits for a browser any more.
    pub fn stop(&self) {
        if let Some(over) = self.underway().take() {
            over.over.store(true, Ordering::SeqCst);
        }
    }

    fn carry_out(&self, underway: &Underway, app: &App, asking: &Asking, with: SignInWith, email: &str) {
        let came = asking.code(Instant::now() + LONGEST, || underway.is_over());
        let ended = match came {
            Err(NoCode::Over) => return,
            Err(why) => Err(no_code(why, with)),
            Ok(code) => {
                *underway.stands() = Stands::Checking;
                self.finish(app, asking, &code, with, email)
            }
        };
        *underway.stands() = match ended {
            Ok(saved) => Stands::Done(saved),
            Err(why) => Stands::Failed(why),
        };
    }

    fn finish(&self, app: &App, asking: &Asking, code: &Secret, with: SignInWith, email: &str) -> Result<Saved, Said> {
        let tokens = app.exchange(asking, code).map_err(|error| {
            log::warning(TAG, "a sign-in's code gave no tokens", &[], Some(class(error)));
            said(match error {
                OAuthError::Unreachable(_) => {
                    format!("{} didn't answer. Check the connection, then sign in again.", with.name())
                }
                _ => format!("{} didn't finish the sign-in. Try again.", with.name()),
            })
        })?;
        let at = self.apps.at.or_else(|| presets::signed_in_at(email, with));
        let at = at.ok_or_else(|| said("MailMind doesn't know this address's mail servers."))?;
        let access = Secret::new(tokens.access.expose().to_owned());
        let mut kept = false;
        let keep = || {
            self.tokens.signed_in(email, tokens)?;
            kept = true;
            Ok(())
        };
        let saved = self.connections.signed_in(&SignedIn { email, with, at, access: &access }, keep);
        // One that couldn't be written down leaves nothing behind, unless an account logs in by it already.
        if saved.is_err() && kept && !matches!(self.directory.get(email), Ok(Some(_))) {
            let _ = self.tokens.let_go(email);
        }
        saved
    }
}

fn no_code(why: NoCode, with: SignInWith) -> Said {
    said(match why {
        NoCode::Declined => format!("You didn't sign in: {} was told no, or its page was closed.", with.name()),
        NoCode::TimedOut => {
            "Nobody signed in, so MailMind stopped waiting. Start it again when you're ready.".to_owned()
        }
        NoCode::Refused | NoCode::Over => {
            format!("{} didn't let MailMind sign you in. Your organisation may have to allow it first.", with.name())
        }
    })
}

/// An error's class, for the log.
fn class(error: OAuthError) -> &'static str {
    match error {
        OAuthError::InvalidGrant => "invalid_grant",
        OAuthError::InvalidClient => "invalid_client",
        OAuthError::Unreachable(why) | OAuthError::Refused(why) => why,
    }
}

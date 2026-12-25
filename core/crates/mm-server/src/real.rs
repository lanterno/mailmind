//! The seams as `mailmind-server` runs: the system's clock, nothing between the app and its files, hosts and
//! programs, the sanitizer itself, the system's nameservers, the model servers MailMind knows of, and the system's
//! monotonic clock for the IMAP gates. Its Keychain is the login Keychain (`login_keychain`), or on a server with none
//! the install's sealed items (`sealed_keychain`). Where the log goes is `logging`'s.

use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use mm_content::sanitize::Sanitized;
use mm_kernel::log::{Line, Sink};
use mm_kernel::seams::{Clock, Moment, Outside, Tripped};
use mm_mailbox::ports::Sanitizer;
use mm_oauth::installed;

use crate::account_tokens::SignInApps;
use crate::app::Seams;
use crate::environment::{Environment, Settings};
#[cfg(not(target_os = "ios"))]
use crate::login_keychain::LoginKeychain;
use crate::people::{LayeredKeychain, PeopleParts, PersonId};
use crate::person_outside::PersonOutside;
use crate::sealed_keychain::SealedKeychain;

/// The client id of MailMind's app as registered with Microsoft (docs/microsoft.md), no secret. None: Sign in with
/// Microsoft isn't offered, but where MAILMIND_MICROSOFT_CLIENT names one.
pub const MICROSOFT_CLIENT: Option<&str> = None;

/// This app as the providers a person's account may sign in with know it, `named` in place of this build's own
/// registration with Microsoft. None on a phone, which lets go of an app its person has left for the browser, and of
/// the port the browser comes back to with it.
pub fn sign_in(named: Option<&str>) -> SignInApps {
    let registered = named.or(MICROSOFT_CLIENT).filter(|_| !cfg!(any(target_os = "ios", target_os = "android")));
    let app = registered.and_then(|id| installed::App::new(id, installed::MICROSOFT, Arc::new(Unguarded)));
    SignInApps { microsoft: app.map(Arc::new), at: None }
}

/// The seams `mailmind-server` runs on. Nothing in it reads the environment to choose them.
pub fn seams() -> Seams {
    Seams {
        clock: Arc::new(SystemClock),
        outside: Arc::new(Unguarded),
        #[cfg(target_os = "ios")]
        keychain: Arc::new(crate::ios_keychain::DeviceKeychain),
        #[cfg(not(target_os = "ios"))]
        keychain: Arc::new(LoginKeychain::new(Arc::new(Unguarded))),
        sanitizer: Arc::new(Sanitizing),
        mail_hosts: Arc::new(crate::mail_hosts::SystemMailHosts::new(Arc::new(Unguarded))),
        local_ai: Arc::new(crate::local_ai::LocalModelServers::known(Arc::new(Unguarded))),
        sign_in: sign_in(None),
        gate_time: Arc::new(crate::gates::Monotonic),
    }
}

/// `seams()`, signing in with Microsoft as MAILMIND_MICROSOFT_CLIENT says, and with the install's sealed items in the
/// Keychain's place when MAILMIND_INSTALL_KEY_FILE names its key's file: a webmail install, on a server with none.
pub fn seams_for(environment: &Environment, settings: &Settings) -> Result<Seams, String> {
    let mut seams = Seams { sign_in: sign_in(environment.microsoft_client()), ..seams() };
    if let Some(key_file) = environment.install_key_file()? {
        let sealed = SealedKeychain::open(&key_file, &settings.home, seams.outside.clone())?;
        seams.keychain = Arc::new(sealed);
    }
    Ok(seams)
}

/// A webmail person's seams, made from the process's (`parts.seams`): the clock, the sanitizer and the nameservers
/// as they are, an `Outside` that keeps them to their own folder and to public hosts (`PersonOutside`), a keychain that
/// reads the install's AI keys and keeps everything else in their own sealed items (`LayeredKeychain`), no model server
/// on this machine, and no provider to sign in with: their accounts are the install's to provide.
pub fn seams_for_person(parts: &PeopleParts, folder: &Path, id: &PersonId) -> Result<Seams, String> {
    let base = &parts.seams;
    let outside =
        PersonOutside::new(base.outside.clone(), folder.to_path_buf(), parts.dist.clone(), parts.reach.clone());
    let own = person_keychain(parts, folder, id)?;
    Ok(Seams {
        clock: base.clock.clone(),
        outside: Arc::new(outside),
        keychain: Arc::new(LayeredKeychain::new(parts.install.clone(), Arc::new(own))),
        sanitizer: base.sanitizer.clone(),
        mail_hosts: base.mail_hosts.clone(),
        local_ai: Arc::new(crate::local_ai::NoLocalServers),
        sign_in: SignInApps::default(),
        gate_time: Arc::new(crate::gates::Monotonic),
    })
}

/// A webmail person's own sealed items, in their folder's `sealed`, under the key derived from the install's for them.
pub fn person_keychain(parts: &PeopleParts, folder: &Path, id: &PersonId) -> Result<SealedKeychain, String> {
    let sealed = folder.join(crate::sealed_keychain::FOLDER);
    SealedKeychain::open_for(&parts.key_file, &sealed, id.expose().as_bytes(), parts.seams.outside.clone())
}

/// The system's clock.
#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Moment {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Moment::from_micros(i64::try_from(since.as_micros()).unwrap_or(i64::MAX))
    }
}

/// Lets every file, host and program through.
#[derive(Debug, Default)]
pub struct Unguarded;

impl Outside for Unguarded {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

/// The sanitizer itself (`mm_content::sanitize`): the only one this server has.
#[derive(Debug, Default)]
pub struct Sanitizing;

impl Sanitizer for Sanitizing {
    fn sanitize(&self, html: &str, load_images: bool, fold: bool) -> Sanitized {
        mm_content::sanitize::sanitize(html, load_images, fold)
    }
}

/// Each line on standard error, as `LEVEL [tag] message`, its fields put in where the message names them and the
/// class of what went wrong after it (`logging::terminal`). A value that looks like an address is withheld. The test
/// launcher's log; `mailmind-server` and the Mac app's host install `logging`'s, which keeps a file too.
#[derive(Debug, Default)]
pub struct StandardError;

impl Sink for StandardError {
    fn write(&self, line: &Line<'_>) {
        let _ = writeln!(std::io::stderr().lock(), "{}", crate::logging::terminal(line));
    }
}

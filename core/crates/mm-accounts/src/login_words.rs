//! What a test of an account's login that didn't work says to a person: a sentence that says what went wrong and
//! what to do next, and the page that helps, by the kind of trouble `connections::quiet` named. The class stays in
//! the answer's `error`, for the owner.
//!
//! The words come from `quiet`'s, never a server's or an error's, so the same trouble always reads the same: a
//! password refused (and the provider's page where an app password is made), a server that didn't answer, a
//! certificate not trusted, Proton Bridge not running. A trouble at the outgoing (SMTP) server, met only once the
//! incoming one let MailMind in, says reading mail works.

use crate::connections::{
    GMAIL_APP_PASSWORD, GMAIL_IMAP_OFF, GMAIL_REFUSED, GMAIL_WEB_SIGN_IN, NO_PASSWORD, SIGN_IN_NEEDED,
};
use crate::directory::PLAINTEXT;
use crate::draft::{BAD_PORT, BAD_SMTP_PORT};
use crate::ports::LoginTrouble;
use crate::presets::{self, Link, Provider};
use crate::sign_in::SignInWith;

/// What the person is told, and where they may go next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub says: String,
    pub link: Option<Link>,
}

/// The account a test tried, as far as its words need it: its type, its IMAP host, and its address.
#[derive(Clone, Copy, Debug, Default)]
pub struct Whose<'a> {
    pub kind: Option<&'a str>,
    pub host: Option<&'a str>,
    pub email: Option<&'a str>,
}

/// The provider an account is at: by its type, then its IMAP host, then its address's domain.
fn provider(whose: Whose<'_>) -> Option<&'static Provider> {
    if let Some(kind @ ("gmail" | "proton")) = whose.kind {
        return presets::PROVIDERS.iter().find(|p| p.preset == kind);
    }
    whose
        .host
        .and_then(presets::provider_of_host)
        .or_else(|| whose.email.and_then(presets::domain_of).and_then(|d| presets::provider_of_domain(&d)))
}

fn said(says: impl Into<String>, link: Option<Link>) -> Said {
    Said { says: says.into(), link }
}

/// What an account whose only password is written in `mailmind.config.json` is told: that one is never used, and
/// where it goes instead. It holds nothing of the file's.
pub const PASSWORD_IN_FILE: &str = "mailmind.config.json holds this account's password itself, and MailMind never \
                                    uses a password written there. Type the password in Settings: MailMind keeps it \
                                    in this Mac's Keychain and takes it out of the file.";

/// What a test's `trouble` says, `error` being `quiet`'s word for it (`said_of`). A password the file holds itself
/// reads to `quiet` as no password, which it is to a server, and says here why there is none.
pub fn said_for(trouble: LoginTrouble, error: &str, whose: Whose<'_>, outgoing: bool) -> Said {
    if trouble.0 == PLAINTEXT.class { said(PASSWORD_IN_FILE, None) } else { said_of(error, whose, outgoing) }
}

/// What a test's trouble says: `error` is `quiet`'s word for it, at the incoming server, or at the outgoing one when
/// `outgoing`.
pub fn said_of(error: &str, whose: Whose<'_>, outgoing: bool) -> Said {
    let at = provider(whose);
    let proton = at.is_some_and(|p| p.preset == "proton");
    match error {
        // Gmail's refusals are said in sentences of their own already: the App Password ones send to Google's page.
        GMAIL_REFUSED | GMAIL_APP_PASSWORD => said(error, Some(presets::GOOGLE_APP_PASSWORDS)),
        GMAIL_WEB_SIGN_IN | GMAIL_IMAP_OFF => said(error, None),
        // Its sign-in may be good, and its mailbox closed to every app: which of the two, its server doesn't say.
        SIGN_IN_NEEDED if at.is_some_and(|p| p.sign_in == Some(SignInWith::Microsoft)) => said(
            if outgoing {
                "Reading mail works, but Microsoft doesn't let this account send through another app. An organisation \
                 may have to allow it (SMTP AUTH)."
            } else {
                "Microsoft didn't let MailMind in to this mailbox. Sign in again, with this address, and check that \
                 IMAP is on: at Outlook.com, under Settings, Mail, Forwarding and IMAP."
            },
            (!outgoing).then_some(presets::OUTLOOK_IMAP),
        ),
        SIGN_IN_NEEDED => said(
            "Your sign-in has ended, so MailMind can't read your mail for now. Sign in again: nothing else needs to \
             change.",
            None,
        ),
        BAD_PORT => said("The port must be a number from 1 to 65535.", None),
        BAD_SMTP_PORT => said("The outgoing server's port must be a number from 1 to 65535.", None),
        "connection refused" if proton && !outgoing => said(
            "Proton Bridge isn't running. Open Bridge and wait until it says it is connected, then test again.",
            Some(presets::PROTON_BRIDGE),
        ),
        "certificate changed" => said(
            "The mail server on this Mac showed a different certificate, so MailMind didn't send your password. If \
             you reinstalled or reset Proton Bridge, trust the new one in Settings.",
            None,
        ),
        NO_PASSWORD if proton => said(
            "MailMind has no Proton Bridge password: this Mac's Keychain doesn't hold one. Keep the password Bridge \
             shows for this address under Proton Bridge password, then test again.",
            Some(presets::PROTON_BRIDGE),
        ),
        NO_PASSWORD if outgoing => said(
            "Reading mail works, but MailMind has no password for the outgoing server. Type it again, then test \
             again.",
            None,
        ),
        NO_PASSWORD => said(
            "MailMind has no password for this account: this Mac's Keychain doesn't hold one. Type the password \
             again, then test again.",
            None,
        ),
        "AUTHENTICATIONFAILED" if outgoing => said(
            "Reading mail works, but the outgoing server didn't accept the password. Check the outgoing server's \
             settings.",
            None,
        ),
        "AUTHENTICATIONFAILED" if proton => said(
            "Proton Bridge didn't accept that password. Use the password Bridge shows for this address, not your \
             Proton password.",
            Some(presets::PROTON_BRIDGE),
        ),
        "AUTHENTICATIONFAILED" => match at {
            // Microsoft's accounts take its own sign-in, which no password can stand in for.
            Some(p) if p.sign_in.is_some() => said(
                format!("{name} takes no password from other apps: sign in with {name} instead.", name = p.name),
                None,
            ),
            Some(p) if p.link.is_some() => said(
                format!(
                    "{name} didn't accept that password. {name} takes an app password, not your account's own \
                     password: make one, then paste it here.",
                    name = p.name
                ),
                p.link,
            ),
            _ => said(
                "The server didn't accept that address and password. Check them; if your provider offers app \
                 passwords, make one and paste it here.",
                None,
            ),
        },
        "connection refused" | "timeout" | "host not found" if outgoing => {
            said("Reading mail works, but the outgoing server didn't answer. Check its name and port.", None)
        }
        "connection refused" | "timeout" | "host not found" => {
            said("The server didn't answer. Check the server's name and port, and that this Mac is online.", None)
        }
        "certificate not trusted" if outgoing => said(
            "Reading mail works, but the outgoing server's certificate isn't trusted, so MailMind didn't send your \
             password. Check its name.",
            None,
        ),
        "certificate not trusted" => said(
            "The server's certificate isn't trusted, so MailMind didn't send your password. Check the server's name: \
             use the one your provider gives.",
            None,
        ),
        "no secure connection" if outgoing => said(
            "Reading mail works, but a secure connection to the outgoing server couldn't be made. Check its port and \
             whether it wants TLS or STARTTLS.",
            None,
        ),
        "no secure connection" => said(
            "A secure connection couldn't be made. Check the port, and whether the server wants TLS or STARTTLS.",
            None,
        ),
        _ if outgoing => {
            said("Reading mail works, but MailMind couldn't log in to the outgoing server. Check its settings.", None)
        }
        _ => said("MailMind couldn't log in. Check the address, the password and the server's settings.", None),
    }
}

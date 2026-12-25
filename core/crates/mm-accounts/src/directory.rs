//! The accounts as `mailmind.config.json` holds them, and what is kept for each: the use cases that read the file,
//! the one write a connection makes, a certificate's pin, and the changes Settings makes.

use std::sync::{Arc, Mutex, MutexGuard};

use mm_kernel::ai_provider::{self, AiProvider};
use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_kernel::log;
use mm_kernel::parsed::truthy;
use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Secret, keepable_name, keepable_secret};
use mm_kernel::when;
use serde_json::{Map, Value, json};

use crate::account::{self, Account};
use crate::bridge::{self, Bridge, BridgeGiven};
use crate::credential::{self, Asked, CredentialRef, Style, credential_from};
use crate::keychain_reads::KeychainReads;
use crate::one_password::OpReads;
use crate::ports::{AccessTokens, AccountChange, AccountEvents, ConfigFile, Variables};
use crate::preferences;
use crate::presets::{Server, Settings};
use crate::sign_in::SignInWith;

const MALFORMED: Fault = Fault::new("MalformedConfig");
const TAG: &str = "accounts";
const NO_CREDENTIAL: Fault = Fault::new("NoCredential");
/// The only password an account has is one `mailmind.config.json` holds itself, which MailMind never uses: nothing
/// was sent to a server, and the password is to be typed in Settings, which keeps it in the Keychain.
pub const PLAINTEXT: Fault = Fault::new("PlaintextSecret");
const KEYCHAIN: Fault = Fault::new("KeychainProblem");
/// A credential kept where the Directory was given no way to read it: a variable, 1Password, or a sign-in's tokens.
const NOT_READ_HERE: Fault = Fault::new("CredentialNotReadHere");

/// What an account logs in with: a password, or a signed-in person's access token (`login_secret`).
#[derive(Debug)]
pub enum LoginSecret {
    Password(Secret),
    Bearer(Secret),
}

/// Where the install's own mail server is, as the install names it (MAILMIND_MAIL_HOST, MAILMIND_MAIL_IMAP_PORT,
/// MAILMIND_MAIL_SMTP_PORT): the host and the ports a provisioned mailbox is reached at, TLS from the first byte at
/// each. Passed in, never assumed here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallMail {
    pub host: String,
    pub imap_port: u16,
    pub smtp_port: u16,
}

/// What provisioning a person's mailbox came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provisioned {
    /// It wasn't there, and is now.
    Added,
    /// It was there, reached otherwise than the install says now (its ports moved, or an entry of the same address
    /// wasn't the install's), and is now as the install says.
    Changed,
    /// It was there as the install says: nothing was written.
    Kept,
}

/// What a Directory that keeps a person to their provisioned mailbox tells a request to add another.
pub const ONLY_PROVISIONED: &str = "this webmail reads only the mailbox you signed in with";
/// What a webmail person's Directory tells a credential of a style it doesn't offer: a 1Password reference, a
/// variable, the Proton Bridge's password or a password to keep.
pub const STYLE_NOT_HERE: &str = "this webmail signs in to your mailbox for you: it takes no other credential";
/// What a webmail person's Directory tells a request to keep or take out the Proton Bridge's password.
pub const NO_BRIDGE: &str = "this webmail reaches no Proton Bridge";
/// What a Directory whose AI keys are the install's tells a request to keep or take out one.
pub const INSTALL_KEYS: &str = "this webmail's AI key is the install's, which its admin keeps";
/// The account types a person may add on their own machine (`validate_new`'s, but the install's): GentleMail on macOS
/// alone.
#[cfg(target_os = "macos")]
const ADDED_TYPES: &[&str] = &["gmail", "imap", "proton", "gentlemail"];
#[cfg(not(target_os = "macos"))]
const ADDED_TYPES: &[&str] = &["gmail", "imap", "proton"];
/// The credential styles a person may choose on their own machine (`credential_from`'s).
const CHOSEN_STYLES: &[&str] = &["keychain", "op", "env", "proton_bridge"];
/// What a webmail person's Directory holds: the install's mailbox, logged in to with their sign-in.
const PROVISIONED_TYPES: &[&str] = &[account::INSTALL_TYPE];
const SESSION_STYLES: &[&str] = &["session"];

/// What a request to remove the install's own mailbox is told.
pub const PROVISIONED_KEPT: &str = "this mailbox is the one you signed in with, and can't be removed here";

/// What a pin check found at an endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    /// The certificate is the one pinned there, or it was pinned now, on first use.
    Kept,
    /// Another certificate is pinned there.
    Other,
    /// No account is saved under that address, as for a draft being tried: nothing is pinned for it.
    NoAccount,
    /// The install's own mailbox, which provisioning wrote: nothing is pinned for it. Its server is the one the install
    /// names (MAILMIND_MAIL_HOST), reached on this machine as the install reaches its sign-in's back channel, in the
    /// clear; and the certificate Stalwart shows there changes at each of its starts (one it makes for itself, with
    /// no certificate of Let's Encrypt's) and at each renewal, so a pin would cut every person off at the next.
    Install,
}

/// What the page names each account by (`Directory::faces`), for every entry with an address, disabled ones too, so
/// mail stored before one was disabled still reads with its name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Faces {
    pub aliases: Vec<(String, Option<String>)>,
    /// Each account's webmail, where "Open original" goes for one whose provider has no link of its own.
    pub webmail: Vec<(String, Option<String>)>,
    /// Each account's signature, the default where it has none of its own.
    pub signatures: Vec<(String, String)>,
    pub signature_default: String,
    /// Each account's place among the palette's colours (`account::colour_places`), every account's, as its alias.
    pub colours: Vec<(String, i64)>,
}

/// `{e["email"]: value}`: a later entry with the same address takes the place of the first.
fn keyed<T>(map: &mut Vec<(String, T)>, email: &str, value: T) {
    match map.iter_mut().find(|(e, _)| e == email) {
        Some(slot) => slot.1 = value,
        None => map.push((email.to_owned(), value)),
    }
}

/// The entry's text under `key`, trimmed: None where it is unset or blank, and malformed where it is set and isn't
/// text.
fn stripped(entry: &Map<String, Value>, key: &str) -> Result<Option<String>, Fault> {
    match entry.get(key) {
        Some(Value::String(s)) => {
            let s = mm_kernel::text::strip(s);
            Ok((!s.is_empty()).then(|| s.to_owned()))
        }
        Some(v) if truthy(v) => Err(MALFORMED),
        _ => Ok(None),
    }
}

#[derive(Debug)]
pub struct Directory {
    file: Arc<dyn ConfigFile>,
    keychain: Arc<dyn Keychain>,
    clock: Arc<dyn Clock>,
    write: Mutex<()>,
    /// What 1Password gave this process, and the way to ask it for more: none until `reading_op` gives it.
    op: Option<Arc<OpReads>>,
    /// What the Keychain gave this process, which a keep or a removal here forgets: none until `reading_keychain`
    /// gives it.
    keychain_reads: Option<Arc<KeychainReads>>,
    /// The process's environment, for a credential that names a variable: none until `reading_variables` gives it.
    variables: Option<Arc<dyn Variables>>,
    /// The Proton Bridge's password, once found, and what the environment says of it: nothing until `reading_bridge`
    /// gives it, when only the Keychain's item is read.
    bridge: Bridge,
    /// The tokens of a session credential, or of an account's own sign-in: none until `reading_tokens` gives them.
    tokens: Option<Arc<dyn AccessTokens>>,
    /// A webmail person's Directory holds their provisioned mailbox alone: no account is added by hand.
    provisioned_only: bool,
    /// A webmail person's AI keys are the install's, read and never kept or taken out here.
    install_keys: bool,
}

impl Directory {
    pub fn new(file: Arc<dyn ConfigFile>, keychain: Arc<dyn Keychain>, clock: Arc<dyn Clock>) -> Directory {
        Directory {
            file,
            keychain,
            clock,
            write: Mutex::new(()),
            op: None,
            keychain_reads: None,
            variables: None,
            bridge: Bridge::default(),
            tokens: None,
            provisioned_only: false,
            install_keys: false,
        }
    }

    /// The Directory, logging a session credential or a signed-in one in with an access token from `tokens`.
    pub fn reading_tokens(self, tokens: Arc<dyn AccessTokens>) -> Directory {
        Directory { tokens: Some(tokens), ..self }
    }

    /// The Directory of a webmail person, who has only the mailbox provisioned for them: adding an account is
    /// refused, as are a credential of any style a person would choose and the Proton Bridge's password.
    #[must_use]
    pub fn provisioned_only(self) -> Directory {
        Directory { provisioned_only: true, ..self }
    }

    /// The Directory of a webmail person, whose AI keys are the install's: keeping or taking out one is refused.
    #[must_use]
    pub fn keys_from_install(self) -> Directory {
        Directory { install_keys: true, ..self }
    }

    /// Whether a person may add an account here.
    pub fn adds_accounts(&self) -> bool {
        !self.provisioned_only
    }

    /// The account types a person meets here: those they may add, or a webmail person's provisioned mailbox's.
    pub fn account_types(&self) -> &'static [&'static str] {
        if self.provisioned_only { PROVISIONED_TYPES } else { ADDED_TYPES }
    }

    /// The credential styles an account logs in with here: those a person may choose, or a webmail person's sign-in.
    pub fn credential_styles(&self) -> &'static [&'static str] {
        if self.provisioned_only { SESSION_STYLES } else { CHOSEN_STYLES }
    }

    /// Whether the Proton Bridge's password may be kept here.
    pub fn keeps_bridge_password(&self) -> bool {
        !self.provisioned_only
    }

    /// Whether a person keeps their own AI providers' keys here.
    pub fn keeps_api_keys(&self) -> bool {
        !self.install_keys
    }

    /// The Directory, reading a 1Password credential through `op`, which the Assistant's key shares.
    pub fn reading_op(self, op: Arc<OpReads>) -> Directory {
        Directory { op: Some(op), ..self }
    }

    /// The Directory, forgetting what `reads` (the Assistant's, for its key) read of an item as it keeps the item
    /// again or takes it out, or a credential that named it is replaced.
    pub fn reading_keychain(self, reads: Arc<KeychainReads>) -> Directory {
        Directory { keychain_reads: Some(reads), ..self }
    }

    /// Forget what was read of the Keychain's `item`.
    fn forget_read(&self, item: &str) {
        if let Some(reads) = &self.keychain_reads {
            reads.forget(item);
        }
    }

    /// The Directory, reading a credential that names a variable from `variables`.
    pub fn reading_variables(self, variables: Arc<dyn Variables>) -> Directory {
        Directory { variables: Some(variables), ..self }
    }

    /// The Directory, finding the Proton Bridge's password where the environment says first (`bridge`).
    pub fn reading_bridge(self, given: BridgeGiven) -> Directory {
        Directory { bridge: Bridge::new(given), ..self }
    }

    /// Forget what was read of `credential`'s 1Password references, or of its Keychain item, once it is replaced or
    /// its account removed.
    fn evict(&self, credential: Option<&Value>) {
        let named = CredentialRef::parse(credential);
        if let (Some(op), Some(refs)) = (&self.op, named.op_refs()) {
            op.evict(refs);
        }
        if let Some(item) = named.item() {
            self.forget_read(item);
        }
    }

    fn entries(raw: &Map<String, Value>) -> Result<&[Value], Fault> {
        match raw.get("accounts") {
            None => Ok(&[]),
            Some(Value::Array(entries)) => Ok(entries),
            Some(_) => Err(MALFORMED),
        }
    }

    /// The accounts the rest of the app may use, disabled ones left out.
    pub fn accounts(&self) -> Result<Vec<Account>, Fault> {
        let raw = self.file.read()?;
        Ok(Directory::entries(&raw)?.iter().filter_map(Account::from_entry).collect())
    }

    /// The address of each account saved, disabled ones too.
    pub fn every(&self) -> Result<Vec<String>, Fault> {
        let raw = self.file.read()?;
        let address = |entry: &Value| entry.get("email").and_then(Value::as_str).map(str::to_owned);
        Ok(Directory::entries(&raw)?.iter().filter_map(address).filter(|email| !email.is_empty()).collect())
    }

    /// The account saved under exactly `email`, or None.
    pub fn get(&self, email: &str) -> Result<Option<Account>, Fault> {
        Ok(self.accounts()?.into_iter().find(|a| a.email == email))
    }

    /// The address the account of `email` is saved under, matched as an edit's is (`account::position`), or None.
    pub fn saved_as(&self, email: &str) -> Result<Option<String>, Fault> {
        let mut raw = self.file.read()?;
        account::find(&mut raw, email).map(|entry| email_of(entry)).transpose()
    }

    /// `GET /api/accounts`: every entry as the API may show it, the default signature, and when this was said.
    pub fn listed(&self) -> Result<Value, Failure> {
        let raw = self.file.read()?;
        let rows = Directory::entries(&raw)?
            .iter()
            .map(account::masked_row)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| MALFORMED)?;
        Ok(json!({
            "ok": true,
            "accounts": rows,
            "signature_default": account::clean_signature(&raw.get("signature_default").cloned()
                .filter(truthy).unwrap_or_else(|| json!(""))),
            "generated": when::iso(self.clock.now()),
        }))
    }

    /// What the page names each account by: its alias, webmail and signature.
    pub fn faces(&self) -> Result<Faces, Fault> {
        let raw = self.file.read()?;
        let mut faces = Faces {
            signature_default: account::clean_signature(
                &raw.get("signature_default").cloned().filter(truthy).unwrap_or_else(|| json!("")),
            ),
            ..Faces::default()
        };
        for entry in Directory::entries(&raw)? {
            let Some(Value::String(email)) = entry.get("email").filter(|e| truthy(e)) else { continue };
            let Value::Object(entry) = entry else { continue };
            keyed(&mut faces.aliases, email, stripped(entry, "alias")?);
            keyed(&mut faces.webmail, email, stripped(entry, "webmail")?);
            let own = account::clean_signature(entry.get("signature").unwrap_or(&Value::Null));
            let signature = if own.is_empty() { faces.signature_default.clone() } else { own };
            keyed(&mut faces.signatures, email, signature);
        }
        faces.colours = account::colour_places(Directory::entries(&raw)?);
        Ok(faces)
    }

    /// How many accounts' entries hold a password themselves (`credential::written_in`), disabled ones too: what a
    /// start warns of. A count alone, so the warning names no account.
    pub fn passwords_in_file(&self) -> Result<usize, Fault> {
        let raw = self.file.read()?;
        Ok(Directory::entries(&raw)?.iter().filter_map(Value::as_object).filter(|e| credential::written_in(e)).count())
    }

    /// The password an account logs in with. A credential that names nothing to read, or a secret that isn't there,
    /// is a fault; a password the file holds itself is never read, and is a fault of its own (`PLAINTEXT`). A
    /// 1Password read is kept for the process, its spaces taken out for an account that asks for that
    /// (`strip_spaces`, a Gmail app password), and so is the Bridge's password (`bridge`).
    pub fn password(&self, account: &Account) -> Result<Secret, Fault> {
        let credential = CredentialRef::parse(Some(&account.credential));
        match credential.style {
            Some(Style::Keychain) => {
                let item = credential.item().filter(|i| !mm_kernel::text::strip(i).is_empty()).ok_or(NO_CREDENTIAL)?;
                self.keychain.find(item).map_err(|_| KEYCHAIN)?.ok_or(NO_CREDENTIAL)
            }
            Some(Style::Op) => match (&self.op, credential.op_refs()) {
                (Some(op), Some(refs)) => op.read(refs, account.strip_spaces),
                _ => Err(NOT_READ_HERE),
            },
            // Unset or empty is no credential.
            Some(Style::Env) => match &self.variables {
                Some(variables) => credential
                    .variable()
                    .and_then(|name| variables.variable(name))
                    .filter(|value| !value.expose().is_empty())
                    .ok_or(NO_CREDENTIAL),
                None => Err(NOT_READ_HERE),
            },
            Some(Style::ProtonBridge) => self.bridge.password(&*self.keychain, self.op.as_deref()),
            // A sign-in has no password: its login is a token (`login_secret`).
            Some(Style::Session | Style::SignedIn) => Err(NOT_READ_HERE),
            _ if account.password_in_file => Err(PLAINTEXT),
            _ => Err(NO_CREDENTIAL),
        }
    }

    /// What an account logs in with: an access token for a session credential or a signed-in one, from
    /// `reading_tokens`' tokens (`NOT_READ_HERE` where none were given), and its password (`password`) for any other.
    pub fn login_secret(&self, account: &Account) -> Result<LoginSecret, Fault> {
        let credential = CredentialRef::parse(Some(&account.credential));
        if !credential.takes_a_token() {
            return self.password(account).map(LoginSecret::Password);
        }
        let tokens = self.tokens.as_ref().ok_or(NOT_READ_HERE)?;
        tokens.access_token(&account.email, credential.signed_in_with()).map(LoginSecret::Bearer)
    }

    /// Read every 1Password credential now (`preload`), so a long-running server needn't ask again: how many read. One
    /// that doesn't is logged, by its class, and the rest go on.
    pub fn preload(&self) -> Result<usize, Fault> {
        let mut read = 0;
        for account in self.accounts()? {
            if CredentialRef::parse(Some(&account.credential)).style != Some(Style::Op) {
                continue;
            }
            match self.password(&account) {
                Ok(_) => read += 1,
                Err(fault) => log::warning(TAG, "a credential's preload failed", &[], Some(fault.class)),
            }
        }
        Ok(read)
    }

    /// The certificate pinned for `email` at `endpoint`, against `seen`: the one pinned before, or `seen`, pinned now
    /// on first use, which writes the file. The install's own mailbox pins nothing (`Pin::Install`).
    pub fn tls_pin(&self, email: &str, endpoint: &str, seen: &str) -> Result<Pin, Fault> {
        let same = |pinned: &Value| if pinned.as_str() == Some(seen) { Pin::Kept } else { Pin::Other };
        let mut raw = self.file.read()?;
        let Some(entry) = account::find(&mut raw, email) else {
            return Ok(Pin::NoAccount);
        };
        if account::provisioned(entry) {
            return Ok(Pin::Install);
        }
        if let Some(pinned) = entry.get("tls_pins").and_then(|pins| pins.get(endpoint)).filter(|p| truthy(p)) {
            return Ok(same(pinned));
        }
        let _writing = self.write.lock().map_err(|_| Fault::new("PoisonedLock"))?;
        let mut raw = self.file.read()?;
        let Some(entry) = account::find(&mut raw, email) else {
            return Ok(Pin::NoAccount);
        };
        if !entry.get("tls_pins").is_some_and(Value::is_object) {
            entry.insert("tls_pins".into(), json!({}));
        }
        let Some(Value::Object(pins)) = entry.get_mut("tls_pins") else {
            return Err(MALFORMED);
        };
        if let Some(pinned) = pins.get(endpoint).filter(|p| truthy(p)) {
            return Ok(same(pinned));
        }
        pins.insert(endpoint.to_owned(), json!(seen));
        self.file.write(&raw)?;
        Ok(Pin::Kept)
    }
}

/// A person's preferences (`Directory.preferences` and its changes): what the Settings page shows and changes.
impl Directory {
    /// Every preference as it stands, and the AI's daily limit. Reading one writes nothing, so a file with no block
    /// keeps none. AI mode is what is in force: the file's, or with none said whether there is a key to ask with.
    pub fn preferences(&self) -> Result<Value, Failure> {
        let raw = self.file.read()?;
        let read = preferences::read(&raw, self.key_in_environment());
        Ok(Directory::preferences_answer(read, &self.file.read()?))
    }

    /// Whether the environment gives Claude's API key, which turns AI mode on when the file doesn't say.
    fn key_in_environment(&self) -> bool {
        let given = self.variables.as_ref().and_then(|v| v.variable(credential::API_KEY_VARIABLE));
        given.is_some_and(|key| !mm_kernel::text::strip(key.expose()).is_empty())
    }

    /// Keep what `asked` changes (named in the order `preferences::changeable` gives), and leave every other key in
    /// the file as it was. A value none can be, refused whole, writes nothing. A change to another AI provider clears
    /// the model and the address it doesn't name; one that leaves a model on this Mac at an address off it is refused.
    /// The answer is each preference as it stands now.
    pub fn set_preferences(&self, asked: &Map<String, Value>) -> Result<Value, Failure> {
        self.change_preferences(|raw| {
            let wanted = preferences::changes(asked).map_err(Failure::Problem)?;
            preferences::on_this_mac(preferences::switching(wanted, raw), raw).map_err(Failure::Problem)
        })
    }

    /// What a browser held under its old keys, once, for what the file doesn't say yet. When there is nothing to
    /// take, nothing is written. The answer is each preference as it stands now.
    pub fn import_preferences(&self, held: &Map<String, Value>) -> Result<Value, Failure> {
        self.change_preferences(|raw| Ok(preferences::importable(held, raw)))
    }

    fn change_preferences(
        &self,
        wanted_of: impl FnOnce(&Map<String, Value>) -> Result<Map<String, Value>, Failure>,
    ) -> Result<Value, Failure> {
        let read = {
            let _writing = self.write.lock().map_err(|_| Fault::new("PoisonedLock"))?;
            let mut raw = self.file.read()?;
            let wanted = wanted_of(&raw)?;
            if !wanted.is_empty() {
                raw.entry("accounts").or_insert_with(|| json!([]));
                preferences::apply(&mut raw, &wanted);
                self.file.write(&raw)?;
            }
            preferences::read(&raw, self.key_in_environment())
        };
        Ok(Directory::preferences_answer(read, &self.file.read()?))
    }

    /// The preferences, with the AI's daily limit as the Assistant reads it from the file as it is now.
    fn preferences_answer(mut read: Map<String, Value>, raw: &Map<String, Value>) -> Value {
        read.insert(preferences::AI_DAILY_LIMIT.to_owned(), preferences::dollars(preferences::daily_limit_usd(raw)));
        json!({"ok": true, "preferences": read})
    }
}

/// What a name the Keychain can't take is told.
const UNNAMEABLE: &str = "A Keychain item MailMind keeps is named in letters, digits and . _ % + @ : = - alone.";
/// What a Keychain that kept what a sign-in left, as its account went, is told.
const SIGN_IN_KEPT: &str = "The Keychain didn't let go of the sign-in. Is the login keychain locked?";
/// What a secret the Keychain can't hold as itself is told.
const UNPRINTABLE: &str = "A secret MailMind keeps in the Keychain is printable ASCII, and not empty: letters, digits, punctuation and spaces.";

/// A password typed for `entry` as it is kept: a Gmail App Password without the spaces Google shows it with
/// (`account::as_kept`). Where a stored credential points stays as it is.
fn typed_for(entry: &Map<String, Value>, asked: Asked) -> Asked {
    match asked {
        Asked::Typed(typed) => Asked::Typed(account::as_kept(typed, account::strip_for(entry))),
        stored => stored,
    }
}

fn writing(lock: &Mutex<()>) -> Result<MutexGuard<'_, ()>, Fault> {
    lock.lock().map_err(|_| Fault::new("PoisonedLock"))
}

/// The address an entry the file holds is saved under.
fn email_of(entry: &Map<String, Value>) -> Result<String, Fault> {
    entry.get("email").and_then(Value::as_str).map(str::to_owned).ok_or(MALFORMED)
}

/// The changes Settings makes to the file: an account added, edited or removed, and its pins forgotten. A typed
/// password goes to the login Keychain, in the account's own item, before the file is written, and the file names the
/// item; a Keychain that won't is `Unreachable`, and the file is left as it was.
impl Directory {
    /// What the file holds of `asked`: a typed secret is kept in the Keychain as `item` first, and the file names the
    /// item, one version past `before`'s.
    fn kept(&self, item: &str, asked: Asked, before: Option<&Value>) -> Result<Value, Failure> {
        let typed = match asked {
            Asked::Stored(credential) => return Ok(credential),
            Asked::Typed(typed) => typed,
        };
        if !keepable_name(item) {
            return Err(Problem::refused(UNNAMEABLE).into());
        }
        if !keepable_secret(typed.expose()) {
            return Err(Problem::refused(UNPRINTABLE).into());
        }
        self.keep(item, &typed).map_err(|_| {
            Problem::new(Kind::Unreachable, "The Keychain didn't keep the password. Is the login keychain locked?")
        })?;
        Ok(credential::keychain_credential(item, before))
    }

    /// Keep `secret` in the Keychain as `item`, forgetting what was read of it before and after (`keep`), so a read
    /// that ran meanwhile isn't kept.
    fn keep(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        self.forget_read(item);
        let put = self.keychain.put(item, secret);
        self.forget_read(item);
        put
    }

    /// Take the Keychain's `item` out, forgetting what was read of it before and after (`discard`): false when it held
    /// none.
    fn discard(&self, item: &str) -> Result<bool, KeychainProblem> {
        self.forget_read(item);
        let deleted = self.keychain.delete(item);
        self.forget_read(item);
        deleted
    }

    /// Take the account's own Keychain item out, if it has one. An address no item could be named for has none.
    fn let_go(&self, email: &str) -> Result<(), Failure> {
        let item = credential::account_item(email);
        if !keepable_name(&item) {
            return Ok(());
        }
        match self.discard(&item) {
            Ok(_) => Ok(()),
            Err(_) => Err(Problem::new(
                Kind::Unreachable,
                "The Keychain didn't let go of the password. Is the login keychain locked?",
            )
            .into()),
        }
    }

    /// Let go of what the account's sign-in with its provider left, where its `credential` is one.
    fn let_go_of_sign_in(&self, email: &str, credential: Option<&Value>) -> Result<(), Failure> {
        match &self.tokens {
            Some(tokens) if CredentialRef::parse(credential).signed_in_with().is_some() => {
                tokens.let_go(email).map_err(|_| Problem::new(Kind::Unreachable, SIGN_IN_KEPT).into())
            }
            _ => Ok(()),
        }
    }

    /// Save `email`'s account as its person signed in to it `with` its provider, at the provider's servers: added where
    /// the file holds none (true), and else logging in by that from now on, what it logged in with before let go. What
    /// the sign-in gave is kept already (`AccessTokens`). Its row, as the API may show it.
    pub fn signed_in(&self, email: &str, with: SignInWith, at: &Settings) -> Result<(Value, bool), Failure> {
        if self.provisioned_only {
            return Err(Problem::refused(ONLY_PROVISIONED).into());
        }
        let _writing = writing(&self.write)?;
        let mut raw = self.file.read()?;
        Directory::entries(&raw)?;
        let added = account::position(&raw, email).is_none();
        if added {
            let entry = Value::Object(Map::from_iter([("email".to_owned(), json!(email))]));
            match raw.entry("accounts").or_insert_with(|| json!([])) {
                Value::Array(entries) => entries.push(entry),
                _ => return Err(MALFORMED.into()),
            }
        }
        let entry = account::find(&mut raw, email).ok_or(MALFORMED)?;
        let old = entry.get("credential").cloned();
        entry.insert("type".into(), json!(at.kind));
        let servers = [("host", "port", "starttls", at.imap), ("smtp_host", "smtp_port", "smtp_starttls", at.smtp)];
        for (host, port, starttls, server) in servers {
            let Some(Server { host: name, port: number, starttls: upgraded }) = server else { continue };
            entry.insert(host.into(), json!(name));
            entry.insert(port.into(), json!(number));
            entry.insert(starttls.into(), json!(upgraded));
        }
        entry.insert("credential".into(), credential::signed_in_credential(with));
        for key in credential::PASSWORD_KEYS.iter().copied().chain(["strip_spaces"]) {
            entry.shift_remove(key);
        }
        account::validate_new(entry)?;
        let row = account::masked_row(&Value::Object(entry.clone())).map_err(|_| MALFORMED)?;
        if credential::names(old.as_ref(), &credential::account_item(email)) {
            self.let_go(email)?;
        }
        self.evict(old.as_ref());
        if added && let Some(Value::Array(entries)) = raw.get_mut("accounts") {
            account::keep_colours(entries);
        }
        self.file.write(&raw)?;
        Ok((row, added))
    }

    /// Add the account `asked` describes (`add_account`): its row as the API may show it. One saved under its
    /// address already, one with no credential, and one `validate_new` refuses are refused, and write nothing.
    pub fn add_account(&self, asked: &Map<String, Value>) -> Result<Value, Failure> {
        if self.provisioned_only {
            return Err(Problem::refused(ONLY_PROVISIONED).into());
        }
        account::refuse_install_type(&Map::new(), asked)?;
        let _writing = writing(&self.write)?;
        let mut raw = self.file.read()?;
        Directory::entries(&raw)?;
        let email = asked.get("email").and_then(Value::as_str).map(mm_kernel::text::strip).unwrap_or_default();
        if account::position(&raw, email).is_some() {
            return Err(Problem::refused(format!("{email} already exists")).into());
        }
        let mut entry = Map::new();
        entry.insert("email".into(), json!(email));
        entry.insert("type".into(), asked.get("type").cloned().unwrap_or_else(|| json!("imap")));
        account::apply_fields(&mut entry, asked)?;
        let credential =
            credential_from(asked.get("credential"))?.ok_or_else(|| Problem::refused("a credential is required"))?;
        account::refuse_bad_endpoints(&entry, &Map::new())?;
        account::validate_new(&entry)?;
        let credential = typed_for(&entry, credential);
        entry.insert("credential".into(), self.kept(&credential::account_item(email), credential, None)?);
        let row = account::masked_row(&Value::Object(entry.clone())).map_err(|_| MALFORMED)?;
        match raw.entry("accounts").or_insert_with(|| json!([])) {
            Value::Array(entries) => {
                entries.push(Value::Object(entry));
                // The first colour no account wears, and each other's kept.
                account::keep_colours(entries);
            }
            _ => return Err(MALFORMED.into()),
        }
        self.file.write(&raw)?;
        Ok(row)
    }

    /// Change what `asked` names of the account saved under `email` (`update_account`): its row, or None when the
    /// file holds no such account. A credential is replaced only when `asked` gives one with a value, and the
    /// account's own Keychain item goes once its credential no longer names it.
    pub fn update_account(&self, email: &str, asked: &Map<String, Value>) -> Result<Option<Value>, Failure> {
        let _writing = writing(&self.write)?;
        let mut raw = self.file.read()?;
        Directory::entries(&raw)?;
        let Some(entry) = account::find(&mut raw, email) else {
            return Ok(None);
        };
        // A provisioned mailbox is reached as the install says, and no other account becomes one.
        account::refuse_provisioned_changes(entry, asked)?;
        account::refuse_signed_in_moves(entry, asked)?;
        account::refuse_install_type(entry, asked)?;
        // A webmail person chooses no credential: their mailbox logs in with their sign-in.
        if self.provisioned_only && asked.get("credential").is_some_and(truthy) {
            return Err(Problem::refused(STYLE_NOT_HERE).into());
        }
        let before = entry.clone();
        let old = before.get("credential");
        account::apply_fields(entry, asked)?;
        let new = match asked.contains_key("credential") {
            true => credential_from(asked.get("credential"))?,
            false => None,
        };
        account::refuse_bad_endpoints(entry, &before)?;
        account::validate_new(entry)?;
        if let Some(new) = new {
            let saved_as = email_of(entry)?;
            let own = credential::account_item(&saved_as);
            entry.insert("credential".into(), self.kept(&own, typed_for(entry, new), old)?);
            // The account has a credential a person chose in Settings: a password written beside it goes from the
            // file, which holds no secret.
            for key in credential::PASSWORD_KEYS {
                entry.shift_remove(key);
            }
            if credential::names(old, &own) && !credential::names(entry.get("credential"), &own) {
                self.let_go(&saved_as)?;
            }
            self.let_go_of_sign_in(&saved_as, old)?;
            self.evict(old);
        }
        let row = account::masked_row(&Value::Object(entry.clone())).map_err(|_| MALFORMED)?;
        self.file.write(&raw)?;
        Ok(Some(row))
    }

    /// Remove the account saved under `email`, and its own Keychain item (`remove_account`): the address it was
    /// saved under, or None when the file holds no such account.
    pub fn remove_account(&self, email: &str) -> Result<Option<String>, Failure> {
        let _writing = writing(&self.write)?;
        let mut raw = self.file.read()?;
        Directory::entries(&raw)?;
        let Some(at) = account::position(&raw, email) else {
            return Ok(None);
        };
        let Some(Value::Array(entries)) = raw.get_mut("accounts") else {
            return Err(MALFORMED.into());
        };
        let saved = entries.get(at).and_then(Value::as_object).ok_or(MALFORMED)?;
        // The install's mailbox is the person's sign-in: it goes with the person, never from Settings.
        if account::provisioned(saved) {
            return Err(Problem::refused(PROVISIONED_KEPT).into());
        }
        let saved_as = email_of(saved)?;
        self.let_go(&saved_as)?;
        let credential = entries.get(at).and_then(|entry| entry.get("credential"));
        self.let_go_of_sign_in(&saved_as, credential)?;
        self.evict(credential);
        // As they are with it, so no other account's colour moves.
        account::keep_colours(entries);
        entries.remove(at);
        self.file.write(&raw)?;
        Ok(Some(saved_as))
    }

    /// Trust the account's servers again: forget each certificate pinned for it, so the next connection pins the one
    /// it meets (`forget_tls_pins`). The address it is saved under, or None when the file holds no such account.
    pub fn forget_tls_pins(&self, email: &str) -> Result<Option<String>, Fault> {
        let _writing = writing(&self.write)?;
        let mut raw = self.file.read()?;
        let Some(entry) = account::find(&mut raw, email) else {
            return Ok(None);
        };
        let saved_as = email_of(entry)?;
        if entry.shift_remove("tls_pins").is_some_and(|pins| !pins.is_null()) {
            self.file.write(&raw)?;
        }
        Ok(Some(saved_as))
    }
}

/// The install's own mailbox for the person who signed in (#99): provisioning, which writes the one entry a webmail
/// person has, and the only writer of a session credential.
impl Directory {
    /// Make sure the file holds `email`'s mailbox at the install's mail server, as `mail` names it: `type: install`,
    /// TLS from the first byte at both ports, the session credential (`{"session": "install"}`) and
    /// `provisioned: true`. Idempotent: an entry already so is kept, and nothing is written or heard. An entry of the
    /// address reached otherwise (the install's ports moved, or one added by hand) is made so, its own Keychain item
    /// and pinned certificates let go, and the Trash one added by hand named. Who hears of accounts (`events`) hears it added or changed, once it is written.
    pub fn provision(
        &self,
        email: &str,
        mail: &InstallMail,
        events: &dyn AccountEvents,
    ) -> Result<Provisioned, Failure> {
        let email = mm_kernel::text::strip(email);
        if !email.contains('@') {
            return Err(Problem::refused("a valid email is required").into());
        }
        let host = mm_kernel::text::strip(&mail.host);
        if host.is_empty() || host.chars().any(|c| !mm_kernel::text::is_printable(c) || mm_kernel::text::is_space(c)) {
            return Err(Problem::refused("host must be a host name").into());
        }
        if mail.imap_port == 0 || mail.smtp_port == 0 {
            return Err(Problem::refused("port must be 1–65535").into());
        }
        let wanted = [
            ("type", json!(account::INSTALL_TYPE)),
            ("host", json!(host)),
            ("port", json!(mail.imap_port)),
            ("starttls", json!(false)),
            ("smtp_host", json!(host)),
            ("smtp_port", json!(mail.smtp_port)),
            ("smtp_starttls", json!(false)),
            ("credential", credential::session_credential()),
            ("provisioned", json!(true)),
        ];
        let (done, saved_as) = {
            let _writing = writing(&self.write)?;
            let mut raw = self.file.read()?;
            Directory::entries(&raw)?;
            match account::find(&mut raw, email) {
                Some(entry) if wanted.iter().all(|(key, value)| entry.get(*key) == Some(value)) => {
                    return Ok(Provisioned::Kept);
                }
                Some(entry) => {
                    let saved_as = email_of(entry)?;
                    let old = entry.get("credential").cloned();
                    // An entry taken over loses the Trash it named at its old server; one provisioning already wrote
                    // keeps the Trash its person named for it.
                    let taken_over = !account::provisioned(entry);
                    for (key, value) in &wanted {
                        entry.insert((*key).to_owned(), value.clone());
                    }
                    let trash = taken_over.then_some("trash");
                    for key in
                        credential::PASSWORD_KEYS.iter().copied().chain(["tls_pins", "strip_spaces"]).chain(trash)
                    {
                        entry.shift_remove(key);
                    }
                    if credential::names(old.as_ref(), &credential::account_item(&saved_as)) {
                        self.let_go(&saved_as)?;
                    }
                    self.evict(old.as_ref());
                    self.file.write(&raw)?;
                    (Provisioned::Changed, saved_as)
                }
                None => {
                    let mut entry = Map::new();
                    entry.insert("email".into(), json!(email));
                    for (key, value) in wanted {
                        entry.insert(key.to_owned(), value);
                    }
                    match raw.entry("accounts").or_insert_with(|| json!([])) {
                        Value::Array(entries) => {
                            entries.push(Value::Object(entry));
                            account::keep_colours(entries);
                        }
                        _ => return Err(MALFORMED.into()),
                    }
                    self.file.write(&raw)?;
                    (Provisioned::Added, email.to_owned())
                }
            }
        };
        events.publish(match done {
            Provisioned::Added => AccountChange::Added(saved_as),
            _ => AccountChange::Changed(saved_as),
        });
        Ok(done)
    }
}

/// What a Keychain that didn't answer whether it holds an item is told.
const UNANSWERED: &str = "The Keychain didn't answer. Is the login keychain locked?";

/// The other secrets a person keeps in the login Keychain from Settings, beside each account's own password: an API
/// key for each AI provider (#49), which the file names as `anthropic_api_key`, `openai_api_key`, `gemini_api_key`,
/// `local_api_key` and `compatible_api_key`, and the Proton Bridge's password, which every `{"proton_bridge": true}`
/// credential logs in with. Each is kept with the Keychain's `put` and taken out with its `delete`, never in the file,
/// and nothing here says what one is: only whether one is set.
impl Directory {
    /// The providers the file names an API key for, wherever it keeps each, in the closed set's order. A key written in
    /// the file itself isn't kept: MailMind never uses one (`credential::key_written_in`).
    pub fn api_keys_kept(&self) -> Result<Vec<AiProvider>, Fault> {
        let raw = self.file.read()?;
        let named = |p: &AiProvider| {
            raw.get(credential::api_key_who(*p))
                .is_some_and(|named| truthy(named) && !credential::key_written_in(named))
        };
        Ok(AiProvider::ALL.into_iter().filter(named).collect())
    }

    /// How many AI providers' keys the file holds itself (`credential::key_written_in`): what a start warns of. A count
    /// alone, so the warning says nothing of a key.
    pub fn api_keys_in_file(&self) -> Result<usize, Fault> {
        let raw = self.file.read()?;
        let written = |p: &AiProvider| raw.get(credential::api_key_who(*p)).is_some_and(credential::key_written_in);
        Ok(AiProvider::ALL.iter().filter(|p| written(p)).count())
    }

    /// Keep `typed` as `provider`'s API key, in its own Keychain item, and name the item in the file, one version past
    /// what it named before, whatever that was (`set_api_key`). Its ends are trimmed, as a paste can bring a line break
    /// with it; one with a space or a line break inside is refused, as is a secret the Keychain can't hold. A Keychain
    /// that won't keep it is `Unreachable`, the file left as it was.
    pub fn set_api_key(&self, provider: AiProvider, typed: Secret) -> Result<(), Failure> {
        if self.install_keys {
            return Err(Problem::refused(INSTALL_KEYS).into());
        }
        let typed = Secret::new(mm_kernel::text::strip(typed.expose()).to_owned());
        if ai_provider::key_spaced(typed.expose()) {
            return Err(Problem::refused(ai_provider::KEY_SPACED).into());
        }
        let (item, who) = (credential::api_key_item(provider), credential::api_key_who(provider));
        let _writing = writing(&self.write)?;
        let mut raw = self.file.read()?;
        let old = raw.get(who).cloned();
        let named = self.kept(item, Asked::Typed(typed), old.as_ref())?;
        raw.entry("accounts").or_insert_with(|| json!([]));
        raw.insert(who.to_owned(), named);
        self.evict(old.as_ref());
        self.file.write(&raw)?;
        Ok(())
    }

    /// Take `provider`'s API key out of its Keychain item, and the file's entry for it with it, whatever that named
    /// (`clear_api_key`): with Claude's, AI is off unless the environment gives a key. A Keychain that won't let go of
    /// the item is `Unreachable`, the file left as it was.
    pub fn clear_api_key(&self, provider: AiProvider) -> Result<(), Failure> {
        if self.install_keys {
            return Err(Problem::refused(INSTALL_KEYS).into());
        }
        let (item, who) = (credential::api_key_item(provider), credential::api_key_who(provider));
        let _writing = writing(&self.write)?;
        let mut raw = self.file.read()?;
        self.discard(item).map_err(|_| {
            Problem::new(Kind::Unreachable, "The Keychain didn't let go of the key. Is the login keychain locked?")
        })?;
        if let Some(old) = raw.shift_remove(who) {
            self.evict(Some(&old));
            self.file.write(&raw)?;
        }
        Ok(())
    }

    /// Whether the Keychain keeps the Bridge's password: the environment or 1Password may give one all the same.
    pub fn bridge_password_set(&self) -> Result<bool, Failure> {
        match self.keychain.find(bridge::ITEM) {
            Ok(kept) => Ok(kept.is_some_and(|secret| !secret.expose().is_empty())),
            Err(_) => Err(Problem::new(Kind::Unreachable, UNANSWERED).into()),
        }
    }

    /// Keep `typed` as the Bridge's password, in its Keychain item, and let go of the one this process found, so the
    /// next login looks again. A secret the Keychain can't hold is refused, and a Keychain that won't keep it is
    /// `Unreachable`.
    pub fn set_bridge_password(&self, typed: Secret) -> Result<(), Failure> {
        if self.provisioned_only {
            return Err(Problem::refused(NO_BRIDGE).into());
        }
        if !keepable_secret(typed.expose()) {
            return Err(Problem::refused(UNPRINTABLE).into());
        }
        self.keep(bridge::ITEM, &typed).map_err(|_| {
            Problem::new(Kind::Unreachable, "The Keychain didn't keep the password. Is the login keychain locked?")
        })?;
        self.bridge.forget();
        Ok(())
    }

    /// Take the Bridge's password out of the Keychain, and let go of the one this process found. A Keychain that
    /// won't is `Unreachable`.
    pub fn clear_bridge_password(&self) -> Result<(), Failure> {
        if self.provisioned_only {
            return Err(Problem::refused(NO_BRIDGE).into());
        }
        self.discard(bridge::ITEM).map_err(|_| {
            Problem::new(Kind::Unreachable, "The Keychain didn't let go of the password. Is the login keychain locked?")
        })?;
        self.bridge.forget();
        Ok(())
    }

    /// The addresses of the accounts that log in with the Bridge's password, disabled ones left out.
    pub fn bridged(&self) -> Result<Vec<String>, Fault> {
        let bridged = self
            .accounts()?
            .into_iter()
            .filter(|account| CredentialRef::parse(Some(&account.credential)).style == Some(Style::ProtonBridge));
        Ok(bridged.map(|account| account.email).collect())
    }
}

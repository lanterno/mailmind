//! Where an account's secret is, as `mailmind.config.json` names it:
//!
//! ```text
//! { "keychain": "account:you@example.com", "version": 2 }   a generic password in the login Keychain
//! { "op": "op://Vault/Item/Field" }                          the 1Password CLI, or a list of references tried in order
//! { "env": "ENV_VAR_NAME" }                                  an environment variable
//! { "proton_bridge": true }                                  the Proton Mail Bridge password
//! { "signed_in": "microsoft" }                               a sign-in with the account's provider, in the browser
//! { "session": "install" }                                   the person's sign-in: a token for the install's mailbox
//! ```
//!
//! A session credential is written only by provisioning (`Directory::provision`), never from a request
//! (`credential_from` refuses it): the token it logs in with is the sign-in's, read through `AccessTokens`.
//!
//! A signed-in credential is written only once a sign-in has worked (`Directory::signed_in`), and so never from a
//! request either: its token is `AccessTokens`' too, which keeps what renews it in the Keychain.
//!
//! An entry naming two gets the first of keychain, env, proton_bridge, op, signed_in, session; one naming plain, or a
//! bare string, reads as the style "plain" only so it can be refused. No credential may name the item the database's key
//! is kept in.
//!
//! The file never holds a secret itself. A password a person wrote there, as a plain credential or under a key of
//! the entry's own (`PASSWORD_KEYS`), is never used: the account says so (`only_in_file`), and Settings keeps one
//! typed there in the Keychain.

use mm_kernel::ai_provider::AiProvider;
use mm_kernel::errors::Problem;
use mm_kernel::parsed::truthy;
use mm_kernel::seams::Secret;
use mm_kernel::{parsed, text};
use serde_json::{Map, Value, json};

use crate::sign_in::SignInWith;

/// The Keychain item the database's key is kept in, which no credential may name.
pub const DATABASE_KEY_ITEM: &str = "database-key";
/// The Keychain item MailMind keeps the Claude API key in.
pub const API_KEY_ITEM: &str = "anthropic-api-key";
/// The file's key for where the Claude API key is.
pub const API_KEY_WHO: &str = "anthropic_api_key";
/// The environment variable a Claude API key may come from when the file names none.
pub const API_KEY_VARIABLE: &str = "ANTHROPIC_API_KEY";

/// The Keychain item MailMind keeps an AI provider's API key in (#49): `<provider>-api-key`.
pub fn api_key_item(provider: AiProvider) -> &'static str {
    match provider {
        AiProvider::Anthropic => API_KEY_ITEM,
        AiProvider::OpenAi => "openai-api-key",
        AiProvider::Gemini => "gemini-api-key",
        AiProvider::Local => "local-api-key",
        AiProvider::Compatible => "compatible-api-key",
    }
}

/// The file's top-level key for where an AI provider's API key is: `<provider>_api_key`.
pub fn api_key_who(provider: AiProvider) -> &'static str {
    match provider {
        AiProvider::Anthropic => API_KEY_WHO,
        AiProvider::OpenAi => "openai_api_key",
        AiProvider::Gemini => "gemini_api_key",
        AiProvider::Local => "local_api_key",
        AiProvider::Compatible => "compatible_api_key",
    }
}

/// Whether the file's entry for an API key (`api_key_who`) is a key written there itself, as a bare string or a plain
/// credential: MailMind never uses one, as it never uses a password written there.
pub fn key_written_in(named: &Value) -> bool {
    CredentialRef::parse(Some(named)).holds_secret()
}

/// The Keychain item MailMind keeps `email`'s password in.
pub fn account_item(email: &str) -> String {
    format!("account:{email}")
}

/// What a session credential names: the install's sign-in (`{"session": "install"}`).
pub const SESSION: &str = "install";

/// What a request that asks for a session credential is told.
pub const SESSION_REFUSED: &str = "a sign-in credential is the install's own, set when you sign in";

/// What a request that asks for a signed-in credential is told.
pub const SIGNED_IN_REFUSED: &str = "this account signs in with its provider, in the browser";

/// The credential of an account its person signed in to with its provider.
pub fn signed_in_credential(with: SignInWith) -> Value {
    json!({"signed_in": with.id()})
}

/// The credential a provisioned mailbox logs in with: the person's sign-in.
pub fn session_credential() -> Value {
    json!({"session": SESSION})
}

/// The keys of an account's entry a person may write its password under by hand. MailMind reads none of them.
pub const PASSWORD_KEYS: [&str; 3] = ["password", "pass", "app_password"];

/// Whether `entry` holds a password under a key of its own (`PASSWORD_KEYS`).
fn beside_the_credential(entry: &Map<String, Value>) -> bool {
    PASSWORD_KEYS.iter().any(|key| entry.get(*key).is_some_and(truthy))
}

/// Whether the file holds a password in `entry` itself, as its credential or beside it: a secret in a file, which a
/// start warns of, whether or not the account has a credential it logs in with.
pub fn written_in(entry: &Map<String, Value>) -> bool {
    CredentialRef::parse(entry.get("credential")).holds_secret() || beside_the_credential(entry)
}

/// Whether the only password `entry` has is one the file holds itself, which MailMind never uses: its credential is
/// one, or names nothing to read while a key of the entry's own holds one. Such an account has no password to log in
/// with, and says why.
pub fn only_in_file(entry: &Map<String, Value>) -> bool {
    let named = CredentialRef::parse(entry.get("credential"));
    match named.style {
        Some(Style::Plain) => named.holds_secret() || beside_the_credential(entry),
        None | Some(Style::Unknown) => beside_the_credential(entry),
        Some(_) => false,
    }
}

/// An entry's credential as the API may show it (`CredentialRef::masked`): one whose only password is written in the
/// file shows as the style "plain", not set, since MailMind has none it will use, and `in_file`, so a client says why
/// as a test of its login does (`login_words::PASSWORD_IN_FILE`), not that none is set.
pub fn masked_of(entry: &Map<String, Value>) -> Value {
    if only_in_file(entry) {
        return json!({"style": "plain", "set": false, "in_file": true});
    }
    CredentialRef::parse(entry.get("credential")).masked()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    Keychain,
    Op,
    Env,
    ProtonBridge,
    /// A sign-in with the account's provider: a bearer token, never a password.
    SignedIn,
    /// The person's sign-in to the install: a bearer token, never a password.
    Session,
    Unknown,
}

impl Style {
    pub fn name(self) -> &'static str {
        match self {
            Style::Plain => "plain",
            Style::Keychain => "keychain",
            Style::Op => "op",
            Style::Env => "env",
            Style::ProtonBridge => "proton_bridge",
            Style::SignedIn => "signed_in",
            Style::Session => "session",
            Style::Unknown => "unknown",
        }
    }
}

/// Where an account's secret is. `style` is None when there is no credential at all. `named` is what the style's key
/// holds: the Keychain item's name, the op reference or references, the variable's name, or for plain the password
/// itself, so `Debug` never shows it.
#[derive(Clone, PartialEq)]
pub struct CredentialRef {
    pub style: Option<Style>,
    named: Value,
    /// A Keychain credential's: how many secrets MailMind has kept under its item, so a new one reads as new.
    version: Value,
}

impl std::fmt::Debug for CredentialRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialRef").field("style", &self.style).finish_non_exhaustive()
    }
}

impl CredentialRef {
    pub fn parse(credential: Option<&Value>) -> CredentialRef {
        let of =
            |style, named: &Value| CredentialRef { style: Some(style), named: named.clone(), version: Value::Null };
        let cred = match credential {
            Some(Value::String(s)) => return of(Style::Plain, &Value::String(s.clone())),
            Some(Value::Object(cred)) if !cred.is_empty() => cred,
            _ => return CredentialRef { style: None, named: Value::Null, version: Value::Null },
        };
        if let Some(plain) = cred.get("plain") {
            return of(Style::Plain, plain);
        }
        if let Some(item) = cred.get("keychain") {
            if item == DATABASE_KEY_ITEM {
                return of(Style::Unknown, &Value::Null);
            }
            let version = cred.get("version").cloned().unwrap_or(Value::Null);
            return CredentialRef { version, ..of(Style::Keychain, item) };
        }
        if let Some(var) = cred.get("env") {
            return of(Style::Env, var);
        }
        if cred.get("proton_bridge").is_some_and(truthy) {
            return of(Style::ProtonBridge, &Value::Bool(true));
        }
        if let Some(refs) = cred.get("op") {
            return of(Style::Op, refs);
        }
        if let Some(with) = cred.get("signed_in").and_then(Value::as_str).and_then(SignInWith::from_id) {
            return of(Style::SignedIn, &json!(with.id()));
        }
        if cred.get("session").and_then(Value::as_str) == Some(SESSION) {
            return of(Style::Session, &Value::String(SESSION.to_owned()));
        }
        of(Style::Unknown, &Value::Null)
    }

    /// The Keychain item a keychain credential names.
    pub fn item(&self) -> Option<&str> {
        match self.style {
            Some(Style::Keychain) => self.named.as_str(),
            _ => None,
        }
    }

    /// The provider a signed-in credential names.
    pub fn signed_in_with(&self) -> Option<SignInWith> {
        match self.style {
            Some(Style::SignedIn) => self.named.as_str().and_then(SignInWith::from_id),
            _ => None,
        }
    }

    /// Whether it logs in with a token and not a password: one refused is cured by a fresh one, or by signing in again.
    pub fn takes_a_token(&self) -> bool {
        matches!(self.style, Some(Style::SignedIn | Style::Session))
    }

    /// The variable an env credential names.
    pub fn variable(&self) -> Option<&str> {
        match self.style {
            Some(Style::Env) => self.named.as_str(),
            _ => None,
        }
    }

    /// What an op credential names: a 1Password reference, or a list of them (`one_password::references`).
    pub fn op_refs(&self) -> Option<&Value> {
        match self.style {
            Some(Style::Op) => Some(&self.named),
            _ => None,
        }
    }

    /// A Keychain credential's version, as the file wrote it.
    pub fn version(&self) -> &Value {
        &self.version
    }

    /// Whether this is a secret the file holds itself: `{"plain": ...}` or a bare string, and not an empty one.
    pub fn holds_secret(&self) -> bool {
        self.style == Some(Style::Plain) && truthy(&self.named)
    }

    /// The credential as the API may show it: its style and whether it is set, and only ever a pointer. Never a value,
    /// a length, a prefix or a hash.
    pub fn masked(&self) -> Value {
        match self.style {
            Some(Style::Keychain) => {
                let item = self.named.as_str();
                json!({"style": "keychain", "set": item.is_some_and(|i| !mm_kernel::text::strip(i).is_empty()),
                       "item": item.unwrap_or("")})
            }
            Some(Style::Op) => json!({"style": "op", "set": truthy(&self.named), "ref": self.named}),
            Some(Style::Env) => json!({"style": "env", "set": truthy(&self.named), "var": self.named}),
            Some(Style::Unknown) => json!({"style": "unknown", "set": false}),
            Some(Style::SignedIn) => json!({"style": "signed_in", "set": true, "with": self.named}),
            // The sign-in holds the token: the file names only that it is the install's.
            Some(Style::Session) => json!({"style": "session", "set": true}),
            // A secret the file holds itself is never used, so none is set.
            Some(Style::Plain) => json!({"style": "plain", "set": false}),
            Some(style) => json!({"style": style.name(), "set": truthy(&self.named)}),
            None => json!({"style": null, "set": false}),
        }
    }
}

/// What a request asks the file to hold of an account's credential (`credential_from`).
#[derive(Debug)]
pub enum Asked {
    /// A password typed into Settings, for the Keychain: the file never holds it.
    Typed(Secret),
    /// Where a secret is, as the file holds it: a 1Password reference, a variable or the Bridge password.
    Stored(Value),
}

/// Text that isn't blank.
fn text_given(held: &Value) -> bool {
    held.as_str().is_some_and(|t| !text::strip(t).is_empty())
}

/// The names `credential_from` reads of a request's credential. Any other says nothing: an object of others alone is no
/// credential.
pub const GIVEN: [&str; 4] = ["style", "value", "ref", "var"];

/// What a request's `{style, value|ref|var}` asks for (`credential_from`): None keeps the credential there is,
/// for one with no style it reads. One it can't take is refused in a sentence that holds nothing typed.
pub fn credential_from(asked: Option<&Value>) -> Result<Option<Asked>, Problem> {
    let Some(asked) = asked.filter(|a| truthy(a)) else { return Ok(None) };
    let Value::Object(asked) = asked else {
        return Err(Problem::refused("a credential names its style"));
    };
    match asked.get("style").and_then(Value::as_str) {
        Some("keychain") => match asked.get("value") {
            Some(Value::String(typed)) if !typed.is_empty() => Ok(Some(Asked::Typed(Secret::new(typed.clone())))),
            _ => Err(Problem::refused("password required")),
        },
        Some("op") => {
            let given = asked.get("ref").cloned().unwrap_or(Value::Null);
            let listed = given.as_array().is_some_and(|refs| !refs.is_empty() && refs.iter().all(text_given));
            if !(text_given(&given) || listed) {
                return Err(Problem::refused("1Password reference required"));
            }
            Ok(Some(Asked::Stored(json!({"op": given}))))
        }
        Some("env") => match asked.get("var") {
            Some(var @ Value::String(name)) if text_given(var) => {
                Ok(Some(Asked::Stored(json!({"env": text::strip(name)}))))
            }
            _ => Err(Problem::refused("environment variable name required")),
        },
        Some("proton_bridge") => Ok(Some(Asked::Stored(json!({"proton_bridge": true})))),
        Some("signed_in") => Err(Problem::refused(SIGNED_IN_REFUSED)),
        // Only provisioning writes one, for the mailbox a person signed in to.
        Some("session") => Err(Problem::refused(SESSION_REFUSED)),
        _ => Ok(None),
    }
}

/// The credential naming `item` once a secret is kept there (`keychain_credential`). Its version is one past
/// `before`'s when that named the same item, so the file says the secret changed.
pub fn keychain_credential(item: &str, before: Option<&Value>) -> Value {
    let was = CredentialRef::parse(before);
    let kept = match was.item() {
        Some(named) if named == item => parsed::as_int(was.version()),
        _ => None,
    };
    json!({"keychain": item, "version": kept.unwrap_or(0).max(0) + 1})
}

/// Whether `credential` names the Keychain item `item`.
pub fn names(credential: Option<&Value>, item: &str) -> bool {
    CredentialRef::parse(credential).item() == Some(item)
}

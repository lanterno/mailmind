//! The network: OAuth 2.0 as MailMind signs in by it, on mm-net.
//!
//! What every sign-in shares is here: the PKCE verifier and the random values one is made of, and the exchange with a
//! token endpoint, which gives tokens for a code or for a refresh token. `mm-stalwart` signs a webmail person in by it.
//! `installed` is the sign-in of an app on a person's own computer, in their browser, whose answer comes back to a port
//! on this machine.
//!
//! Each exchange is a connection of its own with a short time limit (`TIMEOUT`), and its host is asked of `Outside`
//! first. A secret (a client's, a verifier, a token) never prints and is wiped when dropped; an error names only its
//! class and a fixed reason, never what was sent or answered.

pub mod installed;

use std::fmt;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use mm_kernel::seams::{Outside, Secret};
use mm_net::http::{self, Endpoint, Response};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::Value;
use zeroize::Zeroizing;

/// The longest one exchange with a provider may take, connecting to reading the whole answer.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// Why a provider gave nothing usable, by its class, with a fixed reason that never holds what was sent or answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OAuthError {
    /// The code or refresh token is no longer good: used, expired, revoked, its account gone, or the provider wants the
    /// person in front of it again. Only signing in again helps.
    InvalidGrant,
    /// The provider doesn't know this client or its secret (`invalid_client`, or a 401 from the token endpoint).
    InvalidClient,
    /// The provider wasn't reached, or answered with a server error: asking again later may help.
    Unreachable(&'static str),
    /// What was configured, asked or answered can't be used: asking again won't help.
    Refused(&'static str),
}

impl fmt::Display for OAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OAuthError::InvalidGrant => f.write_str("the sign-in provider refused the grant (invalid_grant)"),
            OAuthError::InvalidClient => f.write_str("the sign-in provider refused this client (invalid_client)"),
            OAuthError::Unreachable(why) => write!(f, "the sign-in provider wasn't reached ({why})"),
            OAuthError::Refused(why) => write!(f, "the sign-in was refused ({why})"),
        }
    }
}

impl std::error::Error for OAuthError {}

/// A PKCE verifier (RFC 7636), kept for the code's exchange; its challenge goes in the authorization URL.
pub struct Pkce {
    verifier: Zeroizing<String>,
}

impl Pkce {
    /// A fresh verifier: 32 random bytes, base64url.
    pub fn generate() -> Result<Pkce, OAuthError> {
        Ok(Pkce { verifier: Zeroizing::new(random_value()?) })
    }

    /// A verifier already made, as a sign-in under way kept it.
    pub fn from_verifier(verifier: Secret) -> Pkce {
        Pkce { verifier: Zeroizing::new(verifier.expose().to_owned()) }
    }

    /// The verifier, for the one place it goes.
    pub fn verifier(&self) -> &str {
        &self.verifier
    }

    /// Its S256 challenge: base64url of the verifier's SHA-256.
    pub fn challenge(&self) -> String {
        URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, self.verifier.as_bytes()))
    }
}

impl fmt::Debug for Pkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pkce(..)")
    }
}

/// 32 random bytes from the operating system, base64url: a state, a nonce, a verifier.
pub fn random_value() -> Result<String, OAuthError> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    SystemRandom::new().fill(bytes.as_mut()).map_err(|_| OAuthError::Unreachable("NoRandom"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes.as_ref()))
}

/// What a token endpoint answered. Each token is a `Secret`.
#[derive(Debug)]
pub struct Tokens {
    pub access: Secret,
    /// A refresh token, which a provider may give anew at each refresh.
    pub refresh: Option<Secret>,
    /// An ID token, still to be verified. A refresh may answer none.
    pub id_token: Option<Secret>,
    /// Seconds the access token lasts, as the provider said.
    pub expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    token_type: Option<String>,
    refresh_token: Option<String>,
    id_token: Option<String>,
    expires_in: Option<u64>,
}

/// The tokens `endpoint` gives for the grant `pairs` say, the client's own fields among them.
pub fn tokens(outside: &dyn Outside, endpoint: &Endpoint, pairs: &[(&str, &str)]) -> Result<Tokens, OAuthError> {
    let mut body = Zeroizing::new(String::new());
    form(&mut body, pairs);
    let headers = [("Content-Type", "application/x-www-form-urlencoded"), ("Accept", "application/json")];
    let request =
        Zeroizing::new(http::request("POST", path(endpoint), &endpoint.host_header(), &headers, Some(body.as_bytes())));
    let response = send(outside, endpoint, &request)?;
    let status = response.status;
    let answer = Zeroizing::new(response.body);
    if status != 200 {
        return Err(refusal(status, &answer));
    }
    let parsed: TokenAnswer = serde_json::from_slice(&answer).map_err(|_| OAuthError::Refused("token_answer"))?;
    if parsed.token_type.as_deref().is_some_and(|t| !t.eq_ignore_ascii_case("bearer")) {
        return Err(OAuthError::Refused("token_type"));
    }
    Ok(Tokens {
        access: Secret::new(parsed.access_token),
        refresh: parsed.refresh_token.map(Secret::new),
        id_token: parsed.id_token.map(Secret::new),
        expires_in: parsed.expires_in,
    })
}

/// A token endpoint's refusal, by its `error` and its status. The three after `invalid_grant` are OpenID Connect's,
/// which Microsoft answers a refresh with where the person has to sign in or agree again.
fn refusal(status: u16, body: &[u8]) -> OAuthError {
    let error = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned));
    match (status, error.as_deref()) {
        (_, Some("invalid_grant" | "interaction_required" | "login_required" | "consent_required")) => {
            OAuthError::InvalidGrant
        }
        (_, Some("invalid_client")) | (401, _) => OAuthError::InvalidClient,
        (500.., _) => OAuthError::Unreachable("ServerError"),
        _ => OAuthError::Refused("token_status"),
    }
}

/// The path a request names on `endpoint`.
pub fn path(endpoint: &Endpoint) -> &str {
    if endpoint.base.is_empty() { "/" } else { &endpoint.base }
}

/// One exchange with a provider, its host asked of `Outside` first.
pub fn send(outside: &dyn Outside, endpoint: &Endpoint, request: &[u8]) -> Result<Response, OAuthError> {
    outside.reach(&endpoint.host).map_err(|_| OAuthError::Unreachable("Refused"))?;
    endpoint.send(request, TIMEOUT).map_err(|lost| OAuthError::Unreachable(lost.0))
}

/// `pairs` appended to `out`, form-encoded, each after a `&` unless `out` is empty or ends in `?`.
pub fn form(out: &mut String, pairs: &[(&str, &str)]) {
    for (name, value) in pairs {
        if !(out.is_empty() || out.ends_with('?') || out.ends_with('&')) {
            out.push('&');
        }
        encode(out, name);
        out.push('=');
        encode(out, value);
    }
}

/// `text` percent-encoded, all but RFC 3986's unreserved characters.
fn encode(out: &mut String, text: &str) {
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
}

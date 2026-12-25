//! Signing a person in through Stalwart's OpenID provider: the authorization-code flow with PKCE, the tokens it
//! answers, whether a person's account is still there, and the ID token's checks.
//!
//! Two names reach the same provider. The **issuer** is its public origin, the one a browser goes to and the one its ID
//! tokens name (`MAILMIND_SIGN_IN_ISSUER`); **via** is the back channel the server itself reaches it on, a loopback
//! listener nothing public reaches (`MAILMIND_SIGN_IN_VIA`). Discovery is fetched through `via`, and the issuer it
//! names must be the issuer configured. The endpoints a browser is sent to (the authorization endpoint, the end of a
//! session) are taken from discovery as they are, on the issuer's public origin; the ones the server calls (the token
//! endpoint, userinfo, the JWKS) are moved onto `via`'s origin, their paths kept. Every endpoint discovery names must be
//! on the issuer's origin, or discovery is refused.
//!
//! The client authenticates with its secret in the body (`client_secret_post`). Plain HTTP goes only to a loopback
//! host, so the secret and a person's tokens never cross a network in the clear. Each exchange is `mm-oauth`'s.
//!
//! An ID token is checked as ES256 whatever its header says: a header naming any other algorithm (`none`, `HS256`) is
//! refused, and the signature is verified only with a P-256 key from the JWKS, the one its `kid` names (a token with no
//! `kid` only when the JWKS holds exactly one such key). Then its issuer, audience, `azp` when present, nonce, and its
//! times, with `SKEW` either way.
//!
//! A secret (the client's, a verifier, a token) never prints and is wiped when dropped; an error names only its class
//! and a fixed reason, never what was sent or answered.

use std::fmt;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use mm_kernel::seams::{Outside, Secret};
use mm_net::http::{self, Endpoint};
use mm_oauth::{OAuthError, Pkce, Tokens, form, path, send, tokens};
use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use serde::Deserialize;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

/// The scopes every sign-in asks for: who the person is, a refresh token, and their mail (IMAP and SMTP by OAuth).
pub const SCOPES: &str = "openid offline_access urn:ietf:params:oauth:scope:mail";
/// How far a token's times may be from this server's clock, in seconds, either way.
pub const SKEW: u64 = 60;
/// The one algorithm an ID token may be signed with.
pub const ALGORITHM: &str = "ES256";
/// Where discovery is, under the issuer's path.
const DISCOVERY: &str = "/.well-known/openid-configuration";

/// Where the provider is: the issuer's public origin, and the back channel this server reaches it on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issuer {
    issuer: String,
    public: Endpoint,
    via: Endpoint,
}

impl Issuer {
    /// The issuer as its ID tokens name it, and the back channel. The issuer is `https://`, or `http://` on a loopback
    /// host; so is `via`, which carries the client's secret and a person's tokens.
    pub fn new(issuer: &str, via: &str) -> Result<Issuer, OAuthError> {
        let public = Endpoint::parse(issuer).ok_or(OAuthError::Refused("issuer_url"))?;
        if !public.tls && !public.loopback() {
            return Err(OAuthError::Refused("issuer_plain_off_machine"));
        }
        let via = Endpoint::parse(via).ok_or(OAuthError::Refused("via_url"))?;
        if !via.tls && !via.loopback() {
            return Err(OAuthError::Refused("via_plain_off_machine"));
        }
        Ok(Issuer { issuer: issuer.trim().to_owned(), public, via })
    }

    /// The issuer, as configured.
    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// `url`, which must be on the issuer's public origin, moved onto the back channel: `via`'s scheme, host and port,
    /// `via`'s path and then `url`'s. None for a URL on any other origin. The token endpoint, userinfo, the JWKS and
    /// JMAP are reached this way.
    pub fn back(&self, url: &str) -> Option<Endpoint> {
        let endpoint = Endpoint::parse(url)?;
        if !same_origin(&endpoint, &self.public) {
            return None;
        }
        Some(self.on_via(&endpoint.base))
    }

    fn on_via(&self, path: &str) -> Endpoint {
        Endpoint { base: format!("{}{}", self.via.base, path), ..self.via.clone() }
    }

    /// Whether `url` is on the issuer's public origin.
    fn public_origin(&self, url: &str) -> bool {
        Endpoint::parse(url).is_some_and(|endpoint| same_origin(&endpoint, &self.public))
    }
}

fn same_origin(a: &Endpoint, b: &Endpoint) -> bool {
    a.tls == b.tls && a.port == b.port && a.host.eq_ignore_ascii_case(&b.host)
}

/// This server as the provider knows it: its client id and secret, and where the provider sends a browser back to.
#[derive(Debug)]
pub struct Client {
    pub id: String,
    pub secret: Secret,
    pub redirect: String,
}

/// Whether a person's account is still there, as userinfo answers with their access token.
#[derive(Clone, PartialEq, Eq)]
pub enum Liveness {
    /// It is, and this is who it names.
    Alive { sub: String, email: String },
    /// The provider refuses the person (403): their account is disabled.
    Refused,
    /// The token no longer names a live account (401, 404).
    Gone,
}

impl fmt::Debug for Liveness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Liveness::Alive { .. } => "Alive { .. }",
            Liveness::Refused => "Refused",
            Liveness::Gone => "Gone",
        })
    }
}

/// What a verified ID token says of the person.
#[derive(Clone, PartialEq, Eq)]
pub struct IdClaims {
    pub sub: String,
    pub email: String,
    pub email_verified: bool,
}

impl fmt::Debug for IdClaims {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IdClaims { .. }")
    }
}

/// The provider's signing keys that an ID token may be checked with: its EC P-256 keys for signatures, each with its
/// `kid` if it has one. Any other key in the set is left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Jwks {
    keys: Vec<Key>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    kid: Option<String>,
    /// The uncompressed point: 0x04, x, y.
    point: Vec<u8>,
}

impl Jwks {
    /// A JWKS document (RFC 7517) read.
    pub fn parse(bytes: &[u8]) -> Result<Jwks, OAuthError> {
        let document: Value = serde_json::from_slice(bytes).map_err(|_| OAuthError::Refused("jwks_answer"))?;
        let listed = document.get("keys").and_then(Value::as_array).ok_or(OAuthError::Refused("jwks_answer"))?;
        let keys = listed.iter().filter_map(|key| key.as_object()).filter_map(p256_key).collect();
        Ok(Jwks { keys })
    }

    /// How many keys an ID token may be checked with.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

fn p256_key(key: &Map<String, Value>) -> Option<Key> {
    let text = |name: &str| key.get(name).and_then(Value::as_str);
    if text("kty") != Some("EC") || text("crv") != Some("P-256") {
        return None;
    }
    if text("use").is_some_and(|u| u != "sig") || text("alg").is_some_and(|a| a != ALGORITHM) {
        return None;
    }
    let x = URL_SAFE_NO_PAD.decode(text("x")?).ok()?;
    let y = URL_SAFE_NO_PAD.decode(text("y")?).ok()?;
    if x.len() != 32 || y.len() != 32 {
        return None;
    }
    let mut point = Vec::with_capacity(65);
    point.push(0x04);
    point.extend_from_slice(&x);
    point.extend_from_slice(&y);
    let kid = match key.get("kid") {
        None => None,
        Some(Value::String(kid)) => Some(kid.clone()),
        Some(_) => return None,
    };
    Some(Key { kid, point })
}

/// Discovery's document, as much of it as is used.
#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    userinfo_endpoint: String,
    jwks_uri: String,
    end_session_endpoint: Option<String>,
    id_token_signing_alg_values_supported: Option<Vec<String>>,
    code_challenge_methods_supported: Option<Vec<String>>,
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
}

/// The provider, as its discovery described it.
pub struct Provider {
    issuer: Issuer,
    authorization: String,
    end_session: Option<String>,
    token: Endpoint,
    userinfo: Endpoint,
    jwks: Endpoint,
    outside: Arc<dyn Outside>,
}

impl fmt::Debug for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Provider")
            .field("issuer", &self.issuer)
            .field("authorization", &self.authorization)
            .field("end_session", &self.end_session)
            .field("token", &self.token)
            .field("userinfo", &self.userinfo)
            .field("jwks", &self.jwks)
            .finish_non_exhaustive()
    }
}

impl Provider {
    /// Discovery, fetched through the back channel. Its issuer must be the one configured, every endpoint it names
    /// on the issuer's origin, and what it says it supports must include ES256, S256 and `client_secret_post`.
    pub fn discover(issuer: Issuer, outside: Arc<dyn Outside>) -> Result<Provider, OAuthError> {
        let at = issuer.on_via(&format!("{}{DISCOVERY}", issuer.public.base));
        let request = http::request("GET", path(&at), &at.host_header(), &[("Accept", "application/json")], None);
        let response = send(outside.as_ref(), &at, &request)?;
        match response.status {
            200 => {}
            500.. => return Err(OAuthError::Unreachable("ServerError")),
            _ => return Err(OAuthError::Refused("discovery_status")),
        }
        let found: Discovery =
            serde_json::from_slice(&response.body).map_err(|_| OAuthError::Refused("discovery_answer"))?;
        if found.issuer != issuer.issuer {
            return Err(OAuthError::Refused("discovery_issuer"));
        }
        let supports =
            |listed: &Option<Vec<String>>, wanted: &str| listed.as_ref().is_none_or(|l| l.iter().any(|v| v == wanted));
        if !supports(&found.id_token_signing_alg_values_supported, ALGORITHM) {
            return Err(OAuthError::Refused("discovery_algorithm"));
        }
        if !supports(&found.code_challenge_methods_supported, "S256") {
            return Err(OAuthError::Refused("discovery_pkce"));
        }
        if !supports(&found.token_endpoint_auth_methods_supported, "client_secret_post") {
            return Err(OAuthError::Refused("discovery_client_auth"));
        }
        let browser = |url: String| {
            if browser_url(&issuer, &url) { Ok(url) } else { Err(OAuthError::Refused("discovery_endpoint")) }
        };
        let authorization = browser(found.authorization_endpoint)?;
        let end_session = found.end_session_endpoint.map(browser).transpose()?;
        let back = |url: &str| issuer.back(url).ok_or(OAuthError::Refused("discovery_endpoint"));
        let token = back(&found.token_endpoint)?;
        let userinfo = back(&found.userinfo_endpoint)?;
        let jwks = back(&found.jwks_uri)?;
        Ok(Provider { issuer, authorization, end_session, token, userinfo, jwks, outside })
    }

    pub fn issuer(&self) -> &Issuer {
        &self.issuer
    }

    /// Where a browser signs in, on the issuer's public origin.
    pub fn authorization_endpoint(&self) -> &str {
        &self.authorization
    }

    /// Where a browser ends its session with the provider, on the issuer's public origin, if discovery named one.
    pub fn end_session_endpoint(&self) -> Option<&str> {
        self.end_session.as_deref()
    }

    /// The token endpoint, on the back channel.
    pub fn token_endpoint(&self) -> &Endpoint {
        &self.token
    }

    /// Userinfo, on the back channel.
    pub fn userinfo_endpoint(&self) -> &Endpoint {
        &self.userinfo
    }

    /// The JWKS, on the back channel.
    pub fn jwks_endpoint(&self) -> &Endpoint {
        &self.jwks
    }

    /// Where to send a browser to sign in: the authorization endpoint, asking for a code for `SCOPES`, with `state`,
    /// `nonce` and `pkce`'s S256 challenge.
    pub fn authorize_url(&self, client: &Client, state: &str, nonce: &str, pkce: &Pkce) -> String {
        let mut url = self.authorization.clone();
        url.push(if url.contains('?') { '&' } else { '?' });
        let challenge = pkce.challenge();
        let pairs = [
            ("response_type", "code"),
            ("client_id", client.id.as_str()),
            ("redirect_uri", client.redirect.as_str()),
            ("scope", SCOPES),
            ("state", state),
            ("nonce", nonce),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ];
        form(&mut url, &pairs);
        url
    }

    /// The code a browser came back with, exchanged for tokens with `pkce`'s verifier.
    pub fn exchange_code(&self, client: &Client, code: &str, pkce: &Pkce) -> Result<Tokens, OAuthError> {
        self.grant(
            client,
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", client.redirect.as_str()),
                ("code_verifier", pkce.verifier()),
            ],
        )
    }

    /// New tokens for a refresh token. Stalwart answers a new refresh token each time, and no ID token.
    pub fn refresh(&self, client: &Client, refresh: &Secret) -> Result<Tokens, OAuthError> {
        self.grant(client, &[("grant_type", "refresh_token"), ("refresh_token", refresh.expose())])
    }

    fn grant(&self, client: &Client, pairs: &[(&str, &str)]) -> Result<Tokens, OAuthError> {
        let client = [("client_id", client.id.as_str()), ("client_secret", client.secret.expose())];
        tokens(self.outside.as_ref(), &self.token, &[pairs, &client].concat())
    }

    /// Whether the person `access` was given to is still there: userinfo, on the back channel.
    pub fn userinfo(&self, access: &Secret) -> Result<Liveness, OAuthError> {
        if access.expose().is_empty() || access.expose().bytes().any(|b| !b.is_ascii_graphic()) {
            return Err(OAuthError::Refused("token_text"));
        }
        let bearer = Zeroizing::new(format!("Bearer {}", access.expose()));
        let headers = [("Authorization", bearer.as_str()), ("Accept", "application/json")];
        let request =
            Zeroizing::new(http::request("GET", path(&self.userinfo), &self.userinfo.host_header(), &headers, None));
        let response = send(self.outside.as_ref(), &self.userinfo, &request)?;
        match response.status {
            200 => {}
            401 | 404 => return Ok(Liveness::Gone),
            403 => return Ok(Liveness::Refused),
            500.. => return Err(OAuthError::Unreachable("ServerError")),
            _ => return Err(OAuthError::Refused("userinfo_status")),
        }
        let answer: Value =
            serde_json::from_slice(&response.body).map_err(|_| OAuthError::Refused("userinfo_answer"))?;
        let text = |name: &str| answer.get(name).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned);
        match (text("sub"), text("email")) {
            (Some(sub), Some(email)) => Ok(Liveness::Alive { sub, email }),
            _ => Err(OAuthError::Refused("userinfo_answer")),
        }
    }

    /// The provider's signing keys, on the back channel.
    pub fn jwks(&self) -> Result<Jwks, OAuthError> {
        let request =
            http::request("GET", path(&self.jwks), &self.jwks.host_header(), &[("Accept", "application/json")], None);
        let response = send(self.outside.as_ref(), &self.jwks, &request)?;
        match response.status {
            200 => Jwks::parse(&response.body),
            500.. => Err(OAuthError::Unreachable("ServerError")),
            _ => Err(OAuthError::Refused("jwks_status")),
        }
    }

    /// `id_token` verified as this provider's for `client_id`, answering the sign-in that sent `nonce`, at `now`
    /// (seconds since the epoch): ES256 with a key of `jwks`, then its claims.
    pub fn verify_id_token(
        &self,
        jwks: &Jwks,
        id_token: &str,
        client_id: &str,
        nonce: &str,
        now: u64,
    ) -> Result<IdClaims, OAuthError> {
        let mut parts = id_token.split('.');
        let (Some(header), Some(payload), Some(signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(OAuthError::Refused("id_token_shape"));
        };
        let head = json_part(header)?;
        if head.get("alg").and_then(Value::as_str) != Some(ALGORITHM) {
            return Err(OAuthError::Refused("id_token_alg"));
        }
        if head.contains_key("crit") {
            return Err(OAuthError::Refused("id_token_crit"));
        }
        let key = match head.get("kid") {
            Some(Value::String(kid)) => jwks.keys.iter().find(|k| k.kid.as_deref() == Some(kid.as_str())),
            Some(_) => None,
            None if jwks.keys.len() == 1 => jwks.keys.first(),
            None => None,
        }
        .ok_or(OAuthError::Refused("id_token_kid"))?;
        let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| OAuthError::Refused("id_token_signature"))?;
        let signed = &id_token[..header.len() + 1 + payload.len()];
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &key.point)
            .verify(signed.as_bytes(), &signature)
            .map_err(|_| OAuthError::Refused("id_token_signature"))?;

        let claims = json_part(payload)?;
        let text = |name: &str| claims.get(name).and_then(Value::as_str);
        let number =
            |name: &str| claims.get(name).map(|v| v.as_u64().ok_or(OAuthError::Refused("id_token_time"))).transpose();
        if text("iss") != Some(self.issuer.issuer.as_str()) {
            return Err(OAuthError::Refused("id_token_iss"));
        }
        let audiences: Vec<&str> = match claims.get("aud") {
            Some(Value::String(one)) => vec![one.as_str()],
            Some(Value::Array(many)) => many.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !audiences.contains(&client_id) {
            return Err(OAuthError::Refused("id_token_aud"));
        }
        match claims.get("azp") {
            Some(azp) if azp.as_str() != Some(client_id) => return Err(OAuthError::Refused("id_token_azp")),
            None if audiences.len() > 1 => return Err(OAuthError::Refused("id_token_azp")),
            _ => {}
        }
        if text("nonce") != Some(nonce) {
            return Err(OAuthError::Refused("id_token_nonce"));
        }
        let expires = number("exp")?.ok_or(OAuthError::Refused("id_token_time"))?;
        if now >= expires.saturating_add(SKEW) {
            return Err(OAuthError::Refused("id_token_expired"));
        }
        if number("nbf")?.is_some_and(|nbf| nbf > now.saturating_add(SKEW)) {
            return Err(OAuthError::Refused("id_token_not_yet"));
        }
        let issued = number("iat")?.ok_or(OAuthError::Refused("id_token_time"))?;
        if issued > now.saturating_add(SKEW) {
            return Err(OAuthError::Refused("id_token_not_yet"));
        }
        let sub = text("sub").filter(|s| !s.is_empty()).ok_or(OAuthError::Refused("id_token_sub"))?;
        let email = text("email").filter(|e| !e.is_empty()).ok_or(OAuthError::Refused("id_token_email"))?;
        let email_verified = claims.get("email_verified").and_then(Value::as_bool).unwrap_or(false);
        Ok(IdClaims { sub: sub.to_owned(), email: email.to_owned(), email_verified })
    }
}

/// Whether a URL a browser is sent to is one: on the issuer's origin, nothing in it that could carry a line of its own.
fn browser_url(issuer: &Issuer, url: &str) -> bool {
    !url.chars().any(|c| c.is_whitespace() || c.is_control()) && issuer.public_origin(url)
}

/// A part of a JWT read as a JSON object.
fn json_part(part: &str) -> Result<Map<String, Value>, OAuthError> {
    let bytes = URL_SAFE_NO_PAD.decode(part).map_err(|_| OAuthError::Refused("id_token_shape"))?;
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(OAuthError::Refused("id_token_shape")),
    }
}

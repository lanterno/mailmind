//! The sign-in client against a fake provider on loopback, shaped as Stalwart 1.2.3 answers, and ID tokens signed with
//! a P-256 key the test makes. The issuer's public name is `mail.example.test`, never reached: everything the server
//! asks goes to the fake through `via`.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use mm_kernel::seams::{Outside, Secret, Tripped};
use mm_oauth::{OAuthError, Pkce};
use mm_stalwart::oidc::{Client, Issuer, Jwks, Liveness, Provider, SCOPES, SKEW};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};

const ISSUER: &str = "https://mail.example.test";
const CLIENT: &str = "mailmind-webmail";
const NONCE: &str = "n-456";
const NOW: u64 = 1_796_525_469;

#[derive(Debug)]
struct Open;

impl Outside for Open {
    fn open(&self, _: &Path) -> Result<(), Tripped> {
        Ok(())
    }
    fn reach(&self, host: &str) -> Result<(), Tripped> {
        if host == "127.0.0.1" { Ok(()) } else { Err(Tripped(format!("reach {host}"))) }
    }
    fn run(&self, _: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

#[derive(Debug)]
struct Closed;

impl Outside for Closed {
    fn open(&self, _: &Path) -> Result<(), Tripped> {
        Ok(())
    }
    fn reach(&self, host: &str) -> Result<(), Tripped> {
        Err(Tripped(format!("reach {host}")))
    }
    fn run(&self, _: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

/// A request the fake was sent.
#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn form(&self) -> HashMap<String, String> {
        self.body.split('&').filter_map(|pair| pair.split_once('=')).map(|(n, v)| (n.to_owned(), decode(v))).collect()
    }
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(&text[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

type Routes = Arc<Mutex<HashMap<String, (u16, String)>>>;

/// The fake provider: each path answers what its route says, 404 otherwise, and every request is kept.
struct Fake {
    port: u16,
    routes: Routes,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Fake {
    fn start() -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let routes: Routes = Arc::default();
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let fake = Fake { port, routes: routes.clone(), seen: seen.clone() };
        fake.route("/.well-known/openid-configuration", 200, &discovery(ISSUER).to_string());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                serve(stream, &routes, &seen);
            }
        });
        fake
    }

    fn via(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn route(&self, path: &str, status: u16, body: &str) {
        self.routes.lock().unwrap().insert(path.to_owned(), (status, body.to_owned()));
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn last(&self) -> Seen {
        self.seen().last().cloned().unwrap()
    }

    fn provider(&self) -> Provider {
        Provider::discover(Issuer::new(ISSUER, &self.via()).unwrap(), Arc::new(Open)).unwrap()
    }
}

fn serve(mut stream: TcpStream, routes: &Routes, seen: &Mutex<Vec<Seen>>) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buffer[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next().unwrap_or_default().split(' ');
    let method = request_line.next().unwrap_or_default().to_owned();
    let path = request_line.next().unwrap_or_default().to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let length: usize =
        headers.iter().find(|(n, _)| n == "content-length").map(|(_, v)| v.parse().unwrap()).unwrap_or(0);
    let mut body = buffer[end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    let answer = routes.lock().unwrap().get(&path).cloned();
    seen.lock().unwrap().push(Seen { method, path, headers, body: String::from_utf8_lossy(&body).into_owned() });
    let (status, body) = answer.unwrap_or((404, "{}".to_owned()));
    let response = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
}

/// Stalwart 1.2.3's discovery, its public URL `issuer`.
fn discovery(issuer: &str) -> Value {
    json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/login"),
        "token_endpoint": format!("{issuer}/auth/token"),
        "userinfo_endpoint": format!("{issuer}/auth/userinfo"),
        "jwks_uri": format!("{issuer}/auth/jwks.json"),
        "registration_endpoint": format!("{issuer}/auth/register"),
        "end_session_endpoint": format!("{issuer}/auth/logout"),
        "scopes_supported": ["openid", "offline_access", "urn:ietf:params:oauth:scope:mail"],
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
        "id_token_signing_alg_values_supported": ["ES256"],
        "code_challenge_methods_supported": ["S256"],
    })
}

fn client() -> Client {
    Client {
        id: CLIENT.to_owned(),
        secret: Secret::new("client-secret-for-tests".to_owned()),
        redirect: "https://webmail.example.test/auth/callback".to_owned(),
    }
}

/// A P-256 key the test signs with, and its JWK.
struct SigningKey {
    pair: EcdsaKeyPair,
}

impl SigningKey {
    fn new() -> SigningKey {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        SigningKey { pair: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap() }
    }

    fn point(&self) -> &[u8] {
        self.pair.public_key().as_ref()
    }

    fn jwk(&self, kid: Option<&str>) -> Value {
        let point = self.point();
        let mut jwk = json!({
            "kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256",
            "x": URL_SAFE_NO_PAD.encode(&point[1..33]),
            "y": URL_SAFE_NO_PAD.encode(&point[33..65]),
        });
        if let Some(kid) = kid {
            jwk["kid"] = json!(kid);
        }
        jwk
    }

    fn sign(&self, header: &Value, claims: &Value) -> String {
        let input = signing_input(header, claims);
        let signature = self.pair.sign(&SystemRandom::new(), input.as_bytes()).unwrap();
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature.as_ref()))
    }
}

fn signing_input(header: &Value, claims: &Value) -> String {
    format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header.to_string().as_bytes()),
        URL_SAFE_NO_PAD.encode(claims.to_string().as_bytes())
    )
}

fn jwks(keys: &[Value]) -> Jwks {
    Jwks::parse(json!({ "keys": keys }).to_string().as_bytes()).unwrap()
}

/// Stalwart's header and claims for Ada.
fn header() -> Value {
    json!({"typ": "JWT", "alg": "ES256", "kid": "default"})
}

fn claims() -> Value {
    json!({
        "iss": ISSUER, "sub": "2", "aud": CLIENT, "nbf": NOW, "iat": NOW, "exp": NOW + 900, "nonce": NONCE,
        "preferred_username": "ada@example.test", "email": "ada@example.test", "email_verified": true, "name": "Ada Test",
    })
}

fn verify(provider: &Provider, keys: &Jwks, token: &str) -> Result<mm_stalwart::oidc::IdClaims, OAuthError> {
    provider.verify_id_token(keys, token, CLIENT, NONCE, NOW + 5)
}

#[test]
fn the_authorize_url_is_on_the_public_origin_with_state_nonce_and_s256() {
    let fake = Fake::start();
    let provider = fake.provider();
    let pkce = Pkce::generate().unwrap();
    let url = provider.authorize_url(&client(), "st-123", NONCE, &pkce);
    assert!(url.starts_with("https://mail.example.test/login?"), "{url}");
    let query: HashMap<String, String> = url
        .split_once('?')
        .unwrap()
        .1
        .split('&')
        .map(|p| p.split_once('=').unwrap())
        .map(|(n, v)| (n.to_owned(), decode(v)))
        .collect();
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["client_id"], CLIENT);
    assert_eq!(query["redirect_uri"], "https://webmail.example.test/auth/callback");
    assert_eq!(query["scope"], SCOPES);
    assert_eq!(query["state"], "st-123");
    assert_eq!(query["nonce"], NONCE);
    assert_eq!(query["code_challenge_method"], "S256");
    let challenge = URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, pkce.verifier().as_bytes()));
    assert_eq!(query["code_challenge"], challenge);
    assert!(!url.contains(pkce.verifier()));
    assert_eq!(provider.end_session_endpoint(), Some("https://mail.example.test/auth/logout"));
}

#[test]
fn discovery_comes_through_via_and_the_back_channel_endpoints_move_onto_it() {
    let fake = Fake::start();
    let provider = fake.provider();
    let first = fake.seen()[0].clone();
    assert_eq!((first.method.as_str(), first.path.as_str()), ("GET", "/.well-known/openid-configuration"));
    for endpoint in [provider.token_endpoint(), provider.userinfo_endpoint(), provider.jwks_endpoint()] {
        assert_eq!((endpoint.tls, endpoint.host.as_str(), endpoint.port), (false, "127.0.0.1", fake.port));
    }
    assert_eq!(provider.token_endpoint().base, "/auth/token");
    assert_eq!(provider.userinfo_endpoint().base, "/auth/userinfo");
    assert_eq!(provider.jwks_endpoint().base, "/auth/jwks.json");
}

#[test]
fn discovery_naming_another_issuer_or_an_endpoint_elsewhere_is_refused() {
    let fake = Fake::start();
    let issuer = || Issuer::new(ISSUER, &fake.via()).unwrap();
    fake.route("/.well-known/openid-configuration", 200, &discovery("https://other.example.test").to_string());
    assert_eq!(Provider::discover(issuer(), Arc::new(Open)).unwrap_err(), OAuthError::Refused("discovery_issuer"));

    let mut elsewhere = discovery(ISSUER);
    elsewhere["token_endpoint"] = json!("https://other.example.test/auth/token");
    fake.route("/.well-known/openid-configuration", 200, &elsewhere.to_string());
    assert_eq!(Provider::discover(issuer(), Arc::new(Open)).unwrap_err(), OAuthError::Refused("discovery_endpoint"));

    let mut elsewhere = discovery(ISSUER);
    elsewhere["authorization_endpoint"] = json!("https://other.example.test/login");
    fake.route("/.well-known/openid-configuration", 200, &elsewhere.to_string());
    assert_eq!(Provider::discover(issuer(), Arc::new(Open)).unwrap_err(), OAuthError::Refused("discovery_endpoint"));

    let mut hs = discovery(ISSUER);
    hs["id_token_signing_alg_values_supported"] = json!(["HS256"]);
    fake.route("/.well-known/openid-configuration", 200, &hs.to_string());
    assert_eq!(Provider::discover(issuer(), Arc::new(Open)).unwrap_err(), OAuthError::Refused("discovery_algorithm"));
}

#[test]
fn a_back_channel_outside_will_not_reach_or_one_in_the_clear_off_machine_is_refused() {
    let fake = Fake::start();
    let issuer = Issuer::new(ISSUER, &fake.via()).unwrap();
    assert_eq!(Provider::discover(issuer, Arc::new(Closed)).unwrap_err(), OAuthError::Unreachable("Refused"));
    assert!(fake.seen().is_empty());
    assert_eq!(
        Issuer::new(ISSUER, "http://stalwart.example.test:8080").unwrap_err(),
        OAuthError::Refused("via_plain_off_machine")
    );
    assert_eq!(
        Issuer::new("http://mail.example.test", &fake.via()).unwrap_err(),
        OAuthError::Refused("issuer_plain_off_machine")
    );
}

/// Stalwart's answer to a code's exchange, with an ID token.
fn token_answer(id_token: Option<&str>, refresh: &str) -> String {
    let mut answer = json!({
        "access_token": "sw1.access-ada",
        "token_type": "bearer",
        "expires_in": 3600,
        "refresh_token": refresh,
        "scope": SCOPES,
        "username": "ada@example.test",
    });
    if let Some(id_token) = id_token {
        answer["id_token"] = json!(id_token);
    }
    answer.to_string()
}

#[test]
fn the_code_is_exchanged_on_via_with_the_secret_in_the_body_and_the_verifier() {
    let fake = Fake::start();
    let key = SigningKey::new();
    let id_token = key.sign(&header(), &claims());
    fake.route("/auth/token", 200, &token_answer(Some(&id_token), "sw1.refresh-1"));
    let provider = fake.provider();
    let pkce = Pkce::generate().unwrap();

    let tokens = provider.exchange_code(&client(), "code-abc", &pkce).unwrap();
    assert_eq!(tokens.access.expose(), "sw1.access-ada");
    assert_eq!(tokens.refresh.as_ref().unwrap().expose(), "sw1.refresh-1");
    assert_eq!(tokens.id_token.as_ref().unwrap().expose(), id_token);
    assert_eq!(tokens.expires_in, Some(3600));
    let printed = format!("{tokens:?}");
    assert!(!printed.contains("sw1."), "{printed}");

    let sent = fake.last();
    assert_eq!((sent.method.as_str(), sent.path.as_str()), ("POST", "/auth/token"));
    assert_eq!(sent.header("host"), Some(format!("127.0.0.1:{}", fake.port).as_str()));
    assert_eq!(sent.header("content-type"), Some("application/x-www-form-urlencoded"));
    let form = sent.form();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code"], "code-abc");
    assert_eq!(form["redirect_uri"], "https://webmail.example.test/auth/callback");
    assert_eq!(form["code_verifier"], pkce.verifier());
    assert_eq!(form["client_id"], CLIENT);
    assert_eq!(form["client_secret"], "client-secret-for-tests");
    assert!(sent.header("authorization").is_none());

    let claims = provider.verify_id_token(&jwks(&[key.jwk(Some("default"))]), &id_token, CLIENT, NONCE, NOW).unwrap();
    assert_eq!((claims.sub.as_str(), claims.email.as_str(), claims.email_verified), ("2", "ada@example.test", true));
    assert!(!format!("{claims:?}").contains("ada@"));
}

#[test]
fn a_refresh_answers_the_rotated_token_and_no_id_token() {
    let fake = Fake::start();
    fake.route("/auth/token", 200, &token_answer(None, "sw1.refresh-2"));
    let provider = fake.provider();
    let tokens = provider.refresh(&client(), &Secret::new("sw1.refresh-1".to_owned())).unwrap();
    assert_eq!(tokens.refresh.unwrap().expose(), "sw1.refresh-2");
    assert!(tokens.id_token.is_none());
    let form = fake.last().form();
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], "sw1.refresh-1");
    assert_eq!(form["client_secret"], "client-secret-for-tests");
}

#[test]
fn the_token_endpoints_refusals_are_classed() {
    let fake = Fake::start();
    let provider = fake.provider();
    let refresh = Secret::new("sw1.refresh-old".to_owned());
    fake.route("/auth/token", 400, r#"{"error":"invalid_grant"}"#);
    assert_eq!(provider.refresh(&client(), &refresh).unwrap_err(), OAuthError::InvalidGrant);
    fake.route("/auth/token", 401, r#"{"error":"invalid_client"}"#);
    assert_eq!(provider.refresh(&client(), &refresh).unwrap_err(), OAuthError::InvalidClient);
    fake.route("/auth/token", 503, "{}");
    assert_eq!(provider.refresh(&client(), &refresh).unwrap_err(), OAuthError::Unreachable("ServerError"));
    fake.route("/auth/token", 400, r#"{"error":"invalid_request"}"#);
    let refused = provider.refresh(&client(), &refresh).unwrap_err();
    assert_eq!(refused, OAuthError::Refused("token_status"));
    assert!(!refused.to_string().contains("sw1."));
}

#[test]
fn userinfo_goes_to_via_and_says_whether_the_person_is_still_there() {
    let fake = Fake::start();
    let provider = fake.provider();
    let access = Secret::new("sw1.access-ada".to_owned());
    fake.route(
        "/auth/userinfo",
        200,
        r#"{"sub":"2","name":"Ada Test","preferred_username":"ada@example.test","email":"ada@example.test","email_verified":true}"#,
    );
    assert_eq!(
        provider.userinfo(&access).unwrap(),
        Liveness::Alive { sub: "2".to_owned(), email: "ada@example.test".to_owned() }
    );
    let sent = fake.last();
    assert_eq!((sent.method.as_str(), sent.path.as_str()), ("GET", "/auth/userinfo"));
    assert_eq!(sent.header("authorization"), Some("Bearer sw1.access-ada"));
    assert_eq!(sent.header("host"), Some(format!("127.0.0.1:{}", fake.port).as_str()));

    fake.route(
        "/auth/userinfo",
        403,
        r#"{"type":"about:blank","status":403,"title":"Forbidden","detail":"You do not have enough permissions to access this resource."}"#,
    );
    assert_eq!(provider.userinfo(&access).unwrap(), Liveness::Refused);
    fake.route("/auth/userinfo", 401, "{}");
    assert_eq!(provider.userinfo(&access).unwrap(), Liveness::Gone);
    fake.route("/auth/userinfo", 502, "{}");
    assert_eq!(provider.userinfo(&access).unwrap_err(), OAuthError::Unreachable("ServerError"));
    let count = fake.seen().len();
    assert_eq!(
        provider.userinfo(&Secret::new("sw1 x\r\nX-Evil: 1".to_owned())).unwrap_err(),
        OAuthError::Refused("token_text")
    );
    assert_eq!(fake.seen().len(), count);
}

#[test]
fn the_jwks_comes_through_via_keeping_only_p256_signing_keys() {
    let fake = Fake::start();
    let key = SigningKey::new();
    let rsa = json!({"kty": "RSA", "kid": "rsa", "n": "AQAB", "e": "AQAB"});
    fake.route("/auth/jwks.json", 200, &json!({"keys": [key.jwk(Some("default")), rsa]}).to_string());
    let keys = fake.provider().jwks().unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(fake.last().path, "/auth/jwks.json");
}

#[test]
fn a_good_id_token_is_verified() {
    let fake = Fake::start();
    let provider = fake.provider();
    let key = SigningKey::new();
    let keys = jwks(&[key.jwk(Some("default"))]);
    assert!(verify(&provider, &keys, &key.sign(&header(), &claims())).is_ok());

    let mut many = claims();
    many["aud"] = json!([CLIENT, "another"]);
    many["azp"] = json!(CLIENT);
    assert!(verify(&provider, &keys, &key.sign(&header(), &many)).is_ok());

    // No kid: only when the set holds exactly one key.
    let no_kid = json!({"typ": "JWT", "alg": "ES256"});
    assert!(verify(&provider, &keys, &key.sign(&no_kid, &claims())).is_ok());
    let two = jwks(&[key.jwk(Some("default")), SigningKey::new().jwk(Some("next"))]);
    assert_eq!(
        verify(&provider, &two, &key.sign(&no_kid, &claims())).unwrap_err(),
        OAuthError::Refused("id_token_kid")
    );
    assert!(verify(&provider, &two, &key.sign(&header(), &claims())).is_ok());
}

#[test]
fn an_id_token_with_wrong_claims_is_refused() {
    let fake = Fake::start();
    let provider = fake.provider();
    let key = SigningKey::new();
    let keys = jwks(&[key.jwk(Some("default"))]);
    let refused = |change: &dyn Fn(&mut Value)| {
        let mut claims = claims();
        change(&mut claims);
        verify(&provider, &keys, &key.sign(&header(), &claims)).unwrap_err()
    };
    assert_eq!(refused(&|c| c["iss"] = json!("https://other.example.test")), OAuthError::Refused("id_token_iss"));
    assert_eq!(refused(&|c| c["aud"] = json!("another-client")), OAuthError::Refused("id_token_aud"));
    assert_eq!(refused(&|c| c["aud"] = json!(["another-client"])), OAuthError::Refused("id_token_aud"));
    assert_eq!(refused(&|c| c["azp"] = json!("another-client")), OAuthError::Refused("id_token_azp"));
    assert_eq!(refused(&|c| c["aud"] = json!([CLIENT, "another"])), OAuthError::Refused("id_token_azp"));
    assert_eq!(refused(&|c| c["nonce"] = json!("n-other")), OAuthError::Refused("id_token_nonce"));
    assert_eq!(refused(&|c| drop(c.as_object_mut().unwrap().remove("nonce"))), OAuthError::Refused("id_token_nonce"));
    assert_eq!(refused(&|c| c["exp"] = json!(NOW - SKEW)), OAuthError::Refused("id_token_expired"));
    assert_eq!(refused(&|c| drop(c.as_object_mut().unwrap().remove("exp"))), OAuthError::Refused("id_token_time"));
    assert_eq!(refused(&|c| c["nbf"] = json!(NOW + 10 * SKEW)), OAuthError::Refused("id_token_not_yet"));
    assert_eq!(refused(&|c| c["iat"] = json!(NOW + 10 * SKEW)), OAuthError::Refused("id_token_not_yet"));
    assert_eq!(refused(&|c| c["sub"] = json!("")), OAuthError::Refused("id_token_sub"));
}

#[test]
fn an_id_token_not_signed_es256_by_a_key_of_the_set_is_refused() {
    let fake = Fake::start();
    let provider = fake.provider();
    let key = SigningKey::new();
    let keys = jwks(&[key.jwk(Some("default"))]);

    // alg=none, with no signature and with one.
    let none = json!({"typ": "JWT", "alg": "none", "kid": "default"});
    let unsigned = format!("{}.", signing_input(&none, &claims()));
    assert_eq!(verify(&provider, &keys, &unsigned).unwrap_err(), OAuthError::Refused("id_token_alg"));
    assert_eq!(verify(&provider, &keys, &key.sign(&none, &claims())).unwrap_err(), OAuthError::Refused("id_token_alg"));

    // HS256 with the public key as its secret.
    let hs = json!({"typ": "JWT", "alg": "HS256", "kid": "default"});
    let input = signing_input(&hs, &claims());
    let mac = ring::hmac::sign(&ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key.point()), input.as_bytes());
    let forged = format!("{input}.{}", URL_SAFE_NO_PAD.encode(mac.as_ref()));
    assert_eq!(verify(&provider, &keys, &forged).unwrap_err(), OAuthError::Refused("id_token_alg"));

    // A kid the set doesn't hold.
    let unknown = json!({"typ": "JWT", "alg": "ES256", "kid": "rotated-away"});
    assert_eq!(
        verify(&provider, &keys, &key.sign(&unknown, &claims())).unwrap_err(),
        OAuthError::Refused("id_token_kid")
    );

    // Another key under the set's kid, and claims changed after signing.
    let stranger = SigningKey::new();
    assert_eq!(
        verify(&provider, &keys, &stranger.sign(&header(), &claims())).unwrap_err(),
        OAuthError::Refused("id_token_signature")
    );
    let token = key.sign(&header(), &claims());
    let mut parts: Vec<&str> = token.split('.').collect();
    let mut changed = claims();
    changed["email"] = json!("bob@example.test");
    let payload = URL_SAFE_NO_PAD.encode(changed.to_string().as_bytes());
    parts[1] = &payload;
    assert_eq!(verify(&provider, &keys, &parts.join(".")).unwrap_err(), OAuthError::Refused("id_token_signature"));

    assert_eq!(verify(&provider, &keys, "not-a-token").unwrap_err(), OAuthError::Refused("id_token_shape"));
}

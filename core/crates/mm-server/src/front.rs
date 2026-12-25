//! The webmail's front: what answers every request in people mode, before any person's App does.
//!
//! People sign in through the install's mail server, Stalwart, as an OpenID provider (`mm_stalwart::oidc`), and each
//! request is answered by the App of the person its session names. The front answers these itself:
//! - `GET /auth/login[?next=/path]`: a sign-in begun. Its state, nonce, PKCE verifier and the page to come back to
//!   (`next`, a path on this server and nothing else) go in a short-lived cookie named for its state, so sign-ins
//!   begun in several tabs at once each keep their own and each can come back, and the browser goes to the
//!   provider's authorization endpoint, on the issuer's public name.
//! - `GET /auth/callback`: the provider's way back. The state must be the one its cookie keeps; the code is exchanged on the back
//!   channel, the ID token checked, and the person it names (`PersonId`) bound to the address they first signed in
//!   with (`People::bind`): a subject that comes back with another address is refused and nothing is opened. Their App
//!   is opened and given the person's tokens (`InstallTokens`, their refresh token sealed in their folder), their
//!   mailbox provisioned at the install's mail server (`Directory::provision`, MAILMIND_MAIL_HOST and its ports) and
//!   synced, the session rotated (a new id, and the one the browser came with ended), and the browser sent on.
//! - `POST /auth/logout`: the session ended, with its event streams, and the cookie cleared; then the provider's own
//!   sign-out. Like every change the front answers itself, it must carry the session's CSRF token and this server's
//!   Origin (`perimeter::refuse_mutation`). The token may come in a `csrf` field of a form's body as well as in the
//!   `x-csrf-token` header: the page signs out with a form's POST, as only a top-level navigation follows the answer
//!   on to the provider's sign-out, on its own name and with its own cookies. So the page's policy here lets a form
//!   go to this server and the provider (`perimeter::webmail_page_policy`), where the Mac's lets none go anywhere,
//!   and its referrer policy is `same-origin` (`PAGE_REFERRER_POLICY`), so the form's POST carries its Origin.
//!
//! - `GET /healthz`: the health check (`routes::health`), on a loopback name alone and with no session: how many
//!   people's mail is open, how many couldn't be opened as it started, how many sessions are kept, what the process holds and the watch codes raised; 503 until
//!   the install says it has started (`started`).
//!
//! - `/api/admin/*`: the install's admin routes (`routes::admin`), for a session whose person the directory lists with
//!   Stalwart's built-in Admin role, and refused (403) to anyone else; each change with the session's CSRF token, at
//!   most 30 a minute for a session.
//!
//! Everything else needs a live session: without one the API answers 401 with the `sign-in` problem, which names
//! where to sign in, and a page sends the browser to sign in, keeping the path to come back to. With one it is the
//! person's App's to answer, through the same perimeter as ever, guarded by the session's CSRF token
//! (`serve::answer_with`). An event stream is held by the session that opened it, and ends with it.
//!
//! Every so often (`LIVENESS_EVERY`) each person with a live session is asked of the provider (userinfo), with the
//! access token their App's tokens hold (refreshed first when it nears its end): one it refuses (disabled) or no
//! longer knows, or whose grant it ended, has every session and stream ended and their App closed. A grant the
//! provider ends while the App refreshes for a login does the same at once (`People::sign_in_with`).
//!
//! The sign-in and its way back are rate limited by the address a request came from, which the install's proxy names
//! in `CLIENT` on every request it passes, replacing any the browser sent (MailMind never reads X-Forwarded-For). An
//! IPv6 address counts by its /64, and a request naming none (one from this machine) by one key shared by all such.
//! So one address that spends its own buckets turns no one else away. A burst of failed returns from one address
//! closes the way back for that address for `BLOCKED_FOR`, but only a return that got as far as the provider counts:
//! one whose state matched a sign-in begun here and whose code was then refused, or whose ID token or person was. A
//! return with no sign-in's cookies, a state that isn't theirs or the provider's `error` is refused without counting.
//! Every return that gets that far also takes from one bucket for everyone (`EXCHANGES_BURST`), far larger than one
//! address may spend, which shields the provider's token endpoint from many addresses at once. The log says how a
//! sign-in ended by its class alone: never who.

use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, Ipv6Addr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Method, Request, Response, header};
use mm_kernel::log;
use mm_kernel::seams::{Clock, Keychain, Outside, Secret};
use mm_oauth::{OAuthError, Pkce, Tokens};
use mm_stalwart::oidc::{Client, Issuer, Liveness, Provider};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use crate::answer;
use crate::asked::{self, Part};
use crate::held_tokens::SIGN_IN_NEEDED;
use crate::install_tokens::Grant;
use crate::people::{BindRefused, People, Person, PersonId, SigningIn, Unopened};
use crate::perimeter::{self, Own, Refusal};
use crate::problem;
use crate::routes::admin::{self, Admin};
use crate::routes::health::{self, Fared};
use crate::serve::{self, Guard};
use crate::sessions::{RateLimit, Session, Sessions};

const TAG: &str = "front";
/// The webmail page's referrer policy: a link out of it names no page of it, as everywhere else, but its own requests
/// say where they came from, so its Sign out form carries its Origin.
pub const PAGE_REFERRER_POLICY: &str = "same-origin";

/// Where a sign-in begins.
pub const LOGIN: &str = "/auth/login";
/// Where the provider sends a browser back.
pub const CALLBACK: &str = "/auth/callback";
/// Where a person signs out.
pub const LOGOUT: &str = "/auth/logout";
/// The install's sealed item holding the OAuth client's secret (`mailmind-server seal oauth-client-secret`).
pub const CLIENT_SECRET_ITEM: &str = "oauth-client-secret";
/// How often each signed-in person is asked of the provider.
pub const LIVENESS_EVERY: Duration = Duration::from_secs(60);
/// How long the way back stays closed to an address after a burst of failed returns from it.
pub const BLOCKED_FOR: Duration = Duration::from_secs(60);
/// The header the install's proxy names the address a request came from in, set on every request it passes so a
/// browser's own never reaches MailMind (deploy/Caddyfile).
pub const CLIENT: &str = "x-mailmind-client";
/// The returns that may reach the provider's token endpoint at once, from every address together; one more each
/// `EXCHANGES_EVERY`.
pub const EXCHANGES_BURST: u32 = 300;
/// How often the shared bucket of returns that reach the provider gets another.
pub const EXCHANGES_EVERY: Duration = Duration::from_millis(200);
/// Addresses whose way back is kept closed before the ones open again are forgotten.
const BLOCKED_BEFORE_PRUNING: usize = 1024;
/// How long a sign-in under way may take, its cookies' lifetime.
const FLOW_SECONDS: u32 = 600;
/// The longest form body a sign-out's token is looked for in.
const LOGOUT_FORM_LONGEST: usize = 4096;
/// The longest `next` path kept.
const NEXT_LONGEST: usize = 1024;

/// The start of the name of the cookie a sign-in under way keeps, without its prefix; a tag of its state follows.
const FLOW: &str = "mm_flow_";

/// How the install signs people in.
#[derive(Debug)]
pub struct SignIn {
    /// The provider's issuer, its public origin.
    pub issuer: String,
    /// The back channel the server reaches it on.
    pub via: String,
    /// The client id it knows this server by.
    pub client: String,
    /// The client's secret.
    pub secret: Secret,
}

/// What a front is made of.
#[derive(Debug)]
pub struct FrontParts {
    pub people: Arc<People>,
    pub sign_in: SignIn,
    /// The session cookie's name: `sessions::COOKIE` in an install. One without the `__Host-` prefix (a test's) gives
    /// the sign-in's own cookies none either.
    pub cookie: String,
    /// The process's clock and outside: the provider is reached on these, never on a person's.
    pub clock: Arc<dyn Clock>,
    pub outside: Arc<dyn Outside>,
}

/// The OAuth client's secret, from the install's sealed items.
pub fn client_secret(install: &dyn Keychain) -> Result<Secret, String> {
    install.find(CLIENT_SECRET_ITEM).ok().flatten().ok_or_else(|| {
        format!("the OAuth client's secret isn't sealed: run `mailmind-server seal {CLIENT_SECRET_ITEM}`")
    })
}

/// The webmail's front: the sign-in, the sessions, and each request handed to its person's App.
pub struct Front {
    people: Arc<People>,
    sessions: Arc<Sessions>,
    /// The provider and this server's client, which every person's tokens are refreshed through too.
    grant: Arc<Grant>,
    clock: Arc<dyn Clock>,
    /// The prefix of the sign-in's own cookies: `__Host-`, or none beside a test's session cookie.
    prefix: &'static str,
    /// Where the provider sends a browser once it signs out.
    signed_out: String,
    /// The page's policy here, which lets its Sign out form go on to the provider (`perimeter::webmail_page_policy`).
    page_policy: HeaderValue,
    /// Sign-ins begun, by address.
    logins: RateLimit,
    /// Returns, by address.
    callbacks: RateLimit,
    /// Returns that reach the provider, from every address together.
    exchanges: RateLimit,
    /// Failed returns that reached the provider, by address.
    failures: RateLimit,
    /// Until when the way back is closed to each address, in microseconds since the epoch.
    blocked_until: Mutex<HashMap<String, i64>>,
    /// The install's admin routes (`routes::admin`), which it answers itself for an admin's session.
    admin: Arc<Admin>,
    /// The process's outside, which the health check reads what the process holds through.
    outside: Arc<dyn Outside>,
    /// Whether the install has opened its people's mail as it starts: until then the health check answers 503.
    started: AtomicBool,
}

impl fmt::Debug for Front {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Front").field("issuer", self.grant.issuer()).finish_non_exhaustive()
    }
}

/// Why a return from the provider didn't sign anyone in: its class, as the log says it, and its answer.
#[derive(Clone, Copy, Debug)]
struct Turned {
    class: &'static str,
    status: u16,
    said: &'static str,
}

impl Turned {
    const fn new(class: &'static str, status: u16, said: &'static str) -> Turned {
        Turned { class, status, said }
    }
}

const BAD_STATE: Turned =
    Turned::new("bad_state", 400, "This sign-in has expired or wasn't begun here: sign in again.");
const DECLINED: Turned = Turned::new("declined", 400, "The sign-in wasn't completed: sign in again.");
const REMOVED: Turned = Turned::new("removed", 403, "This account's mail is no longer served here.");
const IDENTITY_CHANGED: Turned = Turned::new(
    "identity_changed",
    403,
    "This sign-in names an account whose mail here belongs to another address. Ask your admin.",
);
const NOT_KEPT: Turned = Turned::new("not_kept", 503, "Your mail couldn't be opened just now: try again shortly.");
const NOT_OPENED: Turned = Turned::new("not_opened", 503, "Your mail couldn't be opened just now: try again shortly.");

fn provider_turned(error: OAuthError) -> Turned {
    match error {
        OAuthError::InvalidGrant => Turned::new("invalid_grant", 400, "This sign-in has expired: sign in again."),
        OAuthError::InvalidClient => {
            Turned::new("invalid_client", 502, "The mail server doesn't know this webmail. Ask your admin.")
        }
        OAuthError::Unreachable(_) => {
            Turned::new("unreachable", 502, "The mail server couldn't be reached: try again shortly.")
        }
        OAuthError::Refused(_) => Turned::new("refused", 403, "The mail server's answer couldn't be trusted."),
    }
}

impl Front {
    /// A front for `parts.people`, signing them in through the provider `parts.sign_in` names, and telling the people
    /// how (`People::sign_in_with`), so each App opened from now on has its person's tokens. The people's names must
    /// include a public one: the provider sends browsers back to it.
    pub fn new(parts: FrontParts) -> Result<Front, String> {
        let issuer = Issuer::new(&parts.sign_in.issuer, &parts.sign_in.via)
            .map_err(|_| "the sign-in issuer must be https, and its back channel https or loopback".to_owned())?;
        let page_policy = HeaderValue::from_str(&perimeter::webmail_page_policy(&origin_of(&parts.sign_in.issuer)))
            .map_err(|_| "the sign-in issuer can't be named in the page's policy".to_owned())?;
        let public = parts.people.own().public.clone().ok_or("people sign in by a public name, and there is none")?;
        let client = Client {
            id: parts.sign_in.client.clone(),
            secret: parts.sign_in.secret,
            redirect: format!("{}{CALLBACK}", public.origin()),
        };
        let clock = parts.clock;
        let limit = |burst, every| RateLimit::new(clock.clone(), burst, every);
        let outside = parts.outside;
        let grant = Arc::new(Grant::new(issuer, client, outside.clone()));
        let sessions = Arc::new(Sessions::new(clock.clone(), &parts.cookie));
        // A grant the provider ends as an App refreshes: every session and stream of theirs ended now, and their App
        // closed on a thread of its own, since what asks may be one of the App's own threads.
        let (ending, people) = (sessions.clone(), Arc::downgrade(&parts.people));
        let signed_out = move |id: &PersonId| {
            ending.end_person(id.expose());
            if let Some(people) = people.upgrade() {
                let id = id.clone();
                let _ = std::thread::Builder::new().name("signed-out".to_owned()).spawn(move || people.close(&id));
            }
        };
        parts.people.sign_in_with(SigningIn { grant: grant.clone(), signed_out: Arc::new(signed_out) });
        let admin = Arc::new(Admin::new(parts.people.clone(), grant.issuer().issuer(), clock.clone()));
        Ok(Front {
            admin,
            people: parts.people,
            sessions,
            grant,
            prefix: if parts.cookie.starts_with("__Host-") { "__Host-" } else { "" },
            signed_out: format!("{}/", public.origin()),
            page_policy,
            logins: limit(30, Duration::from_secs(2)),
            callbacks: limit(30, Duration::from_secs(2)),
            exchanges: limit(EXCHANGES_BURST, EXCHANGES_EVERY),
            failures: limit(10, Duration::from_secs(6)),
            blocked_until: Mutex::default(),
            clock,
            outside,
            started: AtomicBool::new(false),
        })
    }

    /// The people it serves.
    pub fn people(&self) -> &Arc<People> {
        &self.people
    }

    /// Their live sessions.
    pub fn sessions(&self) -> &Sessions {
        &self.sessions
    }

    /// The install's admin routes: reconcile lists the directory through them (`Admin::watch`).
    pub fn admin(&self) -> &Arc<Admin> {
        &self.admin
    }

    /// The process's outside.
    pub fn outside(&self) -> &Arc<dyn Outside> {
        &self.outside
    }

    /// Say the install has started: its people's mail opened as it starts, so the health check answers.
    pub fn started(&self) {
        self.started.store(true, Ordering::SeqCst);
    }

    /// The names every request must name.
    pub fn own(&self) -> &Own {
        self.people.own()
    }

    /// One request's answer: the perimeter's refusal, the front's own, or the App of the person its session names.
    pub async fn answer(self: &Arc<Self>, request: Request<Body>) -> Response<Body> {
        let path = serve::path_as_sent(request.uri());
        let by_public_name = self.own().by_public_name(request.headers());
        let mut response = self.answered(request, &path).await;
        perimeter::add_answer_headers(response.headers_mut(), &path, by_public_name);
        response
    }

    async fn answered(self: &Arc<Self>, request: Request<Body>, path: &str) -> Response<Body> {
        let (parts, body) = request.into_parts();
        let method = parts.method.clone();
        let headers = &parts.headers;
        let query = parts.uri.query();
        // What needs no one signed in: the names, where the request came from and how much it carries.
        let refusal = perimeter::refuse_host(headers, self.own())
            .or_else(|| perimeter::refuse_cross_site(headers, path))
            .or_else(|| perimeter::refuse_body(headers, serve::body_cap(&method, path)));
        if let Some(refusal) = refusal {
            return refused(refusal);
        }
        if path == health::PATH {
            if let Some(refusal) = health::refuse_public_name(headers, self.own()) {
                return refused(refusal);
            }
            // GET alone, as the desktop's server answers it: no other method reaches a route.
            if method != Method::GET {
                return not_allowed("GET");
            }
            return self.health().await;
        }
        // What the sign-in's routes read of a request is asked of them, as an App's routes' is (`asked`).
        let (asking, at) = (method.as_str(), path);
        match path {
            LOGIN if method == Method::GET => return asked::within(asking, at, self.login(headers, query)).await,
            CALLBACK if method == Method::GET => return asked::within(asking, at, self.callback(headers, query)).await,
            LOGOUT if method == Method::POST => return asked::within(asking, at, self.logout(headers, body)).await,
            LOGIN | CALLBACK => return not_allowed("GET"),
            LOGOUT => return not_allowed("POST"),
            _ => {}
        }
        self.sessions.sweep();
        let Some(id) = self.sessions.id_in(headers).map(str::to_owned) else {
            return signed_out(&method, path, query);
        };
        let Some(session) = self.sessions.find(&id) else {
            return signed_out(&method, path, query);
        };
        let Some(person) = PersonId::parse(&session.person) else {
            self.sessions.end(&id);
            return signed_out(&method, path, query);
        };
        if admin::is_admin_path(path) {
            if self.people.removed(&person) {
                self.sessions.end_person(&session.person);
                return signed_out(&method, path, query);
            }
            // What it reads of the request is asked of its route, as an App's routes' is (`asked`).
            let answering = self.admin.answer(Request::from_parts(parts, body), path, &session, person);
            return asked::within(method.as_str(), path, answering).await;
        }
        let opened = match self.people.get(&person) {
            Some(opened) => Ok(opened),
            None => {
                let (people, person) = (self.people.clone(), person.clone());
                tokio::task::spawn_blocking(move || people.person(&person))
                    .await
                    .unwrap_or(Err(Unopened::Failed("panicked".into())))
            }
        };
        let opened = match opened {
            Ok(opened) => opened,
            Err(Unopened::Removed) => {
                self.sessions.end_person(&session.person);
                return signed_out(&method, path, query);
            }
            Err(_) => return unavailable("Your mail couldn't be opened just now: try again shortly."),
        };
        let events = method == Method::GET && path == "/api/events";
        let csrf = session.csrf;
        let guard = Guard { own: self.people.own(), csrf: &csrf };
        let request = Request::from_parts(parts, body);
        let mut response = serve::answer_with(&opened.app, opened.routes.clone(), request, guard).await;
        // The page, whose Sign out is a form: its policy lets that go on to the provider's sign-out, and it names no
        // page of it to another origin but says its own Origin here, which a form's POST under `no-referrer` would
        // send as `null`, and `refuse_mutation` refuse.
        let policy = response.headers_mut().get_mut(header::CONTENT_SECURITY_POLICY);
        if let Some(policy) = policy.filter(|policy| policy.as_bytes() == perimeter::page_policy().as_bytes()) {
            *policy = self.page_policy.clone();
            response.headers_mut().insert(header::REFERRER_POLICY, HeaderValue::from_static(PAGE_REFERRER_POLICY));
        }
        if events && response.status().is_success() {
            return self.held_by(&id, response);
        }
        response
    }

    /// `GET /healthz`: how the install fares, in counts and fixed codes; 503 until it has started.
    async fn health(self: &Arc<Self>) -> Response<Body> {
        if !self.started.load(Ordering::SeqCst) {
            return health::starting();
        }
        let front = self.clone();
        match tokio::task::spawn_blocking(move || front.fared()).await {
            Ok(body) => health::answered(200, &body),
            Err(_) => unavailable("The health check couldn't be answered just now."),
        }
    }

    /// How the install fares: the people whose mail is open, how many of them aren't syncing well, the sessions kept and
    /// the watch codes raised, with what the process holds. It reads each open App's database: call it off the runtime.
    fn fared(&self) -> Value {
        self.sessions.sweep();
        let opened = self.people.opened();
        let failing = opened.iter().filter(|person| health::sync_healthy(&person.app) == Some(false)).count();
        let fared = Fared {
            people_open: opened.len(),
            people_unopened: self.people.unopened(),
            people_sync_failing: failing,
            sessions: self.sessions.count(),
            watch: self.people.watch(),
        };
        fared.to_json(&*self.outside)
    }

    /// A change the front answers itself, refused unless it carries `session`'s CSRF token and comes from this
    /// server's page: every one of them asks this before anything else.
    fn refuse_change(&self, path: &str, headers: &HeaderMap, session: &Session) -> Option<Refusal> {
        perimeter::refuse_mutation(path, headers, self.own(), &session.csrf)
    }

    /// `GET /auth/login`: a sign-in begun, and the browser sent to the provider.
    async fn login(self: &Arc<Self>, headers: &HeaderMap, query: Option<&str>) -> Response<Body> {
        if let Err(wait) = self.logins.take_for(&client_of(headers)) {
            log::warning(TAG, "a sign-in was turned away", &[], Some("rate_limited"));
            return too_many(wait.seconds());
        }
        let front = self.clone();
        let provider = tokio::task::spawn_blocking(move || front.provider())
            .await
            .unwrap_or(Err(OAuthError::Unreachable("Panicked")));
        let provider = match provider {
            Ok(provider) => provider,
            Err(error) => {
                log::warning(TAG, "a sign-in couldn't begin", &[], Some(provider_turned(error).class));
                return unavailable("The mail server couldn't be reached: try again shortly.");
            }
        };
        let (Ok(state), Ok(nonce), Ok(pkce)) = (mm_oauth::random_value(), mm_oauth::random_value(), Pkce::generate())
        else {
            return unavailable("A sign-in couldn't begin just now: try again shortly.");
        };
        let next = query_value(query, "next").and_then(|next| next_path(&next).map(str::to_owned));
        let mut response = redirect(302, &provider.authorize_url(self.grant.client(), &state, &nonce, &pkce));
        // Each value is base64url, which holds no `.`, but for `next`, which goes last.
        let kept = format!("{state}.{nonce}.{}.{}", pkce.verifier(), next.as_deref().unwrap_or_default());
        add_cookie(
            response.headers_mut(),
            &format!(
                "{}={kept}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={FLOW_SECONDS}",
                self.flow_name(&state)
            ),
        );
        response
    }

    /// `GET /auth/callback`: the provider's way back, and someone signed in.
    async fn callback(self: &Arc<Self>, headers: &HeaderMap, query: Option<&str>) -> Response<Body> {
        let now = self.clock.now().micros();
        let flow = query_value(query, "state").map(|state| self.flow_name(&state));
        let flow = flow.as_deref();
        let client = client_of(headers);
        let blocked_until = self.blocked_until.lock().unwrap_or_else(PoisonError::into_inner).get(&client).copied();
        if let Some(blocked_until) = blocked_until.filter(|until| now < *until) {
            log::warning(TAG, "a sign-in's return was turned away", &[], Some("blocked"));
            let left = Duration::from_micros(u64::try_from(blocked_until - now).unwrap_or(0));
            return with_flow_cleared(flow, too_many(crate::sessions::Wait(left).seconds()));
        }
        // An address's own bucket first, so a return that asks nothing of the provider spends only its own.
        if let Err(wait) = self.callbacks.take_for(&client) {
            log::warning(TAG, "a sign-in's return was turned away", &[], Some("rate_limited"));
            return with_flow_cleared(flow, too_many(wait.seconds()));
        }
        let Returned { code, nonce, verifier, next } = match self.checked_return(headers, query) {
            Ok(returned) => returned,
            Err(turned) => return self.turned_away(turned, None, flow),
        };
        if let Err(wait) = self.exchanges.take() {
            log::warning(TAG, "a sign-in's return was turned away", &[], Some("rate_limited"));
            return with_flow_cleared(flow, too_many(wait.seconds()));
        }
        let front = self.clone();
        let signed_in = tokio::task::spawn_blocking(move || front.signed_in(&code, &nonce, verifier))
            .await
            .unwrap_or(Err(NOT_OPENED));
        let signed_in = match signed_in {
            Ok(signed_in) => signed_in,
            Err(turned) => return self.turned_away(turned, Some(&client), flow),
        };
        let begun = match self.sessions.rotate(self.sessions.id_in(headers), signed_in.expose()) {
            Ok(begun) => begun,
            Err(_) => return with_flow_cleared(flow, unavailable("A session couldn't begin: try again shortly.")),
        };
        log::info(TAG, "someone signed in", &[]);
        let mut response = match next.as_deref() {
            None | Some("/") => redirect(303, "/"),
            Some(next) => onward(next),
        };
        add_cookie(response.headers_mut(), &self.sessions.cookie(&begun.id));
        with_flow_cleared(flow, response)
    }

    /// The return checked against the sign-in begun here that its state names, asking nothing of the provider.
    fn checked_return(&self, headers: &HeaderMap, query: Option<&str>) -> Result<Returned, Turned> {
        if query_value(query, "error").is_some() {
            return Err(DECLINED);
        }
        let state = query_value(query, "state").ok_or(BAD_STATE)?;
        let kept = cookie(headers, &self.flow_name(&state)).ok_or(BAD_STATE)?;
        let mut parts = kept.splitn(4, '.');
        let (Some(kept_state), Some(nonce), Some(verifier), Some(next)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(BAD_STATE);
        };
        if kept_state.is_empty() || !same(state.as_bytes(), kept_state.as_bytes()) {
            return Err(BAD_STATE);
        }
        if query_value(query, "iss").is_some_and(|iss| iss != self.grant.issuer().issuer()) {
            return Err(provider_turned(OAuthError::Refused("callback_iss")));
        }
        let code = query_value(query, "code").filter(|code| !code.is_empty()).ok_or(BAD_STATE)?;
        if nonce.is_empty() || verifier.is_empty() {
            return Err(BAD_STATE);
        }
        Ok(Returned {
            code,
            nonce: nonce.to_owned(),
            verifier: Secret::new(verifier.to_owned()),
            next: next_path(next).map(str::to_owned),
        })
    }

    /// The blocking half of a return: the exchange, the ID token, the binding and the App, given the person's tokens,
    /// their mailbox provisioned and its sync set going. Who signed in.
    fn signed_in(&self, code: &str, nonce: &str, verifier: Secret) -> Result<PersonId, Turned> {
        let provider = self.grant.provider().map_err(provider_turned)?;
        let client = self.grant.client();
        let tokens = provider.exchange_code(client, code, &Pkce::from_verifier(verifier)).map_err(provider_turned)?;
        let id_token = tokens.id_token.as_ref().ok_or(provider_turned(OAuthError::Refused("id_token_missing")))?;
        let jwks = provider.jwks().map_err(provider_turned)?;
        let now = u64::try_from(self.clock.now().whole_seconds()).unwrap_or(0);
        let claims =
            provider.verify_id_token(&jwks, id_token.expose(), &client.id, nonce, now).map_err(provider_turned)?;
        let person = self.people.id(self.grant.issuer().issuer(), &claims.sub);
        if self.people.removed(&person) {
            return Err(REMOVED);
        }
        self.people.bind(&person, &claims.sub, &claims.email).map_err(|refused| match refused {
            BindRefused::IdentityChanged => IDENTITY_CHANGED,
            BindRefused::NotKept => NOT_KEPT,
        })?;
        let opened = match self.people.person(&person) {
            Ok(opened) => opened,
            Err(Unopened::Removed) => return Err(REMOVED),
            Err(_) => return Err(NOT_OPENED),
        };
        self.mailbox(&opened, &claims.email, tokens)?;
        Ok(person)
    }

    /// `email`'s mailbox in their App: `tokens` given to it (their refresh token sealed), the mailbox provisioned at
    /// the install's mail server, and its sync set going, off this thread, as the App's background work runs.
    fn mailbox(&self, opened: &Person, email: &str, tokens: Tokens) -> Result<(), Turned> {
        let app = &opened.app;
        if let Some(held) = &app.tokens {
            held.signed_in(tokens).map_err(|fault| {
                log::warning(TAG, "a sign-in's tokens couldn't be kept", &[], Some(fault.class));
                NOT_KEPT
            })?;
        }
        let Some(mail) = self.people.install_mail() else { return Ok(()) };
        app.directory.provision(email, &mail, &*app.account_events).map_err(|_| {
            log::warning(TAG, "a person's mailbox couldn't be provisioned", &[], Some("not_provisioned"));
            NOT_KEPT
        })?;
        if self.people.working() {
            let (syncing, email) = (app.syncing.clone(), mm_kernel::text::strip(email).to_owned());
            let _ = std::thread::Builder::new()
                .name("first-sync".to_owned())
                .spawn(move || syncing.sync_guarded(Some(std::collections::BTreeSet::from([email]))));
        }
        Ok(())
    }

    /// A return that signed no one in: logged by its class, counted towards closing the way back to the address it
    /// came from when it got as far as the provider (`counted`, that address), and answered.
    fn turned_away(&self, turned: Turned, counted: Option<&str>, flow: Option<&str>) -> Response<Body> {
        log::warning(TAG, "a sign-in's return was refused", &[], Some(turned.class));
        if let Some(client) = counted
            && self.failures.take_for(client).is_err()
        {
            let now = self.clock.now().micros();
            let until = now.saturating_add(i64::try_from(BLOCKED_FOR.as_micros()).unwrap_or(0));
            let mut blocked = self.blocked_until.lock().unwrap_or_else(PoisonError::into_inner);
            if blocked.len() >= BLOCKED_BEFORE_PRUNING {
                blocked.retain(|_, until| *until > now);
            }
            blocked.insert(client.to_owned(), until);
            log::warning(TAG, "the sign-in's way back is closed for a minute", &[], Some("too_many_failures"));
        }
        let mut document = problem::blank(turned.status, turned.said);
        document["login"] = json!(LOGIN);
        with_flow_cleared(flow, answer::problem_document(turned.status, &document))
    }

    /// `POST /auth/logout`: the session and its streams ended, the cookie cleared, and the provider's sign-out.
    async fn logout(self: &Arc<Self>, headers: &HeaderMap, body: Body) -> Response<Body> {
        let session =
            self.sessions.id_in(headers).map(str::to_owned).and_then(|id| Some((self.sessions.find(&id)?, id)));
        let Some((session, id)) = session else {
            // Signed out already: the page's form, a navigation, goes home, which sends it on to sign in.
            if headers.get("sec-fetch-mode").is_some_and(|mode| mode.as_bytes() == b"navigate") {
                let mut response = redirect(303, "/");
                add_cookie(response.headers_mut(), &self.sessions.clearing_cookie());
                return response;
            }
            return sign_in_problem();
        };
        let mut headers = headers.clone();
        if !headers.contains_key("x-csrf-token")
            && let Some(token) = form_token(&headers, body).await
            && let Ok(token) = HeaderValue::from_str(&token)
        {
            headers.insert("x-csrf-token", token);
        }
        if let Some(refusal) = self.refuse_change(LOGOUT, &headers, &session) {
            return refused(refusal);
        }
        self.sessions.end(&id);
        log::info(TAG, "someone signed out", &[]);
        let provider = self.grant.known();
        let location = match provider.as_deref().and_then(Provider::end_session_endpoint) {
            Some(end) => {
                let mut url = end.to_owned();
                url.push(if url.contains('?') { '&' } else { '?' });
                url.push_str("client_id=");
                url.push_str(&encoded(&self.grant.client().id));
                url.push_str("&post_logout_redirect_uri=");
                url.push_str(&encoded(&self.signed_out));
                url
            }
            None => "/".to_owned(),
        };
        let mut response = redirect(303, &location);
        add_cookie(response.headers_mut(), &self.sessions.clearing_cookie());
        response
    }

    /// The provider, as discovery describes it: asked once, and again after a failure. It blocks: call it off the
    /// runtime.
    fn provider(&self) -> Result<Arc<Provider>, OAuthError> {
        self.grant.provider()
    }

    /// One round of the liveness check: each person with a live session asked of the provider, and every session and
    /// stream of those it refuses or no longer knows ended and their App closed. How many people were ended.
    pub async fn check_liveness(self: &Arc<Self>) -> usize {
        self.sessions.sweep();
        let mut ended = 0;
        for person in self.sessions.people() {
            let Some(id) = PersonId::parse(&person) else { continue };
            let front = self.clone();
            let asked = id.clone();
            let verdict = tokio::task::spawn_blocking(move || front.alive(&asked)).await.ok().flatten();
            if matches!(verdict, Some(Liveness::Refused | Liveness::Gone)) {
                self.sessions.end_person(&person);
                let people = self.people.clone();
                let _ = tokio::task::spawn_blocking(move || people.close(&id)).await;
                ended += 1;
            }
        }
        if ended > 0 {
            log::info(
                TAG,
                "%(count)s people were signed out: the mail server no longer lets them in",
                &[(log::Field::Count, &ended.to_string())],
            );
        }
        ended
    }

    /// What the provider says of `id` now, asked with the access token their App's tokens hold, refreshed first if it
    /// is about to end: `Gone` when their grant is. None when it can't be told (the provider unreachable, their App
    /// not open, no token for another reason): nobody is signed out on a doubt.
    fn alive(&self, id: &PersonId) -> Option<Liveness> {
        let provider = self.provider().ok()?;
        let person = self.people.get(id)?;
        let tokens = person.app.tokens.as_ref()?;
        match tokens.access() {
            Ok(access) => provider.userinfo(&access).ok(),
            Err(fault) if fault == SIGN_IN_NEEDED => Some(Liveness::Gone),
            Err(_) => None,
        }
    }

    /// Check each signed-in person is still there every `every`, until the task is aborted.
    pub fn watch(self: &Arc<Self>, every: Duration) -> tokio::task::JoinHandle<()> {
        let front = self.clone();
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(every);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticks.tick().await;
            loop {
                ticks.tick().await;
                front.check_liveness().await;
            }
        })
    }

    /// An event stream's answer, relayed by a task the session `id` holds: it ends when the session does.
    fn held_by(&self, id: &str, response: Response<Body>) -> Response<Body> {
        let (parts, body) = response.into_parts();
        let (sender, receiver) = mpsc::channel::<Result<Bytes, axum::Error>>(16);
        let relaying = tokio::spawn(async move {
            let mut frames = body.into_data_stream();
            while let Some(frame) =
                std::future::poll_fn(|cx| futures_core::Stream::poll_next(Pin::new(&mut frames), cx)).await
            {
                if sender.send(frame).await.is_err() {
                    break;
                }
            }
        });
        self.sessions.hold_stream(id, relaying.abort_handle());
        Response::from_parts(parts, Body::from_stream(Relayed(receiver)))
    }

    /// The name of the cookie the sign-in begun with `state` keeps: a tag of its state, so each sign-in under way in
    /// a browser keeps its own.
    fn flow_name(&self, state: &str) -> String {
        let digest = Sha256::digest(state.as_bytes());
        let tag: String = digest[..8].iter().map(|byte| format!("{byte:02x}")).collect();
        format!("{}{FLOW}{tag}", self.prefix)
    }
}

/// What a return checked against its sign-in carries on to the provider: its code, the nonce, the PKCE verifier, and
/// the page to go on to.
struct Returned {
    code: String,
    nonce: String,
    verifier: Secret,
    next: Option<String>,
}

/// `response` with the cookie `flow` names cleared: a return uses its sign-in's once, whatever comes of it.
fn with_flow_cleared(flow: Option<&str>, mut response: Response<Body>) -> Response<Body> {
    if let Some(flow) = flow {
        add_cookie(response.headers_mut(), &format!("{flow}=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0"));
    }
    response
}

/// An event stream's frames as a relaying task hands them on: it ends when the task does.
struct Relayed(mpsc::Receiver<Result<Bytes, axum::Error>>);

impl futures_core::Stream for Relayed {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

/// The `csrf` field of a form's body (`application/x-www-form-urlencoded`, at most `LOGOUT_FORM_LONGEST` bytes), or
/// None for any other body.
async fn form_token(headers: &HeaderMap, body: Body) -> Option<String> {
    asked::ask(Part::Body, "csrf");
    let kind = headers.get(header::CONTENT_TYPE)?.to_str().ok()?;
    let kind = kind.split(';').next().unwrap_or_default().trim();
    if !kind.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
        return None;
    }
    let bytes = axum::body::to_bytes(body, LOGOUT_FORM_LONGEST).await.ok()?;
    pair_value(Some(std::str::from_utf8(&bytes).ok()?), "csrf")
}

/// The two compared in time that depends on their lengths alone.
fn same(a: &[u8], b: &[u8]) -> bool {
    let mut differ = u8::from(a.len() != b.len());
    for (i, &x) in a.iter().enumerate() {
        differ |= b.get(i).copied().unwrap_or(!x) ^ x;
    }
    std::hint::black_box(differ) == 0
}

/// The scheme and authority of `url`, lowered, as a policy names an origin: `https://mail.example.test`.
fn origin_of(url: &str) -> String {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://").unwrap_or(("https", url));
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    format!("{}://{}", scheme.to_ascii_lowercase(), authority.to_ascii_lowercase())
}

/// A perimeter's refusal, as a problem document.
fn refused(refusal: Refusal) -> Response<Body> {
    answer::problem_document(refusal.status, &problem::blank(refusal.status, refusal.error))
}

/// What the API answers someone not signed in: the `sign-in` problem, naming where to sign in.
pub fn sign_in_problem() -> Response<Body> {
    let mut document = problem::blank(401, "Sign in to read your mail.");
    document["type"] = json!("/problems/sign-in");
    document["title"] = json!("Sign in");
    document["login"] = json!(LOGIN);
    no_store(answer::problem_document(401, &document))
}

/// What a request with no live session gets: the sign-in problem from the API, and a page's browser sent to sign in,
/// to come back to it after.
fn signed_out(method: &Method, path: &str, query: Option<&str>) -> Response<Body> {
    if perimeter::is_api(path) || !(method == Method::GET || method == Method::HEAD) {
        return sign_in_problem();
    }
    let asked = match query {
        Some(query) => format!("{path}?{query}"),
        None => path.to_owned(),
    };
    match next_path(&asked) {
        Some("/") | None => redirect(302, LOGIN),
        Some(next) => redirect(302, &format!("{LOGIN}?next={}", encoded(next))),
    }
}

/// `path` if it may be where a sign-in comes back to: a path on this server, starting with one `/`, of printable
/// ASCII with nothing a cookie or an HTML attribute couldn't hold as it is, and not the sign-in's own.
fn next_path(path: &str) -> Option<&str> {
    let fits = path.starts_with('/')
        && !path.starts_with("//")
        && path.len() <= NEXT_LONGEST
        && path.bytes().all(|b| b.is_ascii_graphic() && !b"\\\"'<>;,`#".contains(&b))
        && !path.starts_with("/auth/");
    fits.then_some(path)
}

/// The key a request's rate limits go by: the address the install's proxy names in `CLIENT`, an IPv6 one by its /64
/// (one network hands out a whole /64), or the empty key that every request naming no address shares.
fn client_of(headers: &HeaderMap) -> String {
    let named = headers.get(CLIENT).and_then(|value| value.to_str().ok()).map(str::trim);
    match named.and_then(|named| named.parse::<IpAddr>().ok()).map(|address| address.to_canonical()) {
        Some(IpAddr::V4(v4)) => v4.to_string(),
        Some(IpAddr::V6(v6)) => {
            let segments = v6.segments();
            Ipv6Addr::new(segments[0], segments[1], segments[2], segments[3], 0, 0, 0, 0).to_string() + "/64"
        }
        None => String::new(),
    }
}

/// The cookie `name` a request carries.
fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(named, _)| *named == name)
        .map(|(_, value)| value)
}

/// The value `name` has in a request's query string, decoded (`+` a space), or None when it names none or its value
/// isn't text; asked of the request's route (`asked`).
fn query_value(query: Option<&str>, name: &str) -> Option<String> {
    asked::ask(Part::Query, name);
    pair_value(query, name)
}

/// The value `name` has in `name=value` pairs parted at `&`, decoded (`+` a space), or None when they name none or its
/// value isn't text.
fn pair_value(query: Option<&str>, name: &str) -> Option<String> {
    query?
        .split('&')
        .filter_map(|pair| pair.split_once('=').or(Some((pair, ""))))
        .find_map(|(named, value)| (decoded(named).as_deref() == Some(name)).then(|| decoded(value)).flatten())
}

fn decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = text.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// `text` percent-encoded, all but RFC 3986's unreserved characters and `/`.
fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn add_cookie(headers: &mut HeaderMap, cookie: &str) {
    if let Ok(value) = HeaderValue::from_str(cookie) {
        headers.append(header::SET_COOKIE, value);
    }
}

fn no_store(mut response: Response<Body>) -> Response<Body> {
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// A redirect to `location` with `status`, kept by no cache.
fn redirect(status: u16, location: &str) -> Response<Body> {
    let mut response = answer::bytes(status, "text/plain; charset=utf-8", Vec::new());
    if let Ok(location) = HeaderValue::from_str(location) {
        response.headers_mut().insert(header::LOCATION, location);
    }
    no_store(response)
}

/// After a sign-in, the page it began on: a page that goes there by itself. A redirect would reach it as a navigation
/// from the provider's name, which the cross-site check refuses for any page but `/`; this one's is the webmail's own.
/// `next` is `next_path`'s, so it holds no quote or angle bracket; its `&` is written as `&amp;`, so no character
/// reference in it (`&#47;`, which would make `/&#47;elsewhere` another site's) is read as one.
fn onward(next: &str) -> Response<Body> {
    let next = next.replace('&', "&amp;");
    let html = format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"0; \
         url={next}\"><title>MailMind</title></head><body><p><a href=\"{next}\">Continue to your mail</a></p></body>\
         </html>"
    );
    let mut response = answer::bytes(200, "text/html; charset=utf-8", html.into_bytes());
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'"));
    no_store(response)
}

fn not_allowed(allow: &'static str) -> Response<Body> {
    let mut response = answer::problem_document(405, &problem::blank(405, "method not allowed"));
    response.headers_mut().insert(header::ALLOW, HeaderValue::from_static(allow));
    no_store(response)
}

fn too_many(seconds: u64) -> Response<Body> {
    let mut response = answer::problem_document(429, &problem::blank(429, "Too many sign-ins at once: wait a minute."));
    response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(seconds.max(1)));
    no_store(response)
}

fn unavailable(said: &str) -> Response<Body> {
    let document: Value = problem::blank(503, said);
    no_store(answer::problem_document(503, &document))
}

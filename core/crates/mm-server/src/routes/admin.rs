//! The install's admin routes, which a webmail install's front answers itself (`Front`), never a person's App:
//! - `GET /api/admin/people`: each person the directory lists, with their address, whether their mail is open here,
//!   whether its sync is well, the room their mail takes and may take, and what they spent on AI today against the
//!   most the admin lets them spend; and the install's own settings beside them.
//! - `POST /api/admin/people/limit`: what one person may spend on AI in a day (`daily_limit_usd`; null for the
//!   install's default).
//! - `POST /api/admin/ai-key`: the install's AI key (`key`), sealed among the install's items, where every person's App
//!   reads it; never echoed. `POST /api/admin/ai-key/clear` takes it out.
//! - `POST /api/admin/retention`: how many days a removed person's mail is kept (`days`), never fewer than 7.
//!
//! Only an admin is answered: a session whose person the directory lists with Stalwart's built-in Admin role, and not
//! disabled. No individual `sys*` permission and no custom role counts (`mm_stalwart::directory`). What the directory
//! said is kept `CACHED` and asked again after; every listing replaces it as soon as it is made, reconcile's too
//! (`watch`), so a role taken away is seen at once by whichever listing sees it first. Anyone else is answered 403.
//!
//! Each POST carries the session's CSRF token and this server's Origin (`perimeter::refuse_mutation`), as every change
//! the front answers itself does, and a session makes at most `POSTS_BURST` a minute, then 429. Each change is one
//! line of the log, `admin`, naming the change's closed class (`limit_set`, `ai_key_set`, `ai_key_cleared`,
//! `retention_set`) and a count: never an address, an amount tied to a person, or a key. No answer is cached.
//!
//! The routes are matched on their literal paths in `answer`, so grepping a path finds its handler here.

use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, Method, Response, header};
use mm_accounts::credential::API_KEY_ITEM;
use mm_kernel::errors::{Kind, Problem};
use mm_kernel::log::{self, Field};
use mm_kernel::seams::{Clock, Moment, Secret};
use mm_stalwart::directory::{DirectoryError, Listing, Person as Listed};
use serde_json::{Value, json};

use crate::install_config::RETENTION_FLOOR;
use crate::people::{People, PersonId};
use crate::perimeter;
use crate::posted::{self, Posted};
use crate::reconcile::PeopleDirectory;
use crate::sessions::{RateLimit, Session};
use crate::{answer, problem};

const TAG: &str = "admin";
/// The start of every admin route's path.
pub const PREFIX: &str = "/api/admin/";
/// Each person the directory lists, and the install's settings.
pub const PEOPLE: &str = "/api/admin/people";
/// What one person may spend on AI in a day.
pub const LIMIT: &str = "/api/admin/people/limit";
/// The install's AI key, set.
pub const AI_KEY: &str = "/api/admin/ai-key";
/// The install's AI key, taken out.
pub const AI_KEY_CLEAR: &str = "/api/admin/ai-key/clear";
/// How long a removed person's mail is kept.
pub const RETENTION: &str = "/api/admin/retention";
/// How long what the directory said of who is an admin is kept before it is asked again.
pub const CACHED: Duration = Duration::from_secs(60);
/// The POSTs a session may make at once; one more comes back every `POSTS_EVERY`, so 30 a minute.
pub const POSTS_BURST: u32 = 30;
pub const POSTS_EVERY: Duration = Duration::from_secs(2);
/// The most days a removed person's mail may be kept: ten years.
pub const RETENTION_MOST: i64 = 3650;
/// The longest AI key taken.
const KEY_LONGEST: usize = 512;

/// What anyone but an admin is told.
const NOT_AN_ADMIN: &str = "This is for the install's admins.";
/// What an admin is told when the directory can't say who is one.
const NO_DIRECTORY: &str = "The mail server's directory couldn't be asked just now: try again shortly.";

/// The directory's listing, as last made: when, and each person in it by the id they sign in as.
#[derive(Debug)]
struct Seen {
    at: Moment,
    people: Vec<(PersonId, Listed)>,
    complete: bool,
}

/// The install's admin routes: who is an admin, as the directory says, and what they may change.
pub struct Admin {
    people: Arc<People>,
    /// The issuer people's ids are drawn under, as the front draws them.
    issuer: String,
    clock: Arc<dyn Clock>,
    /// The directory, once reconcile has made it (`watch`): none while the install's API key isn't sealed.
    directory: OnceLock<Arc<dyn PeopleDirectory>>,
    seen: Mutex<Option<Arc<Seen>>>,
    posts: RateLimit,
}

impl fmt::Debug for Admin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Admin").field("directory", &self.directory.get().is_some()).finish_non_exhaustive()
    }
}

/// A directory whose every listing the admin routes see too, as reconcile lists it.
#[derive(Debug)]
struct Watched {
    inner: Arc<dyn PeopleDirectory>,
    admin: Arc<Admin>,
}

impl PeopleDirectory for Watched {
    fn list(&self) -> Result<Listing, DirectoryError> {
        let listing = self.inner.list()?;
        self.admin.saw(&listing);
        Ok(listing)
    }
}

impl Admin {
    /// The admin routes for `people`, whose ids are drawn under `issuer`, timed by `clock`.
    pub fn new(people: Arc<People>, issuer: &str, clock: Arc<dyn Clock>) -> Admin {
        Admin {
            people,
            issuer: issuer.to_owned(),
            posts: RateLimit::new(clock.clone(), POSTS_BURST, POSTS_EVERY),
            clock,
            directory: OnceLock::new(),
            seen: Mutex::new(None),
        }
    }

    /// Ask `directory` who is an admin from now on, and `directory` as its every listing is seen here too: what
    /// reconcile lists through.
    pub fn watch(self: &Arc<Self>, directory: Arc<dyn PeopleDirectory>) -> Arc<dyn PeopleDirectory> {
        let _ = self.directory.set(directory.clone());
        Arc::new(Watched { inner: directory, admin: self.clone() })
    }

    /// What `listing` says, in place of what was kept: a role given or taken away counts from now.
    pub fn saw(&self, listing: &Listing) {
        let people = listing.people.iter().map(|person| (self.people.id(&self.issuer, &person.sub), person.clone()));
        let seen = Seen { at: self.clock.now(), people: people.collect(), complete: listing.complete };
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(seen));
    }

    /// What the directory said, kept no longer than `CACHED`, else asked again. It blocks: call it off the runtime.
    fn listing(&self) -> Result<Arc<Seen>, DirectoryError> {
        let now = self.clock.now().micros();
        let cached = i64::try_from(CACHED.as_micros()).unwrap_or(i64::MAX);
        let kept = self.seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(kept) = kept.filter(|kept| (0..cached).contains(&now.saturating_sub(kept.at.micros()))) {
            return Ok(kept);
        }
        let directory = self.directory.get().ok_or(DirectoryError::Refused("no_api_key"))?;
        let listing = directory.list()?;
        self.saw(&listing);
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).clone().ok_or(DirectoryError::Refused("unseen"))
    }

    /// One admin request, from `session`'s `person`: refused unless they are an admin, and a change unless it carries
    /// the session's token and is within the session's rate; then answered. Never cached.
    pub async fn answer(
        self: &Arc<Self>,
        request: Request,
        path: &str,
        session: &Session,
        person: PersonId,
    ) -> Response<Body> {
        no_store(self.answered(request, path, session, person).await)
    }

    async fn answered(
        self: &Arc<Self>,
        request: Request,
        path: &str,
        session: &Session,
        person: PersonId,
    ) -> Response<Body> {
        let admin = self.clone();
        let seen = match tokio::task::spawn_blocking(move || admin.listing()).await {
            Ok(Ok(seen)) => seen,
            Ok(Err(error)) => {
                log::warning(TAG, "who is an admin couldn't be asked", &[], Some(directory_class(error)));
                return answer::problem_document(503, &problem::blank(503, NO_DIRECTORY));
            }
            Err(_) => return answer::problem_document(503, &problem::blank(503, NO_DIRECTORY)),
        };
        if !is_admin(&seen, &person) {
            return answer::problem_document(403, &problem::blank(403, NOT_AN_ADMIN));
        }
        let method = request.method().clone();
        let posting = match (path, &method) {
            (PEOPLE, &Method::GET) => false,
            (LIMIT | AI_KEY | AI_KEY_CLEAR | RETENTION, &Method::POST) => true,
            (PEOPLE, _) => return not_allowed("GET"),
            (LIMIT | AI_KEY | AI_KEY_CLEAR | RETENTION, _) => return not_allowed("POST"),
            _ => return answer::no_route(method.as_str(), path),
        };
        if !posting {
            let admin = self.clone();
            return match tokio::task::spawn_blocking(move || admin.listed(&seen)).await {
                Ok(listed) => answer::json(200, &listed),
                Err(_) => answer::problem_document(500, &problem::blank(500, "internal error")),
            };
        }
        if let Some(refusal) = perimeter::refuse_mutation(path, request.headers(), self.people.own(), &session.csrf) {
            return answer::problem_document(refusal.status, &problem::blank(refusal.status, refusal.error));
        }
        if let Err(wait) = self.posts.take_for(&session.key) {
            log::warning(TAG, "an admin's change was turned away", &[], Some("rate_limited"));
            let mut response =
                answer::problem_document(429, &problem::blank(429, "Too many changes at once: wait a minute."));
            response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(wait.seconds().max(1)));
            return response;
        }
        let body = match posted::read(request).await {
            Ok(body) => body,
            Err(refused) => return *refused,
        };
        let (admin, path) = (self.clone(), path.to_owned());
        let done = tokio::task::spawn_blocking(move || admin.change(&path, &body, &seen)).await;
        match done {
            Ok(Ok(value)) => answer::json(200, &value),
            Ok(Err(problem)) => answer::problem(&problem),
            Err(_) => answer::problem_document(500, &problem::blank(500, "internal error")),
        }
    }

    /// `GET /api/admin/people`: each person `seen` lists, and the install's settings.
    fn listed(&self, seen: &Seen) -> Value {
        let install = self.people.install_config();
        let people: Vec<Value> = seen
            .people
            .iter()
            .map(|(id, person)| {
                let open = self.people.get(id);
                let (sync_healthy, spent) = match &open {
                    Some(open) => {
                        (sync_healthy(&open.app), open.app.assistant.governor.snapshot()["spent_today_micros"].clone())
                    }
                    None => (Value::Null, Value::Null),
                };
                json!({
                    "email": person.email,
                    "admin": person.admin,
                    "disabled": person.disabled,
                    "opened": open.is_some(),
                    "sync_healthy": sync_healthy,
                    "used_bytes": person.used,
                    "quota_bytes": person.quota,
                    "ai_spent_today_micros": spent,
                    "ai_daily_limit_usd": install.daily_limit(id),
                })
            })
            .collect();
        json!({
            "people": people,
            "complete": seen.complete,
            "ai_daily_limit_usd_default": install.daily_limit_default(),
            "retention_days": install.retention_days(),
            "ai_key_set": self.ai_key_set(),
        })
    }

    /// Whether the install's AI key is sealed.
    fn ai_key_set(&self) -> bool {
        self.people.install_keychain().find(API_KEY_ITEM).ok().flatten().is_some()
    }

    /// One POST's change, `seen` the directory's listing its person is found in.
    fn change(&self, path: &str, body: &Posted, seen: &Seen) -> Result<Value, Problem> {
        match path {
            LIMIT => self.set_limit(body, seen),
            AI_KEY => self.set_ai_key(body),
            AI_KEY_CLEAR => self.clear_ai_key(),
            RETENTION => self.set_retention(body),
            _ => Err(Problem::new(Kind::NotFound, "Not Found")),
        }
    }

    /// `POST /api/admin/people/limit`: what the person `email` names may spend on AI in a day, or with null the
    /// install's default.
    fn set_limit(&self, body: &Posted, seen: &Seen) -> Result<Value, Problem> {
        let email = body.text("email")?.ok_or_else(Problem::bad_request)?;
        if !body.has("daily_limit_usd") {
            return Err(Problem::bad_request());
        }
        let limit = match body.get("daily_limit_usd") {
            None => None,
            Some(value) => Some(value.as_f64().ok_or_else(Problem::bad_request)?),
        };
        let email = mm_kernel::text::strip(&email);
        let id = seen
            .people
            .iter()
            .find(|(_, person)| person.email.eq_ignore_ascii_case(email))
            .map(|(id, _)| id.clone())
            .ok_or_else(|| Problem::new(Kind::NotFound, "Nobody here has that address."))?;
        let install = self.people.install_config();
        install.set_daily_limit(&id, limit)?;
        audit("limit_set");
        Ok(json!({"ok": true, "ai_daily_limit_usd": install.daily_limit(&id)}))
    }

    /// `POST /api/admin/ai-key`: the install's AI key sealed, where every person's App reads it at its next call.
    fn set_ai_key(&self, body: &Posted) -> Result<Value, Problem> {
        let key = Secret::new(body.text("key")?.unwrap_or_default());
        let text = key.expose().trim();
        if text.is_empty() || text.len() > KEY_LONGEST || !text.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Problem::refused("An AI key is one line of letters, digits and punctuation."));
        }
        let key = Secret::new(text.to_owned());
        self.people
            .install_keychain()
            .put(API_KEY_ITEM, &key)
            .map_err(|_| Problem::new(Kind::Unreadable, "The install's AI key couldn't be kept."))?;
        audit("ai_key_set");
        Ok(json!({"ok": true, "ai_key_set": true}))
    }

    /// `POST /api/admin/ai-key/clear`: the install's AI key taken out; every person's AI is off until another is set.
    fn clear_ai_key(&self) -> Result<Value, Problem> {
        self.people
            .install_keychain()
            .delete(API_KEY_ITEM)
            .map_err(|_| Problem::new(Kind::Unreadable, "The install's AI key couldn't be taken out."))?;
        audit("ai_key_cleared");
        Ok(json!({"ok": true, "ai_key_set": false}))
    }

    /// `POST /api/admin/retention`: how many days a removed person's mail is kept, 7 at least.
    fn set_retention(&self, body: &Posted) -> Result<Value, Problem> {
        let days = body.required_number("days")?;
        if !(i64::from(RETENTION_FLOOR)..=RETENTION_MOST).contains(&days) {
            return Err(Problem::refused("A removed person's mail is kept at least 7 days and at most 3650."));
        }
        let days = u32::try_from(days).map_err(|_| Problem::bad_request())?;
        let kept = self.people.install_config().set_retention_days(days)?;
        audit("retention_set");
        Ok(json!({"ok": true, "retention_days": kept}))
    }
}

/// Whether `person` is an admin, as `seen` lists them: the built-in Admin role, and not disabled.
fn is_admin(seen: &Seen, person: &PersonId) -> bool {
    seen.people.iter().any(|(id, listed)| id == person && listed.admin && !listed.disabled)
}

/// Whether every account in `app` is syncing well: null for one with no account yet, or whose record can't be read.
fn sync_healthy(app: &crate::app::App) -> Value {
    let Ok(health) = app.health.answer() else { return Value::Null };
    let Some(accounts) = health.get("accounts").and_then(Value::as_array).filter(|a| !a.is_empty()) else {
        return Value::Null;
    };
    json!(accounts.iter().all(|account| account.get("healthy").and_then(Value::as_bool) == Some(true)))
}

/// One admin change, in the log: its closed class and a count, never who it was for or what was set.
fn audit(what: &'static str) {
    log::info(TAG, "an admin changed the install: %(what)s", &[(Field::What, what), (Field::Count, "1")]);
}

fn directory_class(error: DirectoryError) -> &'static str {
    match error {
        DirectoryError::Unreachable(_) => "unreachable",
        DirectoryError::Refused(_) => "refused",
    }
}

/// Whether `path` is one of the admin routes', which the front answers itself.
pub fn is_admin_path(path: &str) -> bool {
    path.starts_with(PREFIX)
}

fn not_allowed(allow: &'static str) -> Response<Body> {
    let mut response = answer::problem_document(405, &problem::blank(405, "method not allowed"));
    response.headers_mut().insert(header::ALLOW, HeaderValue::from_static(allow));
    response
}

fn no_store(mut response: Response<Body>) -> Response<Body> {
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

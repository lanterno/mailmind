//! `GET /healthz`: whether the server is up, and how it fares, for what watches it on its own machine (an install's
//! `watch.sh`, its update routine). It answers on a loopback name alone: by the public name it is refused (403), so
//! nothing beyond the machine learns even the counts. It needs no session: a webmail install's front answers it itself,
//! before it looks for one (`front`), from every App it holds; the desktop's server from its one App, here.
//!
//! The answer is counts and fixed codes, never anything of a person's: `ok` (no watch code raised), how many people's
//! mail is open and how many of those have an account that isn't syncing well, how many people's mail couldn't be
//! opened as the install started (an update reads it: a database a later version migrated opens for no earlier one),
//! how many sessions are kept, the process's resident memory in KiB and its threads (`process_stats`, null where
//! unknown), and `watch`, the codes raised (`reconcile_refused` among them). A front still opening its people's mail
//! answers 503.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, Method, Response, Uri, header};
use axum::routing::get;
use mm_kernel::seams::Outside;
use serde_json::{Value, json};

use crate::answer;
use crate::app::App;
use crate::perimeter::{Own, Refusal};
use crate::process_stats;

/// Where the health check answers.
pub const PATH: &str = "/healthz";

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route("/healthz", get(healthz))
}

/// The desktop's: its one App, which is its one person's.
async fn healthz(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    let outside = app.outside.clone();
    no_store(super::run(&app, &method, &uri, move |app| Ok(one(app, &*outside))).await)
}

fn one(app: &App, outside: &dyn Outside) -> Value {
    let failing = usize::from(sync_healthy(app) == Some(false));
    Fared { people_open: 1, people_unopened: 0, people_sync_failing: failing, sessions: 0, watch: Vec::new() }
        .to_json(outside)
}

/// How the server fares, in counts and fixed codes.
#[derive(Clone, Debug, Default)]
pub struct Fared {
    pub people_open: usize,
    pub people_unopened: usize,
    pub people_sync_failing: usize,
    pub sessions: usize,
    pub watch: Vec<&'static str>,
}

impl Fared {
    /// The answer's body, with what the process holds now read through `outside`. It may read the disk.
    pub fn to_json(&self, outside: &dyn Outside) -> Value {
        let stats = process_stats::read(outside).unwrap_or_default();
        json!({
            "ok": self.watch.is_empty(),
            "people_open": self.people_open,
            "people_unopened": self.people_unopened,
            "people_sync_failing": self.people_sync_failing,
            "sessions": self.sessions,
            "rss_kib": stats.rss_kib,
            "threads": stats.threads,
            "watch": self.watch,
        })
    }
}

/// The refusal a health check by the public name gets: it answers loopback alone.
pub fn refuse_public_name(headers: &HeaderMap, own: &Own) -> Option<Refusal> {
    own.by_public_name(headers)
        .then_some(Refusal { status: 403, error: "the health check answers on this machine alone" })
}

/// The health check's answer, `body` with `status`, kept by no cache.
pub fn answered(status: u16, body: &Value) -> Response<Body> {
    no_store(answer::json(status, body))
}

/// What a front still opening its people's mail answers.
pub fn starting() -> Response<Body> {
    answered(503, &json!({"ok": false, "starting": true}))
}

fn no_store(mut response: Response<Body>) -> Response<Body> {
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Whether every account in `app` is syncing well: None for one with no account yet, or whose record can't be read. It
/// reads the database: call it off the runtime.
pub fn sync_healthy(app: &App) -> Option<bool> {
    let health = app.health.answer().ok()?;
    let accounts = health.get("accounts").and_then(Value::as_array).filter(|accounts| !accounts.is_empty())?;
    Some(accounts.iter().all(|account| account.get("healthy").and_then(Value::as_bool) == Some(true)))
}

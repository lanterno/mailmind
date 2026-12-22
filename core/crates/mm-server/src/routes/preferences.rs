//! A person's preferences: what the Settings page shows and changes, read and written through the Directory.
//!
//! In a webmail person's App the daily AI limit they set is at most what their admin lets them spend
//! (`Assistant::daily_limit_cap`): one above it is refused, and the limit each answer says is the one in force.
//!
//! A time zone is refused unless the system has a zone file by its name. A webmail person's App reads the clock in the
//! one they keep from the moment it is kept (`App::chosen_zone`).

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Response, Uri};
use axum::routing::{get, post};
use mm_accounts::preferences::{self, Kind};
use mm_kernel::errors::Problem;
use serde_json::{Map, Value};

use crate::app::App;
use crate::body::{Fields, kind};

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route("/api/preferences", get(current).post(change)).route("/api/preferences/import", post(bring_in))
}

/// Every preference as it stands.
async fn current(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, |app| Ok(in_force(app, app.directory.preferences()?))).await
}

/// What changes: what a request doesn't name keeps what it was, so two tabs can each change their own.
async fn change(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    let asked = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => changed(&body),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| {
        let asked = asked?;
        within_cap(app, &asked)?;
        known_zone(app, &asked)?;
        let answer = app.directory.set_preferences(&asked)?;
        follow_zone(app);
        Ok(in_force(app, answer))
    })
    .await
}

/// What a browser kept under its old keys, once, in the block's words.
async fn bring_in(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    let held = match crate::body::object(uri.path(), &headers, body).await {
        Ok(body) => held(&body),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| match held? {
        Value::Object(held) => {
            let answer = app.directory.import_preferences(&held)?;
            follow_zone(app);
            Ok(in_force(app, answer))
        }
        _ => Err(Problem::bad_request().into()),
    })
    .await
}

/// What a person who may spend at most what their admin set is told of a daily limit above it.
const OVER_CAP: &str = "That's more than your admin lets you spend on AI in a day.";

/// Refused when `asked` sets a daily AI limit above what the person's admin lets them spend.
fn within_cap(app: &App, asked: &Map<String, Value>) -> Result<(), Problem> {
    let (Some(cap), Some(asked)) =
        (app.assistant.daily_limit_cap(), asked.get(preferences::AI_DAILY_LIMIT).and_then(Value::as_f64))
    else {
        return Ok(());
    };
    if asked > cap {
        return Err(Problem::refused(OVER_CAP));
    }
    Ok(())
}

/// What a time zone the system has no zone file of is told.
const UNKNOWN_ZONE: &str = "That isn\u{2019}t a time zone this server knows.";

/// Refused when `asked` names a time zone the system has no zone file of. "" is the server's own, always known; a
/// name no zone can have is the Directory's to refuse, in its words.
fn known_zone(app: &App, asked: &Map<String, Value>) -> Result<(), Problem> {
    let Some(name) = asked.get(preferences::TIME_ZONE).and_then(Value::as_str) else {
        return Ok(());
    };
    if name.is_empty() || !preferences::is_zone_name(name) {
        return Ok(());
    }
    if mm_store::zone_file::named(name, &*app.outside).is_none() {
        return Err(Problem::refused(UNKNOWN_ZONE));
    }
    Ok(())
}

/// A webmail person's App, in the zone their preferences now keep: read from the file in its turn, not from this
/// request's answer, which a change that wrote after it but follows before it would leave in force.
fn follow_zone(app: &App) {
    let Some(chosen) = &app.chosen_zone else {
        return;
    };
    let kept = || {
        let kept = app.directory.preferences().ok()?;
        let name = kept.get("preferences").and_then(|p| p.get(preferences::TIME_ZONE)).and_then(Value::as_str);
        Some(name.unwrap_or_default().to_owned())
    };
    chosen.follow(kept, &*app.outside);
}

/// The preferences' answer, its daily AI limit the one in force where the person's admin caps it.
fn in_force(app: &App, mut answer: Value) -> Value {
    if app.assistant.daily_limit_cap().is_some()
        && let Some(said) = answer.get_mut("preferences").and_then(Value::as_object_mut)
    {
        said.insert(preferences::AI_DAILY_LIMIT.to_owned(), preferences::dollars(app.assistant.daily_limit_usd()));
    }
    answer
}

/// `HeldPreferences`: of what a browser kept, each preference it names, as it came: `preferences::importable` judges
/// it.
fn held(body: &Fields) -> Result<Value, Problem> {
    body.required("held", |held| Some(Value::Object(body.picked(held.as_object()?, &preferences::held_names()))))
}

/// `ChangedPreferences`: each preference the body names, as its schema reads it, in the schema's order.
fn changed(body: &Fields) -> Result<Map<String, Value>, Problem> {
    let mut dumped = Map::new();
    for (name, kind) in preferences::changeable() {
        match kind {
            Kind::Seconds(_) => body.optional(name, kind::number, &mut dumped)?,
            Kind::Choice(_, words) => body.optional(name, |v| kind::choice(v, words), &mut dumped)?,
            Kind::Flag(_) => body.optional(name, kind::flag, &mut dumped)?,
            Kind::Time(_) | Kind::Model | Kind::BaseUrl | Kind::Zone => body.optional(name, kind::text, &mut dumped)?,
            Kind::Dollars => body.optional(name, kind::dollars, &mut dumped)?,
        }
    }
    Ok(dumped)
}

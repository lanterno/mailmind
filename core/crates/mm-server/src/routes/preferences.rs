//! A person's preferences: what the Settings page shows and changes, read and written through the Directory.
//!
//! In a webmail person's App the daily AI limit they set is at most what their admin lets them spend
//! (`Assistant::daily_limit_cap`): one above it is refused, and the limit each answer says is the one in force.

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
use crate::schema;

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
        Ok(in_force(app, app.directory.set_preferences(&asked)?))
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
        Ok(body) => schema::required(&body, "held", schema::object),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| match held? {
        Value::Object(held) => Ok(in_force(app, app.directory.import_preferences(&held)?)),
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

/// The preferences' answer, its daily AI limit the one in force where the person's admin caps it.
fn in_force(app: &App, mut answer: Value) -> Value {
    if app.assistant.daily_limit_cap().is_some()
        && let Some(said) = answer.get_mut("preferences").and_then(Value::as_object_mut)
    {
        said.insert(preferences::AI_DAILY_LIMIT.to_owned(), preferences::dollars(app.assistant.daily_limit_usd()));
    }
    answer
}

/// `ChangedPreferences`: each preference the body names, as its schema reads it, in the schema's order.
fn changed(body: &Map<String, Value>) -> Result<Map<String, Value>, Problem> {
    let mut dumped = Map::new();
    for (name, kind) in preferences::changeable() {
        match kind {
            Kind::Seconds(_) => schema::optional(body, name, schema::number, &mut dumped)?,
            Kind::Choice(_, words) => schema::optional(body, name, |v| schema::choice(v, words), &mut dumped)?,
            Kind::Flag(_) => schema::optional(body, name, schema::flag, &mut dumped)?,
            Kind::Time(_) | Kind::Model | Kind::BaseUrl => schema::optional(body, name, schema::text, &mut dumped)?,
            Kind::Dollars => schema::optional(body, name, schema::dollars, &mut dumped)?,
        }
    }
    Ok(dumped)
}

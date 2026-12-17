//! The programs that read mail over MCP, as the Mac app's Settings show and change them: whether they are answered and
//! at which port, which there are, one let in or out or let do more, and what they changed, to be undone.
//!
//! They are asked only of an app that opens no port of its own (`App::programs`). A page is served by an app that has
//! none, so nothing in a browser can let a program in: there they answer that there is nothing here.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{Method, Response, Uri};
use axum::routing::{get, post};
use mm_kernel::errors::{Failure, Problem};
use mm_mcp::consumers::{May, Permission};
use serde_json::Value;

use crate::app::App;
use crate::body::Fields;
use crate::programs::Programs;

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/programs", get(programs))
        .route("/api/programs/door", post(door))
        .route("/api/programs/add", post(add))
        .route("/api/programs/allow", post(allow))
        .route("/api/programs/revoke", post(revoke))
        .route("/api/programs/changes", get(changes))
        .route("/api/programs/changes/undo", post(undo))
}

const NOT_HERE: &str = "Programs are let in from the Mac app, or with mailmind-server mcp.";

fn here(app: &App) -> Result<&Programs, Failure> {
    Ok(app.programs.as_ref().ok_or_else(|| Problem::not_found(NOT_HERE))?)
}

/// Whether programs are answered, where, and which there are (`Programs`).
async fn programs(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, |app| here(app)?.state()).await
}

/// Read `request`'s body with `read`, do `work` with it, and answer how things stand then, with what `work` adds.
async fn changing<T: Send + 'static>(
    app: Arc<App>,
    request: Request,
    read: impl FnOnce(&Fields) -> Result<T, Problem>,
    work: impl FnOnce(&Programs, T) -> Result<Option<Value>, Failure> + Send + 'static,
) -> Response<Body> {
    let (method, uri) = (request.method().clone(), request.uri().clone());
    let asked = match crate::body::fields(request).await {
        Ok(body) => read(&body),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| {
        // A body that can't be read is said first, as at every route.
        let asked = asked?;
        let programs = here(app)?;
        let added = work(programs, asked)?;
        let state = programs.state()?;
        Ok(match added {
            Some(Value::Object(mut answer)) => {
                answer.insert("programs".to_owned(), state);
                Value::Object(answer)
            }
            _ => state,
        })
    })
    .await
}

/// Turn the answering on or off, or move it to another port (`ProgramsDoor`).
async fn door(State(app): State<Arc<App>>, request: Request) -> Response<Body> {
    let read = |body: &Fields| Ok((body.flag("on")?, body.number("port")?));
    changing(app, request, read, |programs, (on, port)| programs.change(on, port).map(|()| None)).await
}

/// Let a program in, to read the accounts named (`NewProgram`): the answer holds its token, this once
/// (`ProgramAdded`).
async fn add(State(app): State<Arc<App>>, request: Request) -> Response<Body> {
    let read = |body: &Fields| {
        let text = |value: &Value| value.as_str().map(str::to_owned).ok_or_else(Problem::bad_request);
        let accounts = body.values("accounts")?.unwrap_or_default().iter().map(text).collect::<Result<Vec<_>, _>>()?;
        let trash = body.flag("trash")?.unwrap_or(false);
        let mut may = May::default();
        permissions(body)?.iter().for_each(|(permission, on)| may.set(*permission, *on));
        Ok((body.required_text("name")?.to_owned(), accounts, trash, may))
    };
    changing(app, request, read, |programs, (name, accounts, trash, may)| {
        let token = programs.add(&name, &accounts, trash, may)?;
        Ok(Some(serde_json::json!({"name": name, "token": token.expose()})))
    })
    .await
}

/// Each permission `body` names, and whether it is given.
fn permissions(body: &Fields) -> Result<Vec<(Permission, bool)>, Problem> {
    let mut named = Vec::new();
    for one in Permission::ALL {
        named.extend(body.flag(one.word())?.map(|on| (one, on)));
    }
    Ok(named)
}

/// Let one do more than read, or no longer: what isn't named stays (`ProgramAllowed`).
async fn allow(State(app): State<Arc<App>>, request: Request) -> Response<Body> {
    let read = |body: &Fields| {
        let asked = permissions(body)?;
        if asked.is_empty() {
            return Err(Problem::bad_request());
        }
        Ok((body.required_text("name")?.to_owned(), asked))
    };
    changing(app, request, read, |programs, (name, asked)| programs.allow(&name, &asked).map(|()| None)).await
}

/// What programs changed, the newest first (`ProgramChanges`).
async fn changes(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, |app| here(app)?.changes()).await
}

/// Undo one of those changes (`ProgramChange`), and answer those there are then.
async fn undo(State(app): State<Arc<App>>, request: Request) -> Response<Body> {
    let (method, uri) = (request.method().clone(), request.uri().clone());
    let asked = match crate::body::fields(request).await {
        Ok(body) => body.required_number("id"),
        Err(refused) => return *refused,
    };
    super::run(&app, &method, &uri, move |app| {
        let asked = asked?;
        let programs = here(app)?;
        programs.undo(asked)?;
        programs.changes()
    })
    .await
}

/// Let one in no longer (`ProgramNamed`).
async fn revoke(State(app): State<Arc<App>>, request: Request) -> Response<Body> {
    let read = |body: &Fields| body.required_text("name").map(str::to_owned);
    changing(app, request, read, |programs, name| programs.revoke(&name).map(|()| None)).await
}

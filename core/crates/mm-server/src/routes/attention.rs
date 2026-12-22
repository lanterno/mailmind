//! Attention's routes: when a snooze's presets wake, tasks, and who you wait on (`GET /api/waiting-on-others`, over
//! Attention's table alone). What a person does with mail (a snooze, a mute, Reply Later) is a command (`commands`).

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{Method, Response, Uri};
use axum::routing::{get, post};
use mm_kernel::errors::{Failure, Problem};

use crate::answer;
use crate::app::App;
use crate::body::{self, Fields};

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/snooze/presets", get(snooze_presets))
        .route("/api/tasks", get(tasks).post(add_task))
        .route("/api/tasks/done", post(task_done))
        .route("/api/tasks/remove", post(remove_task))
        .route("/api/waiting-on-others", get(waiting_on_others))
}

fn refused(problem: Problem, method: &Method, uri: &Uri) -> Response<Body> {
    answer::failure(&Failure::Problem(problem), method.as_str(), uri.path())
}

/// A POST's body read as `read` reads it, or the answer that refuses it.
async fn body<T>(
    request: Request,
    read: impl FnOnce(&Fields) -> Result<T, Problem>,
) -> Result<(T, Method, Uri), Box<Response<Body>>> {
    let (method, uri) = (request.method().clone(), request.uri().clone());
    match body::fields(request).await.map(|body| read(&body)) {
        Ok(Ok(asked)) => Ok((asked, method, uri)),
        Ok(Err(problem)) => Err(Box::new(refused(problem, &method, &uri))),
        Err(answer) => Err(answer),
    }
}

/// `NamesAMessage`: the key, the folder and the uid.
type MessageNamed = (Option<i64>, Option<String>, Option<i64>);

fn names_a_message(body: &Fields) -> Result<MessageNamed, Problem> {
    Ok((body.number("key")?, body.text("folder")?.map(str::to_owned), body.number("uid")?))
}

/// When each preset would wake, as the snooze menu says beneath each.
async fn snooze_presets(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, |app| app.attention.snoozing.presets()).await
}

/// Every enabled account's tasks.
async fn tasks(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, |app| app.attention.tasks.listing()).await
}

/// A task someone confirmed, from the message `key` names.
async fn add_task(State(app): State<Arc<App>>, request: Request) -> Response<Body> {
    let read =
        |b: &Fields| Ok((names_a_message(b)?, b.text("title")?.map(str::to_owned), b.text("due")?.map(str::to_owned)));
    let (((key, folder, uid), title, due), method, uri) = match body(request, read).await {
        Ok(read) => read,
        Err(answer) => return *answer,
    };
    super::run(&app, &method, &uri, move |app| {
        let pk = match key {
            Some(key) => Some(
                app.attention
                    .message_pk(key, folder.as_deref(), uid)?
                    .ok_or_else(|| Failure::from(Problem::not_found("not found")))?,
            ),
            None => None,
        };
        app.attention.tasks.add(pk, title.as_deref(), due.as_deref())
    })
    .await
}

/// Done, or with `done` false open again.
async fn task_done(State(app): State<Arc<App>>, request: Request) -> Response<Body> {
    let read = |b: &Fields| Ok((b.required_number("id")?, b.flag("done")?));
    let ((id, done), method, uri) = match body(request, read).await {
        Ok(read) => read,
        Err(answer) => return *answer,
    };
    super::run(&app, &method, &uri, move |app| app.attention.tasks.mark(id, done)).await
}

async fn remove_task(State(app): State<Arc<App>>, request: Request) -> Response<Body> {
    let (id, method, uri) = match body(request, |b| b.required_number("id")).await {
        Ok(read) => read,
        Err(answer) => return *answer,
    };
    super::run(&app, &method, &uri, move |app| app.attention.tasks.remove(id)).await
}

/// Every account's sent threads still with no reply, the longest wait first.
async fn waiting_on_others(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, |app| app.attention.follow_ups.waiting_on_others()).await
}

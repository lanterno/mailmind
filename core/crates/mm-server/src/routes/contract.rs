//! The contract over HTTP (`mm_app`, #90), for the page, and for the apps in their own process (`mm_host::Host::ask`):
//! the lists held as views (`views`) and the commands (`commands`).
//!
//! A call's body is what it asks as the contract's type writes it, read by that type alone: a name it doesn't know, or
//! one missing, is the `bad request`. Its answer is the contract's type too, and a refusal the problem document every
//! route answers. `api/openapi.json` names the types and leaves what is in them to the contract.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, Response};
use axum::routing::post;
use mm_app::{CloseView, Command, FindRow, HearChange, OpenList, ShowRows};
use mm_kernel::errors::Failure;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::app::App;
use crate::{body, commands, views};

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/view/open", post(open))
        .route("/api/view/show", post(show))
        .route("/api/view/hear", post(hear))
        .route("/api/view/close", post(close))
        .route("/api/view/row", post(row))
        .route("/api/command", post(command))
}

/// A list opened as a view (`OpenList`, answered `OpenedList`).
async fn open(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    call(app, request, |app, asked: OpenList| app.views.open(app, asked)).await
}

/// Other rows of a view shown (`ShowRows`, answered `ViewAnswer`).
async fn show(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    call(app, request, |app, asked: ShowRows| app.views.show(asked)).await
}

/// A view whose list the event stream says may have changed (`HearChange`, answered `ViewAnswer`).
async fn hear(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    call(app, request, |app, asked: HearChange| app.views.hear(app, asked)).await
}

/// A view its shell no longer shows (`CloseView`, answered null).
async fn close(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    call(app, request, |app, asked: CloseView| app.views.close(asked)).await
}

/// One message's row (`FindRow`, answered `MessageRow`).
async fn row(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    call(app, request, |app, asked: FindRow| views::find_row(app, asked)).await
}

/// A change to a person's mail (`Command`, answered `CommandDone`).
async fn command(State(app): State<Arc<App>>, request: Request<Body>) -> Response<Body> {
    call(app, request, |app, asked: Command| commands::run(app, asked)).await
}

/// `work`'s answer to what the request asks, run on the blocking pool as every route's is.
async fn call<Q: DeserializeOwned + Send + 'static, A: Serialize>(
    app: Arc<App>,
    request: Request<Body>,
    work: impl FnOnce(&Arc<App>, Q) -> Result<A, Failure> + Send + 'static,
) -> Response<Body> {
    let (method, uri) = (request.method().clone(), request.uri().clone());
    let asked: Q = match body::typed(request).await {
        Ok(asked) => asked,
        Err(unread) => return unread.answer(),
    };
    super::answered(&app, &method, &uri, move |app| work(app, asked)).await
}

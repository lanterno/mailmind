//! The tray of what hasn't reached a mail server: each change waiting or given up on, and how many of each. What a
//! person does about one is a command (`commands`).

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Response, Uri};
use axum::routing::get;

use crate::app::App;

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route("/api/pending", get(pending))
}

async fn pending(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, |app| Ok(app.commands.list_open(100)?)).await
}

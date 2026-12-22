//! Tidy's route: the newest run a person can still take back, which an `undo` of its group does.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Response, Uri};
use axum::routing::get;
use mm_mailbox::tidy;

use crate::app::App;

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route("/api/tidy", get(latest))
}

/// The newest run of Tidy that can still be taken back, or no group at all.
async fn latest(State(app): State<Arc<App>>, method: Method, uri: Uri) -> Response<Body> {
    super::run(&app, &method, &uri, |app| Ok(tidy::latest(&app.undo.entries()?))).await
}

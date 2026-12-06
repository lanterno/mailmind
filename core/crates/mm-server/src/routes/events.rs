//! The live event stream: each tab's `Listener` as server-sent events, for as long as the tab stays.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Extensions, HeaderMap, HeaderValue, Method, Response, StatusCode, Uri, header};
use axum::routing::get;
use mm_kernel::errors::{Failure, Fault};

use crate::app::App;
use crate::events::TabStream;
use crate::{answer, perimeter, problem};

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route("/api/events", get(events))
}

/// A tab that reconnects resumes after the Last-Event-ID its EventSource sends (read as Latin-1, as a header is), or
/// gets one resync.
/// Its hello names the edition of the page the request's token is in (`perimeter::token`).
async fn events(
    State(app): State<Arc<App>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response<Body> {
    let last: Option<String> =
        headers.get("last-event-id").map(|id| id.as_bytes().iter().map(|&b| char::from(b)).collect());
    let build = match perimeter::token(&extensions) {
        Ok(token) => {
            let (app, token) = (app.clone(), token.to_owned());
            tokio::task::spawn_blocking(move || app.page.edition(&token)).await.unwrap_or(Err(Fault::new("Panicked")))
        }
        Err(fault) => Err(fault),
    };
    let build = match build {
        Ok(build) => build,
        Err(fault) => return answer::failure(&Failure::Fault(fault), method.as_str(), uri.path()),
    };
    let Some(listener) = app.events.listen(last.as_deref()) else {
        return answer::problem_document(503, &problem::blank(503, "too many listeners"));
    };
    let mut answer = Response::new(Body::from_stream(TabStream::new(listener, &build)));
    *answer.status_mut() = StatusCode::OK;
    let headers = answer.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    // A proxy in front (nginx, the webmail's) would otherwise hold the frames back until its buffer fills.
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    answer
}

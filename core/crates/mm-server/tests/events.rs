//! The live event stream's hub: what a tab's stream sends, how one that reconnects resumes, and when it is told to
//! fetch afresh instead.

#![allow(clippy::unwrap_used)]

mod common;

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use axum::body::Body;
use axum::http::{HeaderValue, Request};
use futures_core::Stream;
use mm_kernel::events::{Events, Topic};
use mm_server::events::{Hub, MAX_LISTENERS, RING, TabStream};
use mm_server::perimeter::Own;
use mm_server::serve::{self, Guard};
use serde_json::json;

/// What the stream has ready now, without waiting: None when it would wait.
fn ready(stream: &mut TabStream) -> Option<String> {
    match Pin::new(stream).poll_next(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(Some(Ok(frames))) => Some(frames),
        Poll::Ready(None) => panic!("the stream ended"),
        Poll::Pending => None,
    }
}

/// The run's part of an id, from a stream's opening.
fn run_of(opening: &str) -> String {
    let id = opening.lines().find_map(|l| l.strip_prefix("id: ")).unwrap();
    id.rsplit_once('-').unwrap().0.to_owned()
}

fn open(hub: &Arc<Hub>, last_event_id: Option<&str>) -> TabStream {
    TabStream::new(hub.listen(last_event_id).unwrap(), "b1")
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap()
}

#[test]
fn a_stream_opens_with_its_position_and_the_build_then_waits() {
    let runtime = runtime();
    let _entered = runtime.enter();
    let hub = Arc::new(Hub::new().unwrap());
    let mut tab = open(&hub, None);
    let first = ready(&mut tab).unwrap();
    let run = run_of(&first);
    assert_eq!(
        first,
        format!("retry: 3000\nid: {run}-0\n: connected\n\nevent: hello\ndata: {{\"build\": \"b1\"}}\n\n")
    );
    assert_eq!(ready(&mut tab), None);
}

#[test]
fn every_listener_hears_an_event_numbered_from_one() {
    let runtime = runtime();
    let _entered = runtime.enter();
    let hub = Arc::new(Hub::new().unwrap());
    let (mut one, mut two) = (open(&hub, None), open(&hub, None));
    let run = run_of(&ready(&mut one).unwrap());
    ready(&mut two).unwrap();
    hub.publish(Topic::Mute, json!({"account": "ada@example.test"}));
    hub.publish(Topic::Outbox, json!(["not an object"]));
    let said = format!(
        "id: {run}-1\nevent: mute\ndata: {{\"account\": \"ada@example.test\"}}\n\nid: {run}-2\nevent: outbox\ndata: {{}}\n\n"
    );
    assert_eq!(ready(&mut one).unwrap(), said);
    assert_eq!(ready(&mut two).unwrap(), said);
    assert_eq!(ready(&mut one), None);
}

#[test]
fn the_high_water_mark_is_the_id_of_the_last_event_a_stream_sent() {
    let runtime = runtime();
    let _entered = runtime.enter();
    let hub = Arc::new(Hub::new().unwrap());
    let mut tab = open(&hub, None);
    let run = run_of(&ready(&mut tab).unwrap());
    assert_eq!(hub.high_water(), format!("{run}-0"), "nothing published yet");
    hub.publish(Topic::Mute, json!({}));
    hub.publish(Topic::Outbox, json!({}));
    assert_eq!(hub.high_water(), format!("{run}-2"));
    let sent = ready(&mut tab).unwrap();
    let last = sent.lines().filter_map(|l| l.strip_prefix("id: ")).next_back().unwrap();
    assert_eq!(last, hub.high_water(), "a tab that applied what it was sent is at the mark");
    for _ in 0..RING + 3 {
        hub.publish(Topic::Mute, json!({}));
    }
    assert_eq!(hub.high_water(), format!("{run}-{}", RING + 5), "the mark counts past what the ring keeps");
}

#[test]
fn a_tab_that_reconnects_resumes_right_after_the_last_event_it_saw() {
    let runtime = runtime();
    let _entered = runtime.enter();
    let hub = Arc::new(Hub::new().unwrap());
    hub.publish(Topic::SyncDone, json!({}));
    let mut tab = open(&hub, None);
    let run = run_of(&ready(&mut tab).unwrap());
    drop(tab);
    hub.publish(Topic::NewMail, json!({}));
    hub.publish(Topic::Mute, json!({}));
    let mut back = open(&hub, Some(&format!(" {run}-1 ")));
    ready(&mut back).unwrap();
    let frames = ready(&mut back).unwrap();
    assert_eq!(frames.matches("event: ").collect::<Vec<_>>().len(), 2);
    assert!(frames.starts_with(&format!("id: {run}-2\nevent: new-mail\n")));
}

#[test]
fn a_tab_from_before_a_restart_or_too_far_behind_is_told_to_fetch_afresh() {
    let runtime = runtime();
    let _entered = runtime.enter();
    let hub = Arc::new(Hub::new().unwrap());
    let mut earlier = open(&hub, Some("0badf00d-3"));
    let run = run_of(&ready(&mut earlier).unwrap());
    assert_eq!(ready(&mut earlier).unwrap(), format!("id: {run}-0\nevent: resync\ndata: {{}}\n\n"));
    assert_eq!(ready(&mut earlier), None);

    let mut behind = open(&hub, None);
    ready(&mut behind).unwrap();
    for _ in 0..RING + 2 {
        hub.publish(Topic::FlagsChanged, json!({}));
    }
    let last = RING + 2;
    assert_eq!(ready(&mut behind).unwrap(), format!("id: {run}-{last}\nevent: resync\ndata: {{}}\n\n"));
    for gone in ["", "x", &format!("{run}-"), &format!("{run}-1"), &format!("{run}-999999")] {
        let mut tab = open(&hub, Some(gone));
        ready(&mut tab).unwrap();
        let next = ready(&mut tab);
        assert!(gone.is_empty() == next.is_none(), "{gone:?}: {next:?}");
    }
}

#[test]
fn no_more_than_eight_streams_are_open_at_once() {
    let hub = Arc::new(Hub::new().unwrap());
    let mut open: Vec<_> = (0..MAX_LISTENERS).map(|_| hub.listen(None).unwrap()).collect();
    assert!(hub.listen(None).is_none());
    assert_eq!(hub.listening(), MAX_LISTENERS);
    open.pop();
    assert!(hub.listen(None).is_some());
}

#[test]
fn a_streams_hello_names_the_edition_of_the_page_its_guard_gave() {
    let (app, _home) = common::assembled::assembled(8721);
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let own = Own::loopback(8721);
    let hello = |token: Option<&str>| {
        let mut asked = Request::builder().uri("/api/events").body(Body::empty()).unwrap();
        asked.headers_mut().insert("host", HeaderValue::from_static("127.0.0.1:8721"));
        asked.headers_mut().insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        let routes = mm_server::routes::router(app.clone());
        runtime.block_on(async {
            let answered = match token {
                Some(csrf) => serve::answer_with(&app, routes, asked, Guard { own: &own, csrf }).await,
                None => serve::answer(&app, routes, asked).await,
            };
            assert_eq!(answered.status(), 200);
            let mut frames = answered.into_body().into_data_stream();
            let first = std::future::poll_fn(|cx| Pin::new(&mut frames).poll_next(cx)).await.unwrap().unwrap();
            String::from_utf8(first.to_vec()).unwrap()
        })
    };
    let said = |token: &str| format!("data: {{\"build\": \"{}\"}}", app.page.edition(token).unwrap());
    let theirs = hello(Some("a-session-token"));
    assert!(theirs.contains(&said("a-session-token")), "{theirs}");
    assert!(!theirs.contains(&said(&app.csrf)), "{theirs}");
    let the_runs = hello(None);
    assert!(the_runs.contains(&said(&app.csrf)), "{the_runs}");
}

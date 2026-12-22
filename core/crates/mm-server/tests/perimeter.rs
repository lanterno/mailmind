//! The perimeter's checks, each on its own; then a guard as `serve` applies it, and the token it hands the routes.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Request, Response};
use common::assembled::assembled;
use mm_server::perimeter::{self, Own, Refusal};
use mm_server::serve::{self, Guard};
use tower_service::Service;

const PORT: u16 = 8721;
const OWN: &str = "127.0.0.1:8721";
const TOKEN: &str = "the-token";

/// The names of a server on this machine at `PORT`.
fn own() -> Own {
    Own::loopback(PORT)
}

fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (name, value) in pairs {
        map.append(
            HeaderName::from_bytes(name.as_bytes()).unwrap(),
            HeaderValue::from_bytes(value.as_bytes()).unwrap(),
        );
    }
    map
}

/// What the page's own fetch sends, and on a POST its Origin.
fn page() -> Vec<(&'static str, &'static str)> {
    vec![("Host", OWN), ("Sec-Fetch-Site", "same-origin")]
}

fn posted() -> Vec<(&'static str, &'static str)> {
    let mut sent = page();
    sent.push(("Origin", "http://127.0.0.1:8721"));
    sent
}

fn refused(error: &'static str) -> Option<Refusal> {
    Some(Refusal { status: 403, error })
}

#[test]
fn this_servers_own_host_passes_in_any_case() {
    for host in [OWN, "localhost:8721", "LOCALHOST:8721"] {
        assert_eq!(perimeter::refuse_host(&headers(&[("Host", host)]), &own()), None, "{host}");
        let origin = format!("http://{}", host.to_lowercase());
        assert_eq!(perimeter::refuse_host(&headers(&[("Host", host), ("Origin", &origin)]), &own()), None);
    }
    assert_eq!(
        perimeter::refuse_host(&headers(&[("Host", OWN), ("Origin", "")]), &own()),
        None,
        "an empty Origin is none"
    );
}

#[test]
fn any_other_host_or_origin_is_refused() {
    let cases: [&[(&str, &str)]; 7] = [
        &[],
        &[("Host", "rebound.example.test")],
        &[("Host", "127.0.0.1:9999")],
        &[("Host", "127.0.0.1")],
        &[("Host", OWN), ("Origin", "http://rebound.example.test")],
        &[("Host", OWN), ("Origin", "https://127.0.0.1:8721")],
        &[("Host", OWN), ("Origin", "null")],
    ];
    for sent in cases {
        assert_eq!(perimeter::refuse_host(&headers(sent), &own()), refused("bad host/origin"), "{sent:?}");
    }
}

#[test]
fn only_the_pages_own_requests_reach_the_api() {
    for site in ["same-origin", "SAME-ORIGIN"] {
        assert_eq!(perimeter::refuse_cross_site(&headers(&[("Sec-Fetch-Site", site)]), "/api/digest"), None);
    }
    for sent in [&[][..], &[("Sec-Fetch-Site", "none")][..]] {
        assert_eq!(
            perimeter::refuse_cross_site(&headers(sent), "/api/digest"),
            refused("same-origin request required")
        );
        assert!(perimeter::refuse_cross_site(&headers(sent), "/api").is_some());
    }
    for site in ["cross-site", "same-site"] {
        assert_eq!(
            perimeter::refuse_cross_site(&headers(&[("Sec-Fetch-Site", site)]), "/api/x"),
            refused("cross-site request")
        );
    }
}

#[test]
fn the_page_opens_from_a_typed_url_or_another_sites_link_but_no_other_way() {
    for sent in [&[][..], &[("Sec-Fetch-Site", "none")][..], &[("Sec-Fetch-Site", "same-origin")][..]] {
        assert_eq!(perimeter::refuse_cross_site(&headers(sent), "/"), None);
        assert_eq!(perimeter::refuse_cross_site(&headers(sent), "/apical"), None, "not under /api/");
    }
    let visit = [("Sec-Fetch-Site", "cross-site"), ("Sec-Fetch-Mode", "navigate"), ("Sec-Fetch-Dest", "document")];
    assert_eq!(perimeter::refuse_cross_site(&headers(&visit), "/"), None);
    assert_eq!(perimeter::refuse_cross_site(&headers(&visit), "/m/x"), refused("cross-site request"));
    let framed = [("Sec-Fetch-Site", "cross-site"), ("Sec-Fetch-Mode", "navigate"), ("Sec-Fetch-Dest", "iframe")];
    assert_eq!(perimeter::refuse_cross_site(&headers(&framed), "/"), refused("cross-site request"));
}

#[test]
fn a_body_is_judged_by_its_declared_length() {
    let cases = [
        (None, false),
        (Some(""), false),
        (Some("0"), false),
        (Some("1000"), false),
        (Some("1001"), true),
        (Some("-1"), true),
        (Some("-0"), false),
        (Some("lots"), true),
        (Some("99999999999999999999999999999999999999999"), true),
    ];
    for (length, is_refused) in cases {
        let sent = headers(&length.map(|l| vec![("Content-Length", l)]).unwrap_or_default());
        let want = is_refused.then_some(Refusal { status: 413, error: "payload too large" });
        assert_eq!(perimeter::refuse_body(&sent, 1000), want, "{length:?}");
    }
}

#[test]
fn a_post_needs_the_host_then_the_token_then_the_origin() {
    let mut ok = posted();
    ok.push(("X-CSRF-Token", TOKEN));
    assert_eq!(perimeter::refuse_mutation("/api/command", &headers(&ok), &own(), TOKEN), None);
    let rebound = headers(&[("Host", "evil.example.test"), ("X-CSRF-Token", "nope")]);
    assert_eq!(perimeter::refuse_mutation("/api/command", &rebound, &own(), TOKEN), refused("bad host/origin"));
    let unmarked = headers(&[("Host", OWN), ("X-CSRF-Token", TOKEN)]);
    assert_eq!(
        perimeter::refuse_mutation("/api/command", &unmarked, &own(), TOKEN),
        refused("same-origin request required")
    );
    for token in [None, Some("nope"), Some("the-tokenx"), Some("the-toke"), Some("")] {
        let mut sent = posted();
        sent.extend(token.map(|t| ("X-CSRF-Token", t)));
        assert_eq!(
            perimeter::refuse_mutation("/api/command", &headers(&sent), &own(), TOKEN),
            refused("bad or missing CSRF token"),
            "{token:?}"
        );
    }
    let mut no_origin = page();
    no_origin.push(("X-CSRF-Token", TOKEN));
    assert_eq!(
        perimeter::refuse_mutation("/api/send", &headers(&no_origin), &own(), TOKEN),
        refused("origin required")
    );
}

#[test]
fn a_token_that_isnt_ascii_is_wrong_like_any_other() {
    let mut sent = headers(&posted());
    sent.insert("x-csrf-token", HeaderValue::from_bytes(b"t\xe9st").unwrap());
    assert_eq!(perimeter::refuse_mutation("/api/command", &sent, &own(), TOKEN), refused("bad or missing CSRF token"));
    assert!(!perimeter::token_matches(&sent, "t\u{e9}st"), "a token is its bytes as sent, never decoded");
}

#[test]
fn a_post_is_judged_by_its_size_before_its_guards_and_a_get_by_its_host_first() {
    let big = headers(&[("Host", "evil.example.test"), ("Content-Length", "1001")]);
    assert_eq!(perimeter::refuse_post("/api/command", &big, &own(), TOKEN, 1000).map(|r| r.status), Some(413));
    let rebound = headers(&[("Host", "evil.example.test")]);
    assert_eq!(perimeter::refuse_post("/api/command", &rebound, &own(), TOKEN, 1000).map(|r| r.status), Some(403));
    let both = headers(&[("Host", "evil.example.test"), ("Sec-Fetch-Site", "cross-site")]);
    assert_eq!(perimeter::refuse_get("/api/digest", &both, &own()), refused("bad host/origin"));
    let cross = headers(&[("Host", OWN), ("Sec-Fetch-Site", "cross-site")]);
    assert_eq!(perimeter::refuse_get("/api/digest", &cross, &own()), refused("cross-site request"));
}

#[test]
fn every_answer_says_what_its_body_is_and_no_cache_keeps_the_apis() {
    let names = |path| perimeter::answer_headers(path).iter().map(|(n, _)| *n).collect::<Vec<_>>();
    assert!(!names("/").contains(&"cache-control"));
    assert!(names("/api/folders").contains(&"cache-control") && names("/api").contains(&"cache-control"));
    let mut set = HeaderMap::new();
    set.insert("x-frame-options", HeaderValue::from_static("SAMEORIGIN"));
    perimeter::add_answer_headers(&mut set, "/api/x", false);
    assert_eq!(set["x-frame-options"], "SAMEORIGIN", "a header the answer set is its own");
    assert_eq!(set["x-content-type-options"], "nosniff");
    assert_eq!(set["cache-control"], "no-store");
    assert_eq!(set.len(), 7);
}

#[test]
fn the_page_keeps_its_policy_word_for_word() {
    assert_eq!(
        perimeter::page_policy(),
        "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src data:; font-src 'self'; \
         connect-src 'self'; frame-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; \
         object-src 'none'"
    );
}

#[test]
fn the_webmails_page_lets_a_form_go_only_to_this_server_and_the_provider() {
    assert_eq!(
        perimeter::webmail_page_policy("https://mail.example.test"),
        "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src data:; font-src 'self'; \
         connect-src 'self'; frame-src 'self'; base-uri 'none'; form-action 'self' https://mail.example.test; \
         frame-ancestors 'none'; object-src 'none'"
    );
}

#[test]
fn a_runs_token_is_32_random_bytes_in_url_safe_base64() {
    let (one, two) = (perimeter::new_token().unwrap(), perimeter::new_token().unwrap());
    assert_eq!(one.len(), 43);
    assert!(one.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    assert_ne!(one, two);
}

const PUBLIC: &str = "webmail.example.test";

/// The names of a server on this machine at `PORT`, served by `PUBLIC` over https too.
fn public() -> Own {
    Own::with_public(PORT, perimeter::PublicName::parse(PUBLIC).unwrap())
}

#[test]
fn a_public_name_passes_over_https_alone() {
    let honest = [("Host", PUBLIC), ("Origin", "https://webmail.example.test")];
    assert_eq!(perimeter::refuse_host(&headers(&honest), &public()), None);
    assert_eq!(perimeter::refuse_host(&headers(&[("Host", "WebMail.Example.Test")]), &public()), None);
    assert!(public().by_public_name(&headers(&honest)));
    let cases: [&[(&str, &str)]; 10] = [
        &[("Host", PUBLIC), ("Origin", "http://webmail.example.test")],
        &[("Host", "webmail.example.test:8721")],
        &[("Host", PUBLIC), ("Origin", "https://webmail.example.test:8721")],
        &[("Host", "webmail.example.test.")],
        &[("Host", "other.example.test")],
        &[("Host", "mail.webmail.example.test")],
        &[("Host", "rebound.example.test"), ("Origin", "https://webmail.example.test")],
        &[("Host", PUBLIC), ("Origin", "https://rebound.example.test")],
        // A page by one name never speaks for the other.
        &[("Host", PUBLIC), ("Origin", "http://127.0.0.1:8721")],
        &[("Host", OWN), ("Origin", "https://webmail.example.test")],
    ];
    for sent in cases {
        assert_eq!(perimeter::refuse_host(&headers(sent), &public()), refused("bad host/origin"), "{sent:?}");
    }
    // Loopback still passes, and isn't the public name.
    let loopback = [("Host", OWN), ("Origin", "http://127.0.0.1:8721")];
    assert_eq!(perimeter::refuse_host(&headers(&loopback), &public()), None);
    assert!(!public().by_public_name(&headers(&loopback)));
    // A POST by the public name needs its https Origin.
    let mut post = vec![("Host", PUBLIC), ("Sec-Fetch-Site", "same-origin"), ("X-CSRF-Token", TOKEN)];
    assert_eq!(
        perimeter::refuse_mutation("/api/command", &headers(&post), &public(), TOKEN),
        refused("origin required")
    );
    post.push(("Origin", "https://webmail.example.test"));
    assert_eq!(perimeter::refuse_mutation("/api/command", &headers(&post), &public(), TOKEN), None);
}

#[test]
fn a_public_name_on_a_port_of_its_own_is_named_with_it() {
    let own = Own::with_public(PORT, perimeter::PublicName::parse("webmail.example.test:8443").unwrap());
    let honest = [("Host", "webmail.example.test:8443"), ("Origin", "https://webmail.example.test:8443")];
    assert_eq!(perimeter::refuse_host(&headers(&honest), &own), None);
    assert_eq!(perimeter::refuse_host(&headers(&[("Host", PUBLIC)]), &own), refused("bad host/origin"));
}

#[test]
fn without_a_public_name_that_name_is_refused() {
    for sent in [
        &[("Host", PUBLIC)][..],
        &[("Host", PUBLIC), ("Origin", "https://webmail.example.test")][..],
        &[("Host", OWN), ("Origin", "https://webmail.example.test")][..],
    ] {
        assert_eq!(perimeter::refuse_host(&headers(sent), &own()), refused("bad host/origin"), "{sent:?}");
    }
    assert!(!own().by_public_name(&headers(&[("Host", PUBLIC)])));
}

#[test]
fn hsts_and_no_store_go_only_with_the_public_name() {
    let added = |path: &str, by_public_name: bool| {
        let mut set = HeaderMap::new();
        perimeter::add_answer_headers(&mut set, path, by_public_name);
        set
    };
    for path in ["/", "/api/folders", "/assets/app.js"] {
        assert!(!added(path, false).contains_key("strict-transport-security"), "{path}");
        assert_eq!(added(path, true)["strict-transport-security"], "max-age=31536000", "{path}");
    }
    assert!(!added("/", false).contains_key("cache-control"));
    assert_eq!(added("/", true)["cache-control"], "no-store");
    assert!(!added("/assets/app.js", true).contains_key("cache-control"), "the page's files are the same for all");
    assert_eq!(added("/api/folders", true)["cache-control"], "no-store");
    // A route's own cache-control stays its own.
    let mut set = HeaderMap::new();
    set.insert("cache-control", HeaderValue::from_static("no-cache"));
    perimeter::add_answer_headers(&mut set, "/", true);
    assert_eq!(set["cache-control"], "no-cache");
}

#[test]
fn a_public_name_is_read_strictly() {
    let taken = [
        ("webmail.example.test", "webmail.example.test"),
        ("WebMail.Example.TEST", "webmail.example.test"),
        ("webmail.example.test:443", "webmail.example.test"),
        ("webmail.example.test:8443", "webmail.example.test:8443"),
        ("mail-1.example.test", "mail-1.example.test"),
        ("a.b.c.example.test", "a.b.c.example.test"),
    ];
    for (given, authority) in taken {
        let name = perimeter::PublicName::parse(given).unwrap();
        assert_eq!(name.authority(), authority, "{given}");
        assert_eq!(name.origin(), format!("https://{authority}"), "{given}");
    }
    let long_label = format!("{}.example.test", "a".repeat(64));
    let too_long = format!("{}example.test", "abcdefghi.".repeat(25));
    let refused = [
        "",
        "https://webmail.example.test",
        "http://webmail.example.test",
        "webmail.example.test/",
        "webmail.example.test/inbox",
        "webmail.example.test?x",
        "person@webmail.example.test",
        "webmail.example.test.",
        "*.example.test",
        "webmail",
        "localhost",
        "webmail.localhost",
        "127.0.0.1",
        "10.0.0.1:443",
        "[::1]",
        "::1",
        "1.2.3.400",
        "webm\u{e4}il.example.test",
        "web mail.example.test",
        "web_mail.example.test",
        "-webmail.example.test",
        "webmail-.example.test",
        "webmail..example.test",
        ".example.test",
        "webmail.example.test:",
        "webmail.example.test:0",
        "webmail.example.test:0443",
        "webmail.example.test:+443",
        "webmail.example.test:65536",
        "webmail.example.test:https",
        "webmail.example.test:443:443",
        long_label.as_str(),
        too_long.as_str(),
    ];
    for given in refused {
        assert!(perimeter::PublicName::parse(given).is_err(), "{given:?} was taken");
    }
}

/// A request of `method` on `path` with `pairs` for its headers.
fn request(method: &str, path: &str, pairs: &[(&str, &str)]) -> Request<Body> {
    let mut request = Request::builder().method(method).uri(path).body(Body::empty()).unwrap();
    *request.headers_mut() = headers(pairs);
    request
}

/// An answer's status and its body as text.
fn whole(response: Response<Body>) -> (u16, String) {
    let status = response.status().as_u16();
    let body = runtime().block_on(axum::body::to_bytes(response.into_body(), 1 << 20)).unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap()
}

#[test]
fn a_session_guard_checks_its_own_token_and_never_the_apps() {
    let (app, _home) = assembled(PORT);
    let runtime = runtime();
    let own = own();
    let guard = Guard { own: &own, csrf: TOKEN };
    let routes = mm_server::routes::router(app.clone());
    let posting = |token: &str| {
        let mut sent = posted();
        sent.push(("X-CSRF-Token", token));
        let asked = request("POST", "/api/no-such-route", &sent);
        whole(runtime.block_on(serve::answer_with(&app, routes.clone(), asked, guard)))
    };
    let (status, body) = posting(&app.csrf);
    assert_eq!(status, 403);
    assert!(body.contains("bad or missing CSRF token"), "{body}");
    // The session's own token passes the perimeter, to the route (none here).
    assert_eq!(posting(TOKEN).0, 404);
    // And through `answer`, the App's own still guards, as before.
    let mut sent = posted();
    sent.push(("X-CSRF-Token", TOKEN));
    let asked = request("POST", "/api/no-such-route", &sent);
    assert_eq!(whole(runtime.block_on(serve::answer(&app, routes.clone(), asked))).0, 403);
}

#[test]
fn the_page_carries_the_token_its_guard_names() {
    let (app, _home) = assembled(PORT);
    let runtime = runtime();
    let routes = mm_server::routes::router(app.clone());
    let own = own();
    let asked = request("GET", "/", &[("Host", OWN)]);
    let guard = Guard { own: &own, csrf: TOKEN };
    let (status, page) = whole(runtime.block_on(serve::answer_with(&app, routes.clone(), asked, guard)));
    assert_eq!(status, 200);
    assert!(page.starts_with(&format!("<meta name=\"csrf\" content=\"{TOKEN}\">")), "{page}");
    assert!(page.contains(&app.page.edition(TOKEN).unwrap()), "{page}");
    let asked = request("GET", "/", &[("Host", OWN)]);
    let (_, page) = whole(runtime.block_on(serve::answer(&app, routes.clone(), asked)));
    assert!(page.starts_with(&format!("<meta name=\"csrf\" content=\"{}\">", app.csrf)), "{page}");
    // By a public name, a session's guard that names it lets the page through, with no sign-in asked; the App's own
    // names none, so `answer` refuses that Host.
    let public = public();
    let by_name = [("Host", PUBLIC)];
    let guard = Guard { own: &public, csrf: TOKEN };
    let asked = request("GET", "/", &by_name);
    let (status, page) = whole(runtime.block_on(serve::answer_with(&app, routes.clone(), asked, guard)));
    assert_eq!(status, 200);
    assert!(page.starts_with(&format!("<meta name=\"csrf\" content=\"{TOKEN}\">")), "{page}");
    let asked = request("GET", "/", &by_name);
    assert_eq!(whole(runtime.block_on(serve::answer(&app, routes.clone(), asked))).0, 403);
}

#[test]
fn a_request_that_skipped_the_guard_is_refused_by_the_routes_that_read_its_token() {
    let (app, _home) = assembled(PORT);
    let runtime = runtime();
    for path in ["/", "/p/abc", "/api/events", "/api/ai/draft-ahead?key=1"] {
        let mut routes = mm_server::routes::router(app.clone());
        let asked = request("GET", path, &[("Host", OWN), ("Sec-Fetch-Site", "same-origin")]);
        let answered = runtime.block_on(routes.call(asked)).unwrap();
        let (status, body) = whole(answered);
        assert_eq!(status, 500, "{path}: {body}");
        assert!(body.contains("request failed"), "{path}: {body}");
        assert!(!body.contains(&app.csrf), "{path}: {body}");
    }
}

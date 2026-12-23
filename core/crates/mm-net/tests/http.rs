//! One HTTP exchange's limits against peers on loopback that send what no well-behaved server would: an attempt's time
//! limit is a deadline for all of it, however the peer trickles its answer in, and an answer runs to 32 MiB at most.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use mm_net::http::{self, Endpoint};
use mm_net::{Lines, Lost};

const HEAD: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n";

/// Seconds a peer trickles at most, so a deadline missed fails its test rather than hanging it.
const GIVES_UP: Duration = Duration::from_secs(10);

/// What a peer does with a connection once it has read the request.
type Answering = Arc<dyn Fn(&mut TcpStream, &AtomicBool) + Send + Sync>;

/// A loopback server that reads each request and answers it with `answering`, then closes the connection; it stops
/// when dropped.
struct Peer {
    url: String,
    stop: Arc<AtomicBool>,
}

impl Peer {
    fn new(answering: Answering) -> Peer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let url = format!("http://127.0.0.1:{}/v1", listener.local_addr().expect("its address").port());
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { return };
                let (answering, stop) = (answering.clone(), stopping.clone());
                std::thread::spawn(move || {
                    let mut asked = Vec::new();
                    let mut chunk = [0u8; 4096];
                    while !asked.windows(4).any(|w| w == b"\r\n\r\n") {
                        match conn.read(&mut chunk) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => asked.extend_from_slice(&chunk[..n]),
                        }
                    }
                    answering(&mut conn, &stop);
                });
            }
        });
        Peer { url, stop }
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Send `head`, then `piece` every fifth of a second until stopped: never idle a second, never done in time.
fn trickling(head: &str, piece: &'static [u8]) -> Answering {
    let head = head.to_owned();
    Arc::new(move |conn: &mut TcpStream, stop: &AtomicBool| {
        if conn.write_all(head.as_bytes()).is_err() {
            return;
        }
        let ends = Instant::now() + GIVES_UP;
        while !stop.load(Ordering::SeqCst) && Instant::now() < ends {
            if conn.write_all(piece).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    })
}

/// Send each of `parts` in turn.
fn sending(parts: Vec<Vec<u8>>) -> Answering {
    Arc::new(move |conn: &mut TcpStream, _: &AtomicBool| {
        for part in &parts {
            let _ = conn.write_all(part);
            std::thread::sleep(Duration::from_millis(20));
        }
    })
}

/// `GET /v1/models` of `peer`, held to `limit`: what came of it, and how long it took.
fn asked(peer: &Peer, limit: Duration) -> (Result<http::Response, Lost>, Duration) {
    let endpoint = Endpoint::parse(&peer.url).expect("a loopback URL");
    let request = http::request("GET", "/v1/models", &endpoint.host_header(), &[("Accept", "application/json")], None);
    let began = Instant::now();
    let answered = endpoint.send(&request, limit);
    (answered, began.elapsed())
}

#[test]
fn an_answer_trickled_in_is_let_go_at_the_deadline() {
    // An answer that ends its connection (HTTP/1.0, `Connection: close`, or no length) reads to the end: the
    // deadline still ends it, and what came by then is no answer.
    let ending = [
        "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n".to_owned(),
        format!("{HEAD}Connection: close\r\n\r\n"),
        format!("{HEAD}\r\n"),
    ];
    let mut peers = vec![
        ("body", trickling(&format!("{HEAD}Content-Length: 100000\r\n\r\n"), b" ")),
        ("head", trickling(HEAD, b"X-Slow: 1\r\n")),
    ];
    peers.extend(ending.iter().map(|head| ("ending", trickling(head, b"x"))));
    for (what, answering) in peers {
        let peer = Peer::new(answering);
        let (answered, took) = asked(&peer, Duration::from_secs(1));
        assert_eq!(answered, Err(Lost("Timeout")), "{what}");
        assert!(took > Duration::from_millis(900) && took < Duration::from_millis(2500), "{what}: {took:?}");
    }
}

/// A stop ends an exchange with a peer that says nothing, and one whose answer says no length: what came of it by then
/// is no answer either.
#[test]
fn an_exchange_that_a_stop_ends_ran_out_of_time() {
    for (what, head, piece) in [("silent", String::new(), &b""[..]), ("ending", format!("{HEAD}\r\n"), b"x")] {
        let (say, asked) = mpsc::channel();
        let answering = trickling(&head, piece);
        let peer = Peer::new(Arc::new(move |conn: &mut TcpStream, stop: &AtomicBool| {
            let _ = say.send(());
            answering(conn, stop);
        }));
        let endpoint = Endpoint::parse(&peer.url).expect("a loopback URL");
        let request = http::request("GET", "/v1/models", &endpoint.host_header(), &[], None);
        let lines = Arc::new(Lines::default());
        let (answered, took) = std::thread::scope(|scope| {
            let asking = scope.spawn(|| endpoint.send_on(&lines, &request, GIVES_UP));
            asked.recv().expect("the request");
            std::thread::sleep(Duration::from_millis(300));
            let cut = Instant::now();
            lines.cut();
            (asking.join().expect("an outcome"), cut.elapsed())
        });
        assert_eq!(answered, Err(Lost("Timeout")), "{what}");
        assert!(took < GIVES_UP / 2, "{what}: {took:?}");
    }
}

#[test]
fn an_answer_whole_within_the_deadline_is_read() {
    let body = br#"{"data": [{"id": "llama3.3"}]}"#;
    let head = format!("{HEAD}Content-Length: {}\r\n\r\n", body.len());
    let peer = Peer::new(sending(vec![head.into_bytes(), body[..10].to_vec(), body[10..].to_vec()]));
    let (answered, _) = asked(&peer, Duration::from_secs(1));
    let answered = answered.expect("an answer");
    assert_eq!((answered.status, answered.body.as_slice()), (200, &body[..]));
}

#[test]
fn an_answer_that_says_it_is_longer_than_the_most_is_read_no_further() {
    let peer = Peer::new(sending(vec![format!("{HEAD}Content-Length: {}\r\n\r\n", (32 << 20) + 1).into_bytes()]));
    let (answered, took) = asked(&peer, Duration::from_secs(1));
    assert_eq!(answered, Err(Lost("ResponseTooLarge")));
    assert!(took < Duration::from_millis(900), "{took:?}");
}

#[test]
fn nothing_listening_is_a_refused_connection_at_once() {
    let port = TcpListener::bind("127.0.0.1:0").expect("a port").local_addr().expect("its address").port();
    let endpoint = Endpoint::parse(&format!("http://127.0.0.1:{port}")).expect("a loopback URL");
    let request = http::request("GET", "/", &endpoint.host_header(), &[], None);
    assert_eq!(endpoint.send(&request, Duration::from_secs(1)), Err(Lost("ConnectionRefused")));
}

/// A 429 that says to wait `headers`.
fn rate_limited(headers: &[(&str, &str)]) -> http::Response {
    let headers = headers.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
    http::Response { status: 429, headers, body: Vec::new() }
}

#[test]
fn a_rate_limit_waits_what_it_says_up_to_a_minute_and_else_a_little_longer_each_try() {
    let wait = |headers: &[(&str, &str)], retried| http::backoff(Some(&rate_limited(headers)), retried);
    assert_eq!(wait(&[("retry-after", "7")], 0), Duration::from_secs(7));
    assert_eq!(wait(&[("retry-after-ms", "250"), ("retry-after", "7")], 0), Duration::from_millis(250));
    assert_eq!(wait(&[("retry-after", "60")], 0), Duration::from_secs(60));
    // An hour, a date or words are no wait to hold a person to: the call waits as it would with none said.
    for said in ["3600", "Wed, 18 Nov 2026 12:00:00 GMT", "soon", "-1", "NaN"] {
        assert_eq!(wait(&[("retry-after", said)], 0), Duration::from_millis(500), "{said}");
        assert_eq!(wait(&[("retry-after", said)], 1), Duration::from_secs(1), "{said}");
    }
    assert_eq!(http::backoff(None, 2), Duration::from_secs(2));
    assert_eq!(http::backoff(None, 30), Duration::from_secs(8), "never longer than eight seconds");
}

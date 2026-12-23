//! Connections held so that a stop may end them (`Lines`), each from another thread than the one that waits on it.
//! Loopback only.

#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mm_net::{Line, Lines, Lost};
use socket2::{Domain, Socket, Type};

const LONG: Duration = Duration::from_secs(20);

/// A connection held in `lines` to a server that says nothing, and the server's end of it.
fn connected(lines: &Arc<Lines>) -> (TcpStream, Line, TcpStream) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let (tcp, line) = lines.connect("127.0.0.1", server.local_addr().unwrap().port(), LONG).unwrap();
    (tcp, line, server.accept().unwrap().0)
}

/// What a read on it comes to: how many bytes, none once it has ended. One that nothing ends isn't one that ended.
fn read(tcp: &mut TcpStream) -> usize {
    tcp.read(&mut [0; 8]).unwrap_or_else(|error| {
        assert!(!mm_net::timed_out(&error), "it waited its whole time out");
        0
    })
}

#[test]
fn a_cut_ends_every_wait_and_no_connection_is_made_after() {
    let lines = Arc::new(Lines::default());
    let (mut waiting, _line, server) = connected(&lines);
    std::thread::scope(|scope| {
        let heard = scope.spawn(|| read(&mut waiting));
        lines.cut();
        assert_eq!(heard.join().unwrap(), 0);
    });
    let port = server.local_addr().unwrap().port();
    assert_eq!(lines.connect("127.0.0.1", port, LONG).map(drop), Err(Lost("ConnectionLost")));
    assert_eq!(lines.connect("", port, LONG).map(drop), Err(Lost("ConnectionLost")), "nor is a name looked up");
}

/// The server's queue of connections to take is full and no one takes any, so the next is neither made nor refused, as
/// where a network drops all it is sent.
#[test]
fn a_cut_ends_a_connection_being_made() {
    let server = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    server.bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into()).unwrap();
    server.listen(1).unwrap();
    let port = server.local_addr().unwrap().as_socket().unwrap().port();
    let mut queued = Vec::new();
    while let Ok(tcp) = mm_net::connect("127.0.0.1", port, Duration::from_millis(100)) {
        queued.push(tcp);
    }
    let lines = Arc::new(Lines::default());
    std::thread::scope(|scope| {
        let making = scope.spawn(|| lines.connect("127.0.0.1", port, LONG).map(drop));
        std::thread::sleep(Duration::from_millis(50));
        let cut = Instant::now();
        lines.cut();
        assert_eq!(making.join().unwrap(), Err(Lost("ConnectionLost")));
        assert!(cut.elapsed() < Duration::from_secs(5), "{:?}", cut.elapsed());
    });
}

#[test]
fn a_cut_ends_the_wait_for_another_try() {
    let lines = Lines::default();
    assert!(lines.wait(Duration::from_millis(1)));
    std::thread::scope(|scope| {
        let waited = scope.spawn(|| lines.wait(LONG));
        std::thread::sleep(Duration::from_millis(50));
        let cut = Instant::now();
        lines.cut();
        assert!(!waited.join().unwrap());
        assert!(!lines.wait(LONG), "nor is there one after");
        assert!(cut.elapsed() < Duration::from_secs(5), "{:?}", cut.elapsed());
    });
}

#[test]
fn a_connection_let_go_of_is_no_ones_to_cut() {
    let lines = Arc::new(Lines::default());
    let (mut tcp, line, mut server) = connected(&lines);
    drop(line);
    lines.cut();
    server.write_all(b"hello").unwrap();
    assert_eq!(read(&mut tcp), 5);
}

//! A connection as `connect` makes it. Loopback only.

#![allow(clippy::unwrap_used)]

use std::net::TcpListener;
use std::time::Duration;

#[test]
fn what_is_written_goes_out_at_once_and_waits_no_longer_than_asked() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let tcp = mm_net::connect("127.0.0.1", port, Duration::from_secs(7)).unwrap();
    assert!(tcp.nodelay().unwrap(), "a command's second part would wait for the server to acknowledge its first");
    assert_eq!(tcp.read_timeout().unwrap(), Some(Duration::from_secs(7)));
    assert_eq!(tcp.write_timeout().unwrap(), Some(Duration::from_secs(7)));
}

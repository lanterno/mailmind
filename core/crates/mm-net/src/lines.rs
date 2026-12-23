//! The connections a stop may end, each from another thread than the one that waits on it.
//!
//! A server that says nothing holds a connection's thread for as long as an answer may take, a minute, and what stops
//! would wait it out. So a connection is held here from before its server takes it until it closes. One whose end has
//! to be heard isn't: the outbox's, whose message may have gone, and the one a batch is sent to Claude on.

use std::collections::HashMap;
use std::net::TcpStream;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::{Interrupter, Lost, connect_held, lost};

/// What a connection that was cut is called, by whoever waited on it or was to make it.
const CUT: Lost = Lost("ConnectionLost");

/// The connections open now, but for those no one held.
#[derive(Debug, Default)]
pub struct Lines {
    open: Mutex<Open>,
    /// Told as they are cut.
    ended: Condvar,
}

#[derive(Debug, Default)]
struct Open {
    /// They were cut, and no other is made.
    cut: bool,
    /// The last connection's number.
    last: u64,
    held: HashMap<u64, Interrupter>,
}

/// One connection held, for as long as this lasts.
#[derive(Debug)]
pub struct Line {
    of: Arc<Lines>,
    number: u64,
}

impl Lines {
    fn open(&self) -> MutexGuard<'_, Open> {
        // Each change under it is whole by the time it is let go.
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `CUT` once they were.
    fn uncut(&self) -> Result<(), Lost> {
        if self.open().cut { Err(CUT) } else { Ok(()) }
    }

    /// A connection as `mm_net::connect` makes one, held.
    pub fn connect(self: &Arc<Self>, host: &str, port: u16, timeout: Duration) -> Result<(TcpStream, Line), Lost> {
        self.connected(host, port, || Ok(timeout))
    }

    /// The same made by `deadline`: every read and write is limited to what is left once it connects, and with nothing
    /// left it is a `Timeout`.
    pub fn connect_by(self: &Arc<Self>, host: &str, port: u16, deadline: Instant) -> Result<(TcpStream, Line), Lost> {
        self.connected(host, port, || match deadline.saturating_duration_since(Instant::now()) {
            Duration::ZERO => Err(Lost("Timeout")),
            left => Ok(left),
        })
    }

    fn connected(
        self: &Arc<Self>,
        host: &str,
        port: u16,
        limit: impl Fn() -> Result<Duration, Lost>,
    ) -> Result<(TcpStream, Line), Lost> {
        // Nothing ends a name's lookup, so none begins after a cut.
        self.uncut()?;
        let made = connect_held(host, port, limit, |tcp| self.hold(tcp))?;
        // One cut just before it asked for its connection got it all the same.
        self.uncut()?;
        Ok(made)
    }

    fn hold(self: &Arc<Self>, tcp: &TcpStream) -> Result<Line, Lost> {
        let interrupter = Interrupter::of(tcp).map_err(|e| lost(&e))?;
        let mut open = self.open();
        if open.cut {
            return Err(CUT);
        }
        open.last += 1;
        let number = open.last;
        open.held.insert(number, interrupter);
        Ok(Line { of: self.clone(), number })
    }

    /// End every connection held now, being made or open, and make no other.
    pub fn cut(&self) {
        let mut open = self.open();
        open.cut = true;
        open.held.values().for_each(Interrupter::interrupt);
        self.ended.notify_all();
    }

    /// Wait `time`, as a call does before it tries again: whether it passed, and not once they are cut.
    pub fn wait(&self, time: Duration) -> bool {
        let waited = self.ended.wait_timeout_while(self.open(), time, |open| !open.cut);
        !waited.unwrap_or_else(PoisonError::into_inner).0.cut
    }
}

impl Line {
    /// Whether it was ended here, and not by its server.
    pub fn was_cut(&self) -> bool {
        self.of.open().cut
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.of.open().held.remove(&self.number);
    }
}

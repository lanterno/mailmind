//! Why a send didn't go: the step of the conversation that failed, a message that went out unanswered (`Unanswered`),
//! whether the server refuses for good (`permanent`) and the fixed words for each (`said`). An error holds a server's
//! codes, never its words, an address or a password.

use std::fmt;

use mm_net::Lost;

/// Why a send didn't go, by the step of the conversation that failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The envelope named no one, so nothing was sent.
    NoRecipients,
    /// `Outside` refused the host, so it was never reached.
    Tripped,
    /// The TCP connection didn't go: the host's name didn't resolve, nothing listened, or it timed out.
    Connect(Lost),
    /// TLS didn't start: none for this host, the handshake failed, or the server spoke before it began.
    Tls(Lost),
    /// The server greeted with a code other than 220.
    Greeting(i32),
    /// The connection was lost or closed before the whole message went out, or no answer came to a command.
    Disconnected,
    /// The whole message and its final dot went out and no answer came, so it may have been delivered.
    Unanswered,
    /// AUTH was refused, the last mechanism's code.
    Auth(i32),
    /// MAIL FROM was refused.
    Sender(i32),
    /// Every recipient was refused, or one with 421: each refused one's code.
    Recipients(Vec<i32>),
    /// DATA, or the message after its final dot, was refused.
    Data(i32),
    /// Any other coded answer: STARTTLS refused, or a reply line too long, as 500.
    Response(i32),
    /// A failure with no code: no STARTTLS or AUTH offered, no mechanism spoken here, or AUTH's challenges never
    /// ending.
    Failed,
    /// A value that can't go in a command: a line break in it, or a character outside ASCII.
    Unsendable,
}

impl Error {
    /// Whether the server's answer refuses for good, every code it gave a 5xx. A dropped connection or a timeout had
    /// no answer, and may pass.
    pub fn permanent(&self) -> bool {
        match self {
            Error::Recipients(codes) => refused_for_good(codes),
            Error::Greeting(code)
            | Error::Auth(code)
            | Error::Sender(code)
            | Error::Data(code)
            | Error::Response(code) => refused_for_good(&[*code]),
            _ => false,
        }
    }

    /// The error in fixed words, which never echo a recipient, the banner or AUTH's state.
    pub fn said(&self) -> &'static str {
        match self {
            Error::NoRecipients => "no envelope recipients",
            Error::Auth(_) => "auth failed",
            Error::Sender(_) | Error::Recipients(_) => "recipient refused",
            Error::Data(_) => "rejected by server",
            Error::Unanswered => "connection lost after the message went out",
            Error::Disconnected => "connection lost",
            Error::Greeting(_) => "connection refused",
            Error::Tls(_) => "tls error",
            Error::Connect(Lost(class)) => match *class {
                "ConnectionRefused" => "connection refused",
                "NameNotResolved" => "host not found",
                "Timeout" => "timeout",
                _ => "send failed",
            },
            Error::Tripped | Error::Response(_) | Error::Failed | Error::Unsendable => "send failed",
        }
    }

    /// Whether the whole message went out and no answer came, so it may have been delivered, and sent again it could
    /// reach its recipients twice.
    pub fn unanswered(&self) -> bool {
        matches!(self, Error::Unanswered)
    }

    /// Whether asking again later may help: a connection that didn't go, was lost before the whole message went out,
    /// or was turned away for now. An unanswered message isn't, since sent again it may go twice.
    pub fn unreachable(&self) -> bool {
        match self {
            Error::Connect(_) | Error::Tls(_) | Error::Disconnected => true,
            Error::Greeting(code) => !refused_for_good(&[*code]),
            _ => false,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.said())
    }
}

impl std::error::Error for Error {}

/// Whether a server's answer, one code or one for each recipient, refuses for good, every one of them a 5xx.
fn refused_for_good(codes: &[i32]) -> bool {
    !codes.is_empty() && codes.iter().all(|code| (500..600).contains(code))
}

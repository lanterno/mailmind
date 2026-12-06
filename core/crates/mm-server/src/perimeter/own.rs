//! The names this server answers to: `127.0.0.1` and `localhost` on its port, and a public name when it has one.

/// A name the server is served by from beyond this machine, over https: its authority (`host[:port]`, lowered) and
/// the Origin a page served by it sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicName {
    authority: String,
    origin: String,
}

/// The server's own names, which the Host and Origin checks name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    pub port: u16,
    pub public: Option<PublicName>,
}

impl Own {
    /// The names of a server reached only on this machine, on `port`.
    pub fn loopback(port: u16) -> Own {
        Own { port, public: None }
    }

    /// Whether `host`, lowered, names this server.
    pub fn is_own_host(&self, host: &[u8]) -> bool {
        let port = self.port;
        [format!("127.0.0.1:{port}"), format!("localhost:{port}")].iter().any(|own| own.as_bytes() == host)
            || self.public.as_ref().is_some_and(|name| name.authority.as_bytes() == host)
    }

    /// Whether `origin`, lowered, is one this server's own pages send.
    pub fn is_own_origin(&self, origin: &[u8]) -> bool {
        let port = self.port;
        [format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}")]
            .iter()
            .any(|own| own.as_bytes() == origin)
            || self.public.as_ref().is_some_and(|name| name.origin.as_bytes() == origin)
    }
}

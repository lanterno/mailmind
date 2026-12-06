//! The names this server answers to: `127.0.0.1` and `localhost` on its port, and a public name when it has one.

use axum::http::HeaderMap;

use super::lowered;

/// A name the server is served by from beyond this machine, over https: its authority (`host[:port]`, lowered) and
/// the Origin a page served by it sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicName {
    authority: String,
    origin: String,
}

impl PublicName {
    /// A public name as a person writes it: a host name of two or more labels of letters, digits and hyphens (no label
    /// starting or ending with a hyphen, none longer than 63, the whole at most 253), with a port when it isn't 443.
    /// It is lowered, and `:443` is dropped, since a browser sends none for https's own port. A scheme, a path, a
    /// trailing dot, a wildcard, an IP address, `localhost` and anything not ASCII are refused, saying why but never
    /// echoing what was given.
    pub fn parse(given: &str) -> Result<PublicName, &'static str> {
        if !given.is_ascii() {
            return Err("it isn't ASCII");
        }
        if given.contains("://") {
            return Err("it names a scheme; give the name alone");
        }
        if given.contains(['/', '?', '#', '@']) {
            return Err("it carries more than a name and a port");
        }
        let given = given.to_ascii_lowercase();
        let (host, port) = match given.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (given.as_str(), None),
        };
        let port = match port {
            None => None,
            Some(port) => {
                let canonical = !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && !port.starts_with('0');
                match port.parse::<u16>() {
                    Ok(443) if canonical => None,
                    Ok(number) if canonical => Some(number),
                    _ => return Err("its port isn't a port"),
                }
            }
        };
        if host.contains('*') {
            return Err("it is a wildcard");
        }
        if host.ends_with('.') {
            return Err("it ends with a dot");
        }
        if host.parse::<std::net::Ipv4Addr>().is_ok() || host.contains(['[', ']', ':']) {
            return Err("it is an IP address");
        }
        if host.len() > 253 {
            return Err("it is longer than 253 characters");
        }
        let labels: Vec<&str> = host.split('.').collect();
        if labels.len() < 2 {
            return Err("it is one label; a public name has two or more");
        }
        let ldh = |label: &&str| {
            (1..=63).contains(&label.len())
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        };
        if !labels.iter().all(ldh) {
            return Err("a label isn't letters, digits and hyphens");
        }
        if labels.last().is_some_and(|tld| tld.bytes().all(|b| b.is_ascii_digit())) {
            return Err("it is an IP address");
        }
        if labels.last() == Some(&"localhost") {
            return Err("it is this machine's name");
        }
        let authority = match port {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        let origin = format!("https://{authority}");
        Ok(PublicName { authority, origin })
    }

    /// `host[:port]`, lowered, as a Host header names it.
    pub fn authority(&self) -> &str {
        &self.authority
    }

    /// `https://` and the authority, as a page served by it sends in Origin.
    pub fn origin(&self) -> &str {
        &self.origin
    }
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

    /// The names of a server on this machine at `port` that is served beyond it too, by `public` over https.
    pub fn with_public(port: u16, public: PublicName) -> Own {
        Own { port, public: Some(public) }
    }

    /// Whether the request names this server by its public name in its Host.
    pub fn by_public_name(&self, headers: &HeaderMap) -> bool {
        self.public.as_ref().is_some_and(|name| name.authority.as_bytes() == lowered(headers, "host"))
    }

    fn loopback_hosts(&self) -> [String; 2] {
        let port = self.port;
        [format!("127.0.0.1:{port}"), format!("localhost:{port}")]
    }

    fn loopback_origins(&self) -> [String; 2] {
        let port = self.port;
        [format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}")]
    }

    /// Whether `host`, lowered, names this server.
    pub fn is_own_host(&self, host: &[u8]) -> bool {
        self.loopback_hosts().iter().any(|own| own.as_bytes() == host)
            || self.public.as_ref().is_some_and(|name| name.authority.as_bytes() == host)
    }

    /// Whether `origin`, lowered, is one this server's own pages send.
    pub fn is_own_origin(&self, origin: &[u8]) -> bool {
        self.loopback_origins().iter().any(|own| own.as_bytes() == origin)
            || self.public.as_ref().is_some_and(|name| name.origin.as_bytes() == origin)
    }

    /// Whether `origin`, lowered, is one a page served by `host`, lowered, sends: the public name's https Origin by the
    /// public name, and a loopback one by a loopback name. A page by one name never speaks for the other.
    pub fn is_origin_of(&self, host: &[u8], origin: &[u8]) -> bool {
        match &self.public {
            Some(name) if name.authority.as_bytes() == host => name.origin.as_bytes() == origin,
            _ => self.loopback_origins().iter().any(|own| own.as_bytes() == origin),
        }
    }
}

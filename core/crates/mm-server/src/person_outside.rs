//! What a webmail person's App may touch beyond itself: the `Outside` every one of their files and hosts is asked of.
//!
//! An install serves many people from one process, each from an App of their own over their own folder
//! (`people/<id>`). Their App opens files only there and in the page's build, beside the system's zone files, which
//! say what time it is where they are; never another person's folder, the install's own files or the shared `/tmp`:
//! their temporary files are in their own folder's `tmp` (`temporary`). It starts no program. Whatever it lets
//! through is then asked of the process's own `Outside` (the system's, or a test's tripwire), which has the last word.
//!
//! It reaches public hosts alone (`Reach`): a host's name is resolved, and one with any address on this machine, on a
//! private network or one that only a cloud's machines reach is refused (`refused_address`): loopback, RFC 1918,
//! CGNAT's 100.64/10, link-local (the metadata addresses 169.254.169.254 and fd00:ec2::254 among them), unique local,
//! unspecified, broadcast and multicast, the blocks IANA keeps from the internet (192.0.0/24, the benchmarks'
//! 198.18/15, the reserved 240/4 and IPv6's discard prefix), and an IPv6 address that carries a refused IPv4 one or goes
//! through the install's own NAT64 (the local-use 64:ff9b:1::/48). So a link in a person's mail (a one-click unsubscribe) or an AI provider's
//! address they typed reaches no service of the install's. The install's own mail host is reached whatever it
//! resolves to: a person's IMAP and SMTP reach it alone, since they can add no other account. An allowed host is
//! allowed on every port (`Outside` is told no port), so nothing else is ever allowed: not the back channel to the
//! provider, which sign-in, userinfo and the directory reach on the process's own seams and a person's App never
//! does, and no host a person's App could be sent to by what they choose (their AI goes only to the install's
//! endpoints, `assistant_wiring`'s `fixed_url`). A name resolved here may resolve again elsewhere as it connects: one-click unsubscribe keeps
//! its own check of the address it connects to (`mm-oneclick`).

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use mm_kernel::seams::{Outside, Tripped};

/// The folder in a person's own that holds their temporary files.
pub const TMP: &str = "tmp";

/// The system's files a person's App reads besides their own: the zone the install runs in, and the zone files a
/// person's zone and an invite's are read from (`mm_store::zone_file`).
const SYSTEM_READS: [&str; 2] = ["/etc/localtime", "/usr/share/zoneinfo"];

/// What a host's name resolves to: the system's resolver, or a test's stand-in.
pub trait Resolve: Send + Sync + fmt::Debug {
    fn resolve(&self, host: &str) -> std::io::Result<Vec<IpAddr>>;
}

/// The system's resolver.
#[derive(Debug, Default)]
pub struct SystemResolver;

impl Resolve for SystemResolver {
    fn resolve(&self, host: &str) -> std::io::Result<Vec<IpAddr>> {
        Ok((host, 0).to_socket_addrs()?.map(|address| address.ip()).collect())
    }
}

/// Which hosts a person's App reaches: public ones, as `resolver` resolves them, and the ones `allowed` names whatever
/// they resolve to, on any port: the install's mail host alone (never its back channel), and a test's fakes on
/// loopback.
#[derive(Clone, Debug)]
pub struct Reach {
    allowed: Vec<String>,
    resolver: Arc<dyn Resolve>,
}

impl Reach {
    /// Public hosts, resolved by `resolver`, and the hosts `allowed` names, names or addresses, whatever they resolve to.
    pub fn new(allowed: impl IntoIterator<Item = String>, resolver: Arc<dyn Resolve>) -> Reach {
        Reach { allowed: allowed.into_iter().map(|host| bare(&host)).collect(), resolver }
    }

    /// Public hosts as the system resolves them, and the hosts `allowed` names.
    pub fn system(allowed: impl IntoIterator<Item = String>) -> Reach {
        Reach::new(allowed, Arc::new(SystemResolver))
    }

    /// Whether `host` may be reached: one `allowed` names, an address that is public, or a name every address of
    /// which is. A name that resolves to nothing is refused.
    pub fn reaches(&self, host: &str) -> bool {
        let host = bare(host);
        if self.allowed.contains(&host) {
            return true;
        }
        if let Ok(address) = host.parse::<IpAddr>() {
            return !refused_address(address);
        }
        match self.resolver.resolve(&host) {
            Ok(addresses) => !addresses.is_empty() && addresses.into_iter().all(|address| !refused_address(address)),
            Err(_) => false,
        }
    }
}

/// A host as it is compared: lowered, without the brackets around an IPv6 address or a trailing dot.
fn bare(host: &str) -> String {
    let host = host.trim().trim_end_matches('.');
    let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    host.to_ascii_lowercase()
}

/// Whether a person's App may never reach `address`: one on this machine, on a private network, link-local (a
/// cloud's metadata service among them), unique local, CGNAT's shared space, unspecified, broadcast or multicast, or in
/// a block IANA keeps from the internet; and an IPv6 address that carries one of those IPv4 addresses (mapped,
/// compatible, translated, NAT64 or 6to4) or goes through a NAT64 of the install's own network.
pub fn refused_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => refused_v4(v4),
        IpAddr::V6(v6) => refused_v6(v6),
    }
}

fn refused_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, d] = address.octets();
    address.is_loopback()
        || address.is_private()
        || address.is_link_local()
        || address.is_unspecified()
        || address.is_broadcast()
        || address.is_multicast()
        // 0.0.0.0/8, "this network".
        || a == 0
        // CGNAT's shared space, 100.64.0.0/10.
        || (a == 100 && (64..128).contains(&b))
        // IETF protocol assignments, 192.0.0.0/24, but for the two anycast addresses in it that are global.
        || ((a, b, c) == (192, 0, 0) && !matches!(d, 9 | 10))
        // Benchmarking, 198.18.0.0/15, which some networks use as their own.
        || (a == 198 && (b & 0xfe) == 18)
        // Reserved, 240.0.0.0/4.
        || a >= 240
}

fn refused_v6(address: Ipv6Addr) -> bool {
    let segments = address.segments();
    let carried = |high: u16, low: u16| Ipv4Addr::from((u32::from(high) << 16) | u32::from(low));
    // An IPv4 address carried in it: mapped (::ffff:a.b.c.d) or compatible (::a.b.c.d), translated
    // (::ffff:0:a.b.c.d), NAT64's well-known prefix (64:ff9b::/96) and 6to4's (2002:ab:cd::/16).
    if let Some(v4) = address.to_ipv4() {
        return refused_v4(v4) || address.is_loopback() || address.is_unspecified();
    }
    if segments[..6] == [0, 0, 0, 0, 0xffff, 0] {
        return refused_v4(carried(segments[6], segments[7]));
    }
    if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return refused_v4(carried(segments[6], segments[7]));
    }
    if segments[0] == 0x2002 {
        return refused_v4(carried(segments[1], segments[2]));
    }
    address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        // NAT64's local-use prefix, 64:ff9b:1::/48: a translator on the install's own network, to wherever it says.
        || segments[..3] == [0x64, 0xff9b, 0x1]
        // The discard prefix, 100::/64.
        || segments[..4] == [0x100, 0, 0, 0]
        // Unique local, fc00::/7 (fd00:ec2::254, a cloud's metadata service, among them).
        || (segments[0] & 0xfe00) == 0xfc00
        // Link-local, fe80::/10, and the old site-local, fec0::/10.
        || (segments[0] & 0xffc0) == 0xfe80
        || (segments[0] & 0xffc0) == 0xfec0
}

/// One person's `Outside`: their folder and the page's build, and nothing else of the disk; public hosts and the
/// install's own, and no program.
#[derive(Debug)]
pub struct PersonOutside {
    inner: Arc<dyn Outside>,
    folder: PathBuf,
    dist: PathBuf,
    reach: Reach,
}

impl PersonOutside {
    /// A person's, over their `folder` (`people/<id>`) and the page's build in `dist`, reaching the hosts `reach` lets
    /// through, and asking `inner` of whatever it lets through.
    pub fn new(inner: Arc<dyn Outside>, folder: PathBuf, dist: PathBuf, reach: Reach) -> PersonOutside {
        PersonOutside { inner, folder, dist, reach }
    }

    /// The folder for the person's temporary files: `tmp` in their own.
    pub fn temporary(&self) -> PathBuf {
        self.folder.join(TMP)
    }

    /// Whether `path` is in the person's folder, the page's build or the system's zone files, judged by its text: a
    /// path that climbs (`..`) or isn't absolute is in none of them.
    fn opens(&self, path: &Path) -> bool {
        let climbs = path.components().any(|part| matches!(part, Component::ParentDir | Component::CurDir));
        if climbs || !path.is_absolute() {
            return false;
        }
        let system = SYSTEM_READS.iter().map(Path::new);
        [self.folder.as_path(), self.dist.as_path()].into_iter().chain(system).any(|within| path.starts_with(within))
    }
}

impl Outside for PersonOutside {
    fn open(&self, path: &Path) -> Result<(), Tripped> {
        if !self.opens(path) {
            return Err(Tripped("a file outside the person's folder".into()));
        }
        self.inner.open(path)
    }

    fn reach(&self, host: &str) -> Result<(), Tripped> {
        if !self.reach.reaches(host) {
            return Err(Tripped("a host that isn't public".into()));
        }
        self.inner.reach(host)
    }

    /// A person's App starts no program: no 1Password, no Keychain tool, nothing else.
    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Err(Tripped("a program, which a person's App never starts".into()))
    }
}

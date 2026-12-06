//! What a webmail person's App may touch: their own folder, the page's build and the system's zone files, never another
//! person's folder or the shared temporary folder; public hosts, and the install's mail host whatever it resolves to,
//! never a host on this machine, a private network or a cloud's metadata service; and no program.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mm_kernel::seams::{Outside, Tripped};
use mm_server::environment::Environment;
use mm_server::person_outside::{PersonOutside, Reach, Resolve, TMP, refused_address};
use mm_server::real::Unguarded;

const PEOPLE: &str = "/srv/mailmind/people";
const ADA: &str = "0123456789abcdef0123456789abcdef";
const BOB: &str = "fedcba9876543210fedcba9876543210";
const DIST: &str = "/srv/mailmind/dist";
const MAIL_HOST: &str = "mail.example.test";

/// Names resolved as a test says, counting what it is asked.
#[derive(Debug, Default)]
struct Stub {
    names: HashMap<&'static str, Vec<IpAddr>>,
    asked: AtomicUsize,
}

impl Stub {
    fn new(names: &[(&'static str, &[&str])]) -> Stub {
        let names =
            names.iter().map(|(name, addresses)| (*name, addresses.iter().map(|a| a.parse().unwrap()).collect()));
        Stub { names: names.collect(), asked: AtomicUsize::new(0) }
    }
}

impl Resolve for Stub {
    fn resolve(&self, host: &str) -> std::io::Result<Vec<IpAddr>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.names.get(host).cloned().ok_or_else(|| std::io::Error::other("no such name"))
    }
}

/// Refuses everything it is asked, as a test's tripwire refuses what a test must never touch.
#[derive(Debug)]
struct Refusing;

impl Outside for Refusing {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Err(Tripped("refused".into()))
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Err(Tripped("refused".into()))
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Err(Tripped("refused".into()))
    }
}

fn stub() -> Arc<Stub> {
    Arc::new(Stub::new(&[
        ("unsubscribe.example.test", &["203.0.113.7", "2001:db8::7"]),
        ("intranet.example.test", &["10.0.0.5"]),
        ("metadata.example.test", &["169.254.169.254"]),
        ("rebinding.example.test", &["203.0.113.7", "127.0.0.1"]),
        ("unique-local.example.test", &["fd00:ec2::254"]),
        (MAIL_HOST, &["127.0.0.1"]),
    ]))
}

fn ada(inner: Arc<dyn Outside>, resolver: Arc<Stub>) -> PersonOutside {
    let reach = Reach::new([MAIL_HOST.to_owned(), "127.0.0.1".to_owned()], resolver);
    PersonOutside::new(inner, Path::new(PEOPLE).join(ADA), PathBuf::from(DIST), reach)
}

#[test]
fn a_person_opens_their_own_folder_the_page_and_the_zone_files_alone() {
    let outside = ada(Arc::new(Unguarded), stub());
    let own = Path::new(PEOPLE).join(ADA);
    for allowed in [
        own.join("mailmind.db"),
        own.join("sealed").join("database-key"),
        own.join(TMP).join("export.zip"),
        Path::new(DIST).join("index.html"),
        PathBuf::from("/etc/localtime"),
        PathBuf::from("/usr/share/zoneinfo/Europe/Paris"),
    ] {
        assert_eq!(outside.open(&allowed), Ok(()), "{}", allowed.display());
    }
    for refused in [
        Path::new(PEOPLE).join(BOB).join("mailmind.db"),
        Path::new(PEOPLE).join(BOB),
        own.join("..").join(BOB).join("mailmind.db"),
        PathBuf::from(PEOPLE),
        PathBuf::from("/srv/mailmind/sealed/people-salt"),
        PathBuf::from("/srv/mailmind/mailmind.db"),
        PathBuf::from("/tmp/export.zip"),
        PathBuf::from("/etc/passwd"),
        PathBuf::from(format!("{PEOPLE}/{ADA}-other/mailmind.db")),
        PathBuf::from("mailmind.db"),
    ] {
        assert!(outside.open(&refused).is_err(), "{}", refused.display());
    }
}

#[test]
fn what_it_lets_through_is_still_asked_of_the_process_outside() {
    let outside = ada(Arc::new(Refusing), stub());
    assert!(outside.open(&Path::new(PEOPLE).join(ADA).join("mailmind.db")).is_err());
    assert!(outside.reach("unsubscribe.example.test").is_err());
    assert!(outside.reach(MAIL_HOST).is_err());
}

#[test]
fn a_person_starts_no_program() {
    let outside = ada(Arc::new(Unguarded), stub());
    for program in ["op", "/usr/bin/security", "claude", "sh"] {
        assert!(outside.run(program).is_err(), "{program}");
    }
}

#[test]
fn a_persons_temporary_files_are_in_their_own_folder() {
    let outside = ada(Arc::new(Unguarded), stub());
    assert_eq!(outside.temporary(), Path::new(PEOPLE).join(ADA).join(TMP));
    // Their App's environment says the same, whatever TMPDIR says, and keeps saying it as only a person's part is
    // taken of it.
    let environment = Environment::from_pairs([("TMPDIR", "/tmp")]).with_temporary(outside.temporary());
    assert_eq!(environment.temporary(), outside.temporary());
    assert_eq!(environment.for_person().temporary(), outside.temporary());
    assert_eq!(Environment::from_pairs([("TMPDIR", "/tmp")]).for_person().temporary(), PathBuf::from("/tmp"));
}

#[test]
fn a_public_host_is_reached_and_a_private_one_refused() {
    let resolver = stub();
    let outside = ada(Arc::new(Unguarded), resolver.clone());
    assert_eq!(outside.reach("unsubscribe.example.test"), Ok(()));
    assert_eq!(outside.reach("Unsubscribe.Example.Test."), Ok(()));
    for refused in [
        "intranet.example.test",
        "metadata.example.test",
        "unique-local.example.test",
        // One address on this machine is enough.
        "rebinding.example.test",
        // A name that resolves to nothing.
        "nowhere.example.test",
    ] {
        assert!(outside.reach(refused).is_err(), "{refused}");
    }
    assert!(resolver.asked.load(Ordering::SeqCst) >= 6);
}

#[test]
fn the_install_mail_host_is_reached_whatever_it_resolves_to() {
    let resolver = stub();
    let outside = ada(Arc::new(Unguarded), resolver.clone());
    assert_eq!(outside.reach(MAIL_HOST), Ok(()));
    assert_eq!(outside.reach("MAIL.example.test"), Ok(()));
    // A test's fakes, on the loopback address it names.
    assert_eq!(outside.reach("127.0.0.1"), Ok(()));
    assert_eq!(resolver.asked.load(Ordering::SeqCst), 0, "an allowed host is never resolved");
    // Loopback by any other spelling is still refused.
    assert!(outside.reach("localhost").is_err());
    assert!(outside.reach("127.0.0.2").is_err());
    assert!(outside.reach("[::1]").is_err());
}

#[test]
fn loopback_private_link_local_and_metadata_addresses_are_refused() {
    for refused in [
        "127.0.0.1",
        "127.255.0.9",
        "10.1.2.3",
        "172.16.0.1",
        "172.31.255.254",
        "192.168.1.1",
        "100.64.0.1",
        "100.127.255.254",
        "169.254.169.254",
        "169.254.0.1",
        "0.0.0.0",
        "0.1.2.3",
        "255.255.255.255",
        "224.0.0.1",
        "::1",
        "::",
        "fe80::1",
        "fec0::1",
        "fc00::1",
        "fd00:ec2::254",
        "ff02::1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
        "64:ff9b::a9fe:a9fe",
        "2002:7f00:1::1",
        "2002:c0a8:101::1",
    ] {
        assert!(refused_address(refused.parse().unwrap()), "{refused}");
    }
    for public in [
        "203.0.113.7",
        "1.1.1.1",
        "100.63.255.255",
        "100.128.0.1",
        "172.15.0.1",
        "172.32.0.1",
        "169.253.0.1",
        "2001:db8::1",
        "2606:4700::1111",
        "::ffff:203.0.113.7",
        "64:ff9b::cb00:7107",
    ] {
        assert!(!refused_address(public.parse().unwrap()), "{public}");
    }
    // As a host to reach, too: an address is never resolved.
    let resolver = stub();
    let outside = ada(Arc::new(Unguarded), resolver.clone());
    assert!(outside.reach("10.0.0.1").is_err());
    assert!(outside.reach("[fd00:ec2::254]").is_err());
    assert_eq!(outside.reach("203.0.113.7"), Ok(()));
    assert_eq!(outside.reach("[2001:db8::1]"), Ok(()));
    assert_eq!(resolver.asked.load(Ordering::SeqCst), 0);
}

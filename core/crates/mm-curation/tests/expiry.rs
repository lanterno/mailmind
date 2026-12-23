//! Expiry: which rule covers a sender, which mail is past its age, what is read of a message, then one account's pass,
//! its turn on the gate and the background round, on fakes behind Curation's ports. Then a shelf life as a person
//! gives one: set, changed and cleared, and the preview of what the next round would take under it.

#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use mm_curation::cleanup_ports::{
    Audited, LiveError, LiveHeaders, LiveInboxes, LiveSession, SweepTrail, SweptAccount, SweptRows,
};
use mm_curation::expiry::{
    AGE_FIELDS, Aged, Expired, Expiry, ExpiryParts, NOT_HOURS, SHOWN, aged_from_headers, audited, expiry_hours,
    expiry_rule, select_expired,
};
use mm_curation::ports::{Filing, RuleBook, Trashed};
use mm_curation::rulebook::Rules;
use mm_curation::screener::NOT_A_SENDER;
use mm_kernel::MessageCopy;
use mm_kernel::errors::{Failure, Fault, Kind};
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::zone::{Utc, Zone};
use serde_json::{Value, json};

const HOUR: i64 = 3600;
const NOW: i64 = 1_800_000_000;
/// 2026-01-01 12:00 UTC.
const NEW_YEAR_NOON: i64 = 1_767_268_800;
/// 2020-01-01.
const OLD: i64 = 1_577_836_800;
const ADA: &str = "ada@example.test";
const BEA: &str = "bea@example.test";

/// A zone two hours east of UTC all year, as a person's machine might be.
#[derive(Debug)]
struct TwoEast;

impl Zone for TwoEast {
    fn offset_at(&self, _utc: i64) -> i64 {
        2 * HOUR
    }
}

fn rules(pairs: &[(&str, i64)]) -> Vec<(String, i64)> {
    pairs.iter().map(|(t, h)| ((*t).to_owned(), *h)).collect()
}

// -- matching ----------------------------------------------------------------------------------------------------

#[test]
fn a_domain_covers_itself_and_its_sub_domains() {
    for addr in ["bot@notify-example.test", "bot@mail.notify-example.test", "Bot@Notify-Example.TEST"] {
        assert_eq!(expiry_hours(addr, &rules(&[("notify-example.test", 72)])), Some(72), "{addr}");
    }
}

#[test]
fn a_domain_covers_no_lookalike() {
    for addr in ["bot@evilnotify-example.test", "notify-example.test@other.test"] {
        assert_eq!(expiry_hours(addr, &rules(&[("notify-example.test", 72)])), None, "{addr}");
    }
}

#[test]
fn a_senders_entry_wins_over_its_domains() {
    let expire = rules(&[("notify-example.test", 72), ("alerts@notify-example.test", 240)]);
    assert_eq!(expiry_hours("alerts@notify-example.test", &expire), Some(240));
    assert_eq!(expiry_hours("other@notify-example.test", &expire), Some(72));
}

#[test]
fn of_the_domains_that_cover_a_sender_the_shortest_life_wins() {
    let expire = rules(&[("example.test", 240), ("notify.example.test", 24), ("mail.notify.example.test", 72)]);
    assert_eq!(expiry_hours("bot@mail.notify.example.test", &expire), Some(24));
}

#[test]
fn the_rule_that_decides_is_named_with_its_hours() {
    let expire = rules(&[("example.test", 240), ("notify.example.test", 24), ("bot@notify.example.test", 72)]);
    let rule = |addr: &str| expiry_rule(addr, &expire).map(|(token, hours)| (token.as_str(), *hours));
    assert_eq!(rule("Bot@Notify.Example.TEST"), Some(("bot@notify.example.test", 72)));
    assert_eq!(rule("other@mail.notify.example.test"), Some(("notify.example.test", 24)));
    assert_eq!(rule("someone@example.test"), Some(("example.test", 240)));
    assert_eq!(rule("someone@person.test"), None);
}

#[test]
fn with_no_rule_nothing_expires() {
    for addr in ["someone@person.test", ""] {
        assert_eq!(expiry_hours(addr, &rules(&[("notify-example.test", 72)])), None, "{addr:?}");
    }
}

// -- age selection -----------------------------------------------------------------------------------------------

fn row(addr: &str, age_hours: Option<i64>) -> Aged {
    Aged {
        uid: "1".into(),
        from: addr.into(),
        subject: String::new(),
        mid: String::new(),
        ts: age_hours.map(|h| NOW - h * HOUR),
    }
}

#[test]
fn only_mail_older_than_its_rule_is_taken() {
    let rows = vec![
        row("a@notify-example.test", Some(100)),
        row("b@notify-example.test", Some(10)),
        row("c@person.test", Some(1000)),
    ];
    let hit = select_expired(rows, &rules(&[("notify-example.test", 72)]), NOW as f64);
    assert_eq!(hit.iter().map(|e| e.aged.from.as_str()).collect::<Vec<_>>(), ["a@notify-example.test"]);
    assert_eq!(hit[0].hours, 72);
}

#[test]
fn mail_exactly_at_its_limit_is_kept() {
    let expire = rules(&[("notify-example.test", 72)]);
    assert!(select_expired(vec![row("a@notify-example.test", Some(72))], &expire, NOW as f64).is_empty());
    // A moment past it, it goes.
    assert_eq!(select_expired(vec![row("a@notify-example.test", Some(72))], &expire, NOW as f64 + 0.5).len(), 1);
}

#[test]
fn mail_of_unknown_age_never_expires() {
    let expire = rules(&[("notify-example.test", 72)]);
    assert!(select_expired(vec![row("a@notify-example.test", None)], &expire, NOW as f64).is_empty());
}

#[test]
fn a_life_too_long_to_count_is_one_nothing_outlives() {
    let expire = rules(&[("notify-example.test", i64::MAX)]);
    assert!(select_expired(vec![row("a@notify-example.test", Some(1_000_000))], &expire, NOW as f64).is_empty());
}

// -- what expiry reads and what the audit says ---------------------------------------------------------------------

#[test]
fn arrival_is_when_the_server_says_over_the_date_header() {
    let raw = b"Date: Thu, 01 Jan 2015 00:00:00 +0000\r\n\r\n";
    assert_eq!(aged_from_headers(1, raw, Some(NEW_YEAR_NOON), &Utc).ts, Some(NEW_YEAR_NOON));
}

#[test]
fn with_no_arrival_it_goes_by_the_date_and_with_neither_its_age_is_unknown() {
    let dated = b"From: a@notify-example.test\r\nDate: Thu, 01 Jan 2026 12:00:00 +0000\r\n\r\n";
    assert_eq!(aged_from_headers(1, dated, None, &Utc).ts, Some(NEW_YEAR_NOON));
    assert_eq!(aged_from_headers(1, b"From: a@notify-example.test\r\n\r\n", None, &Utc).ts, None);
    assert_eq!(aged_from_headers(1, b"Subject: no date\r\nDate: someday\r\n\r\n", None, &Utc).ts, None);
}

#[test]
fn a_date_that_gives_no_zone_is_read_in_the_persons_own() {
    // RFC 5322's -0000 says the zone isn't known, as does a date with none: noon there is noon on this machine's
    // clock, two hours east of UTC, which is ten o'clock UTC.
    for date in ["Thu, 01 Jan 2026 12:00:00 -0000", "Thu, 01 Jan 2026 12:00:00"] {
        let raw = format!("From: a@notify-example.test\r\nDate: {date}\r\n\r\n");
        assert_eq!(aged_from_headers(1, raw.as_bytes(), None, &TwoEast).ts, Some(NEW_YEAR_NOON - 2 * HOUR), "{date}");
        assert_eq!(aged_from_headers(1, raw.as_bytes(), None, &Utc).ts, Some(NEW_YEAR_NOON), "{date}");
    }
    // A zone the date gives is its own, whatever the person's, +0000 among them.
    for (date, at) in
        [("Thu, 01 Jan 2026 12:00:00 +0000", NEW_YEAR_NOON), ("Thu, 01 Jan 2026 12:00:00 +0100", NEW_YEAR_NOON - HOUR)]
    {
        let raw = format!("Date: {date}\r\n\r\n");
        assert_eq!(aged_from_headers(1, raw.as_bytes(), None, &TwoEast).ts, Some(at), "{date}");
    }
    // When the server says it arrived, that wins, zone or none.
    let raw = b"Date: Thu, 01 Jan 2015 00:00:00 -0000\r\n\r\n";
    assert_eq!(aged_from_headers(1, raw, Some(NEW_YEAR_NOON), &TwoEast).ts, Some(NEW_YEAR_NOON));
}

#[test]
fn a_message_is_read_from_its_headers_and_when_it_arrived() {
    let raw = b"From: =?utf-8?b?QWRh?= <Ada@Notify-Example.TEST>\r\nSubject: =?utf-8?b?SGVsbG8=?=\r\n\
                Message-ID:  <m@notify-example.test> \r\n\r\n";
    assert_eq!(
        aged_from_headers(7, raw, Some(NEW_YEAR_NOON), &Utc),
        Aged {
            uid: "7".into(),
            from: "ada@notify-example.test".into(),
            subject: "Hello".into(),
            mid: "<m@notify-example.test>".into(),
            ts: Some(NEW_YEAR_NOON),
        }
    );
}

#[test]
fn expiry_asks_the_server_for_what_it_reads() {
    assert_eq!(
        AGE_FIELDS.iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from(["DATE", "FROM", "MESSAGE-ID", "SUBJECT"])
    );
}

#[test]
fn the_audit_says_which_rule_took_it() {
    let target = Expired {
        aged: Aged {
            uid: "9".into(),
            from: "a@notify-example.test".into(),
            subject: "Old".into(),
            mid: "<m@notify-example.test>".into(),
            ts: Some(NOW),
        },
        hours: 72,
    };
    assert_eq!(
        audited(&[target]),
        [Audited {
            uid: "9".into(),
            from: "a@notify-example.test".into(),
            subject: "Old".into(),
            bucket: "expired".into(),
            reason: "expire rule: older than 72h".into(),
        }]
    );
}

// -- the fakes -----------------------------------------------------------------------------------------------------

/// An INBOX: each message's header fields and when it arrived, by UID.
type Inbox = BTreeMap<u32, (Vec<u8>, i64)>;

/// A message on the server: its UID, sender and when it arrived.
fn note(uid: u32, sender: &str, arrived: i64) -> (u32, (Vec<u8>, i64)) {
    let raw = format!("From: {sender}\r\nSubject: note {uid}\r\nMessage-ID: <n{uid}@example.test>\r\n\r\n");
    (uid, (raw.into_bytes(), arrived))
}

/// Two notes past the 72 hours, and one that came an hour ago.
fn mail() -> Inbox {
    BTreeMap::from([
        note(1, "bot@notify-example.test", OLD),
        note(2, "alerts@notify-example.test", OLD),
        note(3, "bot@notify-example.test", NOW - HOUR),
    ])
}

/// Every port expiry has, writing in one list what was asked of each, in order.
#[derive(Debug)]
struct World {
    rules: Vec<(String, i64)>,
    emails: Vec<&'static str>,
    /// Each account's INBOX.
    inboxes: Mutex<HashMap<String, Inbox>>,
    /// Searches the server refuses (by the text searched), and those it loses the connection on.
    refused: Vec<&'static str>,
    lost: Vec<&'static str>,
    /// Lose the connection at the first MOVE.
    lose_move: bool,
    /// UIDs a MOVE is answered OK for, which stay.
    stuck: BTreeSet<u32>,
    /// UIDs a change waits to take elsewhere.
    leaving: Vec<&'static str>,
    unreachable: Vec<&'static str>,
    held: Vec<&'static str>,
    audit_fails: bool,
    folders_failing: Vec<&'static str>,
    /// The folder playing Trash on the server, where the account's own isn't listed.
    trash_listed: Option<&'static str>,
    /// The shelf lives as a change left them, once there was one.
    saved: Mutex<Option<Vec<(String, i64)>>>,
    said: Mutex<Vec<String>>,
}

impl World {
    fn new() -> World {
        World {
            rules: rules(&[("notify-example.test", 72)]),
            emails: vec![ADA],
            inboxes: Mutex::new(HashMap::from([(ADA.to_owned(), mail()), (BEA.to_owned(), mail())])),
            refused: Vec::new(),
            lost: Vec::new(),
            lose_move: false,
            stuck: BTreeSet::new(),
            leaving: Vec::new(),
            unreachable: Vec::new(),
            held: Vec::new(),
            audit_fails: false,
            folders_failing: Vec::new(),
            trash_listed: None,
            saved: Mutex::new(None),
            said: Mutex::new(Vec::new()),
        }
    }

    fn tell(&self, what: String) {
        self.said.lock().unwrap().push(what);
    }

    fn said(&self) -> Vec<String> {
        self.said.lock().unwrap().clone()
    }

    fn inbox<T>(&self, account: &str, read: impl FnOnce(&mut Inbox) -> T) -> T {
        read(self.inboxes.lock().unwrap().get_mut(account).unwrap())
    }

    /// What was said of these kinds, by each line's first word.
    fn asked(&self, kinds: &[&str]) -> Vec<String> {
        self.said().into_iter().filter(|s| kinds.iter().any(|k| s.split(' ').next() == Some(*k))).collect()
    }
}

#[derive(Debug, Clone)]
struct Shared(Arc<World>);

fn expiry(world: World) -> (Arc<World>, Expiry) {
    let world = Arc::new(world);
    let shared = Arc::new(Shared(world.clone()));
    let expiry = Expiry::new(ExpiryParts {
        rules: shared.clone(),
        boxes: shared.clone(),
        audit: shared.clone(),
        rows: shared.clone(),
        filing: shared.clone(),
        clock: shared,
        zone: Arc::new(Utc),
    });
    (world, expiry)
}

fn account(email: &str) -> SweptAccount {
    SweptAccount { email: email.into(), kind: "imap".into(), trash: "Trash".into() }
}

/// A session on one account's server.
struct Session(Arc<World>, String);

impl LiveSession for Session {
    fn select(&mut self, folder: &str, readonly: bool) -> Result<(), LiveError> {
        self.0.tell(format!("{} {folder}", if readonly { "examine" } else { "select" }));
        Ok(())
    }
    fn uids(&mut self) -> Result<Vec<u32>, LiveError> {
        Ok(self.0.inbox(&self.1, |inbox| inbox.keys().copied().collect()))
    }
    /// The server's match is coarse: every message, which expiry narrows.
    fn uids_from(&mut self, text: &str) -> Result<Vec<u32>, LiveError> {
        self.0.tell(format!("search {text}"));
        if self.0.lost.contains(&text) {
            return Err(LiveError::Lost("abort"));
        }
        if self.0.refused.contains(&text) {
            return Err(LiveError::Refused("error"));
        }
        self.uids()
    }
    /// Expiry goes by age, whatever a message's flags: these say none.
    fn headers(&mut self, uids: &[u32], fields: &[&str]) -> Result<Vec<LiveHeaders>, LiveError> {
        assert_eq!(fields, AGE_FIELDS);
        let fetched = |inbox: &mut Inbox| {
            let found = uids.iter().filter_map(|u| Some((*u, inbox.get(u)?.0.clone())));
            found.map(|(uid, raw)| LiveHeaders { uid, raw, flags: Vec::new() }).collect()
        };
        Ok(self.0.inbox(&self.1, fetched))
    }
    fn arrivals(&mut self, uids: &[u32]) -> Result<BTreeMap<u32, i64>, LiveError> {
        Ok(self.0.inbox(&self.1, |inbox| uids.iter().filter_map(|u| Some((*u, inbox.get(u)?.1))).collect()))
    }
    fn move_to(&mut self, uids: &[u32], dest: &str) -> Result<(), LiveError> {
        self.0.tell(format!("move {uids:?} {dest}"));
        if self.0.lose_move {
            return Err(LiveError::Lost("abort"));
        }
        self.0.inbox(&self.1, |inbox| {
            for uid in uids.iter().filter(|u| !self.0.stuck.contains(u)) {
                inbox.remove(uid);
            }
        });
        Ok(())
    }
    fn trash(&mut self, named: &str) -> Result<String, LiveError> {
        Ok(self.0.trash_listed.unwrap_or(named).to_owned())
    }
    fn close(&mut self, failed: bool) {
        self.0.tell(if failed { "hangup".into() } else { "logout".into() });
    }
}

impl LiveInboxes for Shared {
    fn accounts(&self) -> Result<Vec<SweptAccount>, Fault> {
        self.0.tell("accounts".into());
        Ok(self.0.emails.iter().map(|e| account(e)).collect())
    }
    fn on_gate(&self, _: &str, job: &mut dyn FnMut() -> Result<Value, Fault>) -> Result<Value, Fault> {
        job()
    }
    fn on_gate_unless_held(
        &self,
        account: &str,
        job: &mut dyn FnMut() -> Result<Value, Fault>,
    ) -> Result<Option<Value>, Fault> {
        if self.0.held.contains(&account) {
            return Ok(None);
        }
        job().map(Some)
    }
    fn open(&self, account: &str) -> Result<Box<dyn LiveSession>, &'static str> {
        self.0.tell(format!("open {account}"));
        if self.0.unreachable.contains(&account) {
            return Err("OSError");
        }
        Ok(Box::new(Session(self.0.clone(), account.to_owned())))
    }
}

impl RuleBook for Shared {
    fn load(&self) -> Result<Rules, Fault> {
        let expire_hours = self.0.saved.lock().unwrap().clone().unwrap_or_else(|| self.0.rules.clone());
        Ok(Rules { expire_hours, ..Rules::default() })
    }
    fn change(&self, apply: &mut dyn FnMut(&mut Rules) -> Result<(), Failure>) -> Result<(), Failure> {
        let mut rules = self.load()?;
        apply(&mut rules)?;
        self.0.tell(format!("save {:?}", rules.expire_hours));
        *self.0.saved.lock().unwrap() = Some(rules.expire_hours);
        Ok(())
    }
}

impl SweepTrail for Shared {
    fn swept(&self, account: &str, rows: &[Audited]) -> Result<(), Fault> {
        let rows: Vec<String> = rows.iter().map(|r| format!("{}:{}:{}", r.uid, r.bucket, r.reason)).collect();
        self.0.tell(format!("audit {account} {rows:?}"));
        if self.0.audit_fails {
            return Err(Fault::new("OperationalError"));
        }
        Ok(())
    }
    fn cleaned_up(&self, _: &str, _: &str, _: usize, _: &str) -> Result<(), Fault> {
        Ok(())
    }
}

impl SweptRows for Shared {
    fn leaving(&self, _: &str) -> Result<HashSet<String>, Fault> {
        Ok(self.0.leaving.iter().map(|uid| (*uid).to_owned()).collect())
    }
    fn forget_moved(&self, account: &str, moved: &[(String, String)], stragglers: &[String]) -> Result<(), Fault> {
        self.0.tell(format!("forget {account} {moved:?} {stragglers:?}"));
        Ok(())
    }
}

impl Filing for Shared {
    fn trash(&self, _: &[MessageCopy], _: &str) -> Result<Trashed, Fault> {
        unreachable!("expiry moves mail on a session of its own")
    }
    fn undo_push(&self, _: &[Value], _: &str) -> Result<(), Fault> {
        Ok(())
    }
    fn stats_changed(&self) {}
    fn folders_changed(&self, account: &str, moved: usize) -> Result<(), Fault> {
        self.0.tell(format!("folders_changed {account} {moved}"));
        if self.0.folders_failing.contains(&account) {
            return Err(Fault::new("OperationalError"));
        }
        Ok(())
    }
}

impl Clock for Shared {
    fn now(&self) -> Moment {
        Moment::from_micros(NOW * 1_000_000)
    }
}

const AUDITED: &str =
    r#"audit ada@example.test ["1:expired:expire rule: older than 72h", "2:expired:expire rule: older than 72h"]"#;
const FORGOTTEN: &str = r#"forget ada@example.test [("1", "<n1@example.test>"), ("2", "<n2@example.test>")] []"#;

// -- one account's pass ------------------------------------------------------------------------------------------

#[test]
fn mail_past_its_rule_is_audited_then_moved_then_forgotten() {
    let (world, expiry) = expiry(World::new());
    let out = expiry.account(&account(ADA), false).unwrap();
    assert_eq!(out, json!({"account": ADA, "planned": 2, "moved": 2, "stragglers": [], "error": null}));
    assert_eq!(
        world.said(),
        [
            "open ada@example.test",
            "examine INBOX",
            "search notify-example.test",
            AUDITED,
            "select INBOX",
            "move [1, 2] Trash",
            "examine INBOX",
            "logout",
            FORGOTTEN,
        ]
    );
    assert_eq!(world.inbox(ADA, |inbox| inbox.keys().copied().collect::<Vec<_>>()), [3]);
}

#[test]
fn expired_mail_goes_to_the_trash_the_server_lists_where_the_accounts_own_isnt() {
    let (world, expiry) = expiry(World { trash_listed: Some("[Google Mail]/Papierkorb"), ..World::new() });
    expiry.account(&account(ADA), false).unwrap();
    assert_eq!(world.asked(&["move"]), ["move [1, 2] [Google Mail]/Papierkorb"]);
}

#[test]
fn what_wont_move_comes_back_as_a_straggler_and_isnt_forgotten_as_moved() {
    let (world, expiry) = expiry(World { stuck: BTreeSet::from([2]), ..World::new() });
    let out = expiry.account(&account(ADA), false).unwrap();
    assert_eq!((&out["moved"], &out["stragglers"]), (&json!(1), &json!(["2"])));
    assert_eq!(
        world.asked(&["forget"]),
        [r#"forget ada@example.test [("1", "<n1@example.test>"), ("2", "<n2@example.test>")] ["2"]"#]
    );
}

/// Someone archived it while its server was away, and the rule's round came before the archive's next try.
#[test]
fn what_waits_to_go_elsewhere_is_left_to_go_there() {
    let (world, expiry) = expiry(World { leaving: vec!["2"], ..World::new() });
    let out = expiry.account(&account(ADA), false).unwrap();
    assert_eq!((&out["planned"], &out["moved"]), (&json!(1), &json!(1)));
    assert_eq!(world.asked(&["move"]), ["move [1] Trash"]);
}

#[test]
fn a_dry_run_says_what_it_would_take_and_takes_nothing() {
    let (world, expiry) = expiry(World::new());
    let out = expiry.account(&account(ADA), true).unwrap();
    assert_eq!((&out["planned"], &out["moved"]), (&json!(2), &json!(0)));
    assert!(world.asked(&["audit", "move", "forget"]).is_empty());
    assert_eq!(world.asked(&["logout", "hangup"]), ["logout"]);
}

#[test]
fn with_no_rules_no_server_is_asked() {
    let (world, expiry) = expiry(World { rules: Vec::new(), ..World::new() });
    assert_eq!(expiry.account(&account(ADA), false).unwrap()["planned"], 0);
    assert!(world.said().is_empty());
}

#[test]
fn with_nothing_past_its_age_nothing_is_audited_or_moved() {
    let (world, expiry) = expiry(World { rules: rules(&[("notify-example.test", 200_000)]), ..World::new() });
    assert_eq!(
        expiry.account(&account(ADA), false).unwrap(),
        json!({"account": ADA, "planned": 0, "moved": 0, "stragglers": [], "error": null})
    );
    assert!(world.asked(&["audit", "move", "forget"]).is_empty());
}

#[test]
fn a_search_the_server_refuses_finds_nothing_and_the_other_rules_go_on() {
    let world = World {
        rules: rules(&[("notify-example.test", 72), ("news.example.test", 24)]),
        refused: vec!["news.example.test"],
        ..World::new()
    };
    let (world, expiry) = expiry(world);
    assert_eq!(expiry.account(&account(ADA), false).unwrap()["moved"], 2);
    assert_eq!(world.asked(&["search"]), ["search notify-example.test", "search news.example.test"]);
}

#[test]
fn a_connection_lost_is_an_error_said_by_its_class_and_nothing_moves() {
    let (world, expiry) = expiry(World { lost: vec!["notify-example.test"], ..World::new() });
    let out = expiry.account(&account(ADA), false).unwrap();
    assert_eq!(out, json!({"account": ADA, "planned": 0, "moved": 0, "stragglers": [], "error": "abort"}));
    assert!(world.asked(&["audit", "move", "forget"]).is_empty());
    // A connection that went is hung up, not logged out of.
    assert_eq!(world.asked(&["logout", "hangup"]), ["hangup"]);
}

#[test]
fn a_move_the_connection_loses_is_an_error_and_nothing_is_forgotten() {
    let (world, expiry) = expiry(World { lose_move: true, ..World::new() });
    let out = expiry.account(&account(ADA), false).unwrap();
    assert_eq!(out, json!({"account": ADA, "planned": 2, "moved": 0, "stragglers": [], "error": "abort"}));
    assert_eq!(world.asked(&["audit"]), [AUDITED]);
    assert!(world.asked(&["forget"]).is_empty());
    assert_eq!(world.asked(&["logout", "hangup"]), ["hangup"]);
}

#[test]
fn an_audit_that_cant_be_written_moves_nothing() {
    let (world, expiry) = expiry(World { audit_fails: true, ..World::new() });
    let out = expiry.account(&account(ADA), false).unwrap();
    assert_eq!((&out["planned"], &out["moved"], &out["error"]), (&json!(2), &json!(0), &json!("OperationalError")));
    assert!(world.asked(&["move", "forget"]).is_empty());
    assert_eq!(world.asked(&["logout", "hangup"]), ["logout"]);
}

#[test]
fn an_account_that_cant_be_reached_is_an_error_said_by_its_class() {
    let (_world, expiry) = expiry(World { unreachable: vec![ADA], ..World::new() });
    let out = expiry.account(&account(ADA), false).unwrap();
    assert_eq!((&out["error"], &out["planned"]), (&json!("OSError"), &json!(0)));
}

// -- one account's turn on its gate --------------------------------------------------------------------------------

#[test]
fn a_turn_that_moved_mail_says_the_folders_changed() {
    let (world, expiry) = expiry(World::new());
    expiry.auto_one(&account(ADA)).unwrap();
    assert_eq!(world.asked(&["folders_changed"]), ["folders_changed ada@example.test 2"]);
}

#[test]
fn a_turn_that_moved_nothing_says_nothing() {
    let world = World::new();
    world.inbox(ADA, |inbox| inbox.retain(|uid, _| *uid == 3));
    let (world, expiry) = expiry(world);
    expiry.auto_one(&account(ADA)).unwrap();
    assert!(world.asked(&["folders_changed"]).is_empty());
}

#[test]
fn a_turn_that_failed_changes_no_folder() {
    let (world, expiry) = expiry(World { unreachable: vec![ADA], ..World::new() });
    expiry.auto_one(&account(ADA)).unwrap();
    assert!(world.asked(&["folders_changed"]).is_empty());
}

#[test]
fn a_turn_gives_way_to_whoever_holds_the_accounts_gate() {
    let (world, expiry) = expiry(World { held: vec![ADA], ..World::new() });
    expiry.auto_one(&account(ADA)).unwrap();
    assert!(world.said().is_empty());
}

// -- the background round ----------------------------------------------------------------------------------------

#[test]
fn a_round_with_no_rules_reaches_no_account() {
    let (world, expiry) = expiry(World { rules: Vec::new(), emails: vec![ADA, BEA], ..World::new() });
    expiry.round().unwrap();
    assert!(world.said().is_empty());
}

#[test]
fn a_round_gives_each_account_its_turn_and_one_failing_stops_none() {
    let (world, expiry) = expiry(World { emails: vec![ADA, BEA], folders_failing: vec![ADA], ..World::new() });
    expiry.round().unwrap();
    assert_eq!(
        world.asked(&["folders_changed"]),
        ["folders_changed ada@example.test 2", "folders_changed bea@example.test 2"]
    );
    assert_eq!(world.inbox(BEA, |inbox| inbox.len()), 1);
}

#[test]
fn a_round_goes_to_each_account_and_moves_only_its_own_mail() {
    let (world, expiry) = expiry(World { emails: vec![ADA, BEA], ..World::new() });
    world.inbox(BEA, |inbox| inbox.extend([note(4, "bot@notify-example.test", OLD)]));
    expiry.round().unwrap();
    assert_eq!(world.asked(&["accounts", "open"]), ["accounts", "open ada@example.test", "open bea@example.test"]);
    assert_eq!(
        world.asked(&["folders_changed"]),
        ["folders_changed ada@example.test 2", "folders_changed bea@example.test 3"]
    );
}

// -- a shelf life from the person ------------------------------------------------------------------------------------

/// What a refusal says, for a request that was refused.
fn refused(answer: Result<Value, Failure>) -> String {
    match answer {
        Err(Failure::Problem(problem)) if problem.kind == Kind::Refused => problem.said,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn a_shelf_life_is_kept_for_one_address_or_one_domain_and_nothing_else_changes() {
    let (world, expiry) = expiry(World::new());
    let out = expiry.set(Some("  Bot@Other.Example.TEST "), Some(48)).unwrap();
    assert_eq!(
        (&out["ok"], &out["token"], &out["reclassified"]),
        (&json!(true), &json!("bot@other.example.test"), &json!(0))
    );
    assert_eq!(out["rules"]["expire_hours"], json!({"notify-example.test": 72, "bot@other.example.test": 48}));
    // The rule book alone: no server is asked and no mail moves until a round.
    assert_eq!(world.said(), [r#"save [("notify-example.test", 72), ("bot@other.example.test", 48)]"#]);
}

#[test]
fn a_shelf_life_given_again_takes_the_place_of_the_one_before() {
    let (world, expiry) = expiry(World::new());
    let out = expiry.set(Some("notify-example.test"), Some(24)).unwrap();
    assert_eq!(out["rules"]["expire_hours"], json!({"notify-example.test": 24}));
    assert_eq!(world.said(), [r#"save [("notify-example.test", 24)]"#]);
}

#[test]
fn a_shelf_life_of_none_clears_it() {
    let (_world, expiry) = expiry(World::new());
    let out = expiry.set(Some("notify-example.test"), Some(0)).unwrap();
    assert_eq!(out["rules"]["expire_hours"], json!({}));
}

#[test]
fn clearing_takes_a_shelf_life_kept_before_that_names_no_one_sender() {
    let (world, expiry) = expiry(World { rules: rules(&[("7 news@loom.example.test", 48)]), ..World::new() });
    assert_eq!(refused(expiry.set(Some("7 news@loom.example.test"), Some(24))), NOT_A_SENDER);
    assert_eq!(expiry.set(Some("7 news@loom.example.test"), Some(0)).unwrap()["rules"]["expire_hours"], json!({}));
    assert_eq!(world.said(), ["save []"]);
}

#[test]
fn what_names_no_sender_or_no_hours_is_refused_and_nothing_is_saved() {
    let (world, expiry) = expiry(World::new());
    for token in [None, Some(""), Some("loom"), Some("lin@example.test, bea@example.test")] {
        assert_eq!(refused(expiry.set(token, Some(48))), NOT_A_SENDER, "{token:?}");
        assert_eq!(refused(expiry.preview(token, Some(48))), NOT_A_SENDER, "{token:?}");
    }
    for hours in [None, Some(-1)] {
        assert_eq!(refused(expiry.set(Some("notify-example.test"), hours)), NOT_HOURS, "{hours:?}");
    }
    for hours in [None, Some(-1), Some(0)] {
        assert_eq!(refused(expiry.preview(Some("notify-example.test"), hours)), NOT_HOURS, "{hours:?}");
    }
    assert!(world.said().is_empty());
}

// -- what the next round would take under one ------------------------------------------------------------------------

const NEW_YEAR_2020: &str = "2020-01-01T00:00:00+00:00";

fn example(account: &str, from: &str, uid: u32) -> Value {
    json!({"account": account, "from_addr": from, "subject": format!("note {uid}"), "arrived": NEW_YEAR_2020})
}

#[test]
fn a_preview_says_what_the_next_round_would_take_and_takes_nothing() {
    let (world, expiry) = expiry(World::new());
    assert_eq!(
        expiry.preview(Some("Notify-Example.test"), Some(72)).unwrap(),
        json!({
            "token": "notify-example.test",
            "hours": 72,
            "count": 2,
            "examples": [example(ADA, "bot@notify-example.test", 1), example(ADA, "alerts@notify-example.test", 2)],
            "results": [{"account": ADA, "count": 2, "error": null}],
        })
    );
    assert_eq!(
        world.said(),
        ["accounts", "open ada@example.test", "examine INBOX", "search notify-example.test", "logout"]
    );
    assert_eq!(world.inbox(ADA, |inbox| inbox.len()), 3);
    // The round takes what the preview said.
    assert_eq!(expiry.account(&account(ADA), false).unwrap()["moved"], 2);
}

#[test]
fn a_preview_is_of_the_hours_asked_about_and_saves_none_of_them() {
    let (world, expiry) = expiry(World::new());
    // An hour is no longer than the newest note has been here; half a year is longer than none of them.
    assert_eq!(expiry.preview(Some("notify-example.test"), Some(1)).unwrap()["count"], 2);
    world.inbox(ADA, |inbox| inbox.extend([note(4, "bot@notify-example.test", NOW - 3 * HOUR)]));
    assert_eq!(expiry.preview(Some("notify-example.test"), Some(2)).unwrap()["count"], 3);
    assert_eq!(expiry.preview(Some("notify-example.test"), Some(200_000)).unwrap()["count"], 0);
    assert!(world.asked(&["save", "audit", "move", "forget"]).is_empty());
}

#[test]
fn a_preview_asks_the_server_for_that_rules_senders_alone() {
    let world = World { rules: rules(&[("notify-example.test", 72), ("news.example.test", 24)]), ..World::new() };
    let (world, expiry) = expiry(world);
    let out = expiry.preview(Some("alerts@notify-example.test"), Some(24)).unwrap();
    assert_eq!((&out["count"], &out["examples"]), (&json!(1), &json!([example(ADA, "alerts@notify-example.test", 2)])));
    assert_eq!(world.asked(&["search"]), ["search alerts@notify-example.test"]);
}

#[test]
fn a_preview_leaves_to_another_rule_the_mail_that_rule_decides() {
    // The sender's own rule decides its mail, whether it takes it sooner or keeps it longer than its domain's would.
    for own in [24, 200_000] {
        let world =
            World { rules: rules(&[("notify-example.test", 72), ("alerts@notify-example.test", own)]), ..World::new() };
        let (_world, expiry) = expiry(world);
        let out = expiry.preview(Some("notify-example.test"), Some(72)).unwrap();
        assert_eq!(out["examples"], json!([example(ADA, "bot@notify-example.test", 1)]), "{own}");
    }
}

#[test]
fn a_preview_names_the_newest_few_and_counts_them_all() {
    let (world, expiry) = expiry(World { emails: vec![ADA, BEA], ..World::new() });
    world.inbox(BEA, |inbox| {
        inbox.clear();
        inbox.extend((1..=6).map(|n| note(n, "bot@notify-example.test", OLD + i64::from(n) * HOUR)));
    });
    let out = expiry.preview(Some("notify-example.test"), Some(72)).unwrap();
    assert_eq!(out["count"], 8);
    assert_eq!(
        out["results"],
        json!([{"account": ADA, "count": 2, "error": null}, {"account": BEA, "count": 6, "error": null}])
    );
    let shown: Vec<(&str, &str)> = out["examples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["account"].as_str().unwrap(), e["subject"].as_str().unwrap()))
        .collect();
    assert_eq!(shown.len(), SHOWN);
    assert_eq!(shown, [(BEA, "note 6"), (BEA, "note 5"), (BEA, "note 4"), (BEA, "note 3"), (BEA, "note 2")]);
    assert_eq!(out["examples"][0]["arrived"], "2020-01-01T06:00:00+00:00");
}

#[test]
fn an_account_whose_server_cant_say_is_named_by_its_class_and_the_others_still_count() {
    let world = World { emails: vec![ADA, BEA], unreachable: vec![ADA], ..World::new() };
    let (_world, expiry) = expiry(world);
    let out = expiry.preview(Some("notify-example.test"), Some(72)).unwrap();
    assert_eq!(out["count"], 2);
    assert_eq!(
        out["results"],
        json!([{"account": ADA, "count": 0, "error": "OSError"}, {"account": BEA, "count": 2, "error": null}])
    );
}

#[test]
fn a_preview_the_connection_loses_hangs_up_and_says_so_by_its_class() {
    let (world, expiry) = expiry(World { lost: vec!["notify-example.test"], ..World::new() });
    let out = expiry.preview(Some("notify-example.test"), Some(72)).unwrap();
    assert_eq!((&out["count"], &out["results"]), (&json!(0), &json!([{"account": ADA, "count": 0, "error": "abort"}])));
    assert_eq!(world.asked(&["logout", "hangup"]), ["hangup"]);
}

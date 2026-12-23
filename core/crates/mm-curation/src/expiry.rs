//! Shelf life: INBOX mail past its expiry rule's age moves to Trash. Ages come from the live server, so the answer is
//! right whether or not the store is synced; the move is verified, and audited before it starts. Strictly past the
//! age, and an unknown age never expires.
//!
//! A person gives a sender or a domain its shelf life, changes it or clears it (`Expiry::set`), having seen what the
//! next round would take under it (`Expiry::preview`): the same live read the round makes, of that rule's mail alone.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::sync::Arc;

use mm_kernel::errors::{Failure, Fault, Problem};
use mm_kernel::log::{self, Field};
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::zone::Zone;
use serde_json::{Value, json};

use crate::cleanup_ports::{Audited, LiveError, LiveInboxes, LiveSession, SweepTrail, SweptAccount, SweptRows};
use crate::ports::{Filing, RuleBook};
use crate::rulebook::{is_domain, is_shelf_life, is_token, names_a_sender, token_of};
use crate::rules::domain_covers;
use crate::screener::NOT_A_SENDER;
use crate::sweeping::move_verified;

const TAG: &str = "expire";
/// What expiry asks the server for of each message.
pub const AGE_FIELDS: [&str; 4] = ["FROM", "SUBJECT", "MESSAGE-ID", "DATE"];
/// How many of the messages a shelf life would take its preview names, the newest first.
pub const SHOWN: usize = 5;
/// What hours that are no shelf life are refused with, which the page and the Mac app show as said.
pub const NOT_HOURS: &str = "A shelf life is a whole number of hours, 1 or more.";

/// The rule mail from `addr` expires under, its token and its hours, or None. An exact sender's entry wins over a
/// domain's, and a domain covers its sub-domains; of the domains that cover it, the shortest life wins.
pub fn expiry_rule<'a>(addr: &str, expire: &'a [(String, i64)]) -> Option<&'a (String, i64)> {
    let addr = addr.to_lowercase();
    if let Some(rule) = expire.iter().find(|(token, _)| *token == addr) {
        return Some(rule);
    }
    // What follows the first @: none, with no @.
    let domain = addr.split_once('@').map_or("", |(_, domain)| domain);
    expire.iter().filter(|(token, _)| is_domain(token) && domain_covers(domain, token)).min_by_key(|(_, hours)| *hours)
}

/// Hours after which mail from `addr` expires under `expire`, or None: its rule's (`expiry_rule`).
pub fn expiry_hours(addr: &str, expire: &[(String, i64)]) -> Option<i64> {
    expiry_rule(addr, expire).map(|(_, hours)| *hours)
}

/// A message of the INBOX as expiry reads it: when it arrived in Unix seconds, None when that isn't known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aged {
    pub uid: String,
    pub from: String,
    pub subject: String,
    pub mid: String,
    pub ts: Option<i64>,
}

/// A message past its rule's age, with that rule's hours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expired {
    pub aged: Aged,
    pub hours: i64,
}

/// A message as expiry reads it, from its `AGE_FIELDS` and when the server says it arrived: that, else its Date
/// header, else unknown. A Date that gives no zone (-0000, which RFC 5322 says knows none, or none at all) is the
/// sender's wall-clock time, read in the person's own `zone`, as the server is their machine.
pub fn aged_from_headers(uid: u32, raw: &[u8], arrived: Option<i64>, zone: &dyn Zone) -> Aged {
    let fields = mm_content::mime::fields(raw);
    let dated = fields
        .date_iso
        .is_some()
        .then(|| if fields.date_unzoned { mm_kernel::zone::place(zone, fields.ts) } else { fields.ts });
    Aged {
        uid: uid.to_string(),
        from: fields.from_addr,
        subject: fields.subject,
        mid: fields.message_id,
        ts: arrived.or(dated),
    }
}

/// The rows whose sender has an expiry rule and that arrived longer ago than it, `now` in seconds. A life too long to
/// count in seconds is one nothing outlives.
pub fn select_expired(rows: Vec<Aged>, expire: &[(String, i64)], now: f64) -> Vec<Expired> {
    rows.into_iter()
        .filter_map(|aged| {
            let hours = expiry_hours(&aged.from, expire).filter(|h| *h != 0)?;
            let ts = aged.ts?;
            (now - ts as f64 > hours.saturating_mul(3600) as f64).then_some(Expired { aged, hours })
        })
        .collect()
}

/// The audit's line for each message expiry takes, written before any of them moves.
pub fn audited(targets: &[Expired]) -> Vec<Audited> {
    targets
        .iter()
        .map(|t| Audited {
            uid: t.aged.uid.clone(),
            from: t.aged.from.clone(),
            subject: t.aged.subject.clone(),
            bucket: "expired".to_owned(),
            reason: format!("expire rule: older than {}h", t.hours),
        })
        .collect()
}

/// What the parts of expiry are.
#[derive(Debug)]
pub struct ExpiryParts {
    pub rules: Arc<dyn RuleBook>,
    pub boxes: Arc<dyn LiveInboxes>,
    pub audit: Arc<dyn SweepTrail>,
    pub rows: Arc<dyn SweptRows>,
    pub filing: Arc<dyn Filing>,
    pub clock: Arc<dyn Clock>,
    /// The person's own zone, which a Date with none is read in.
    pub zone: Arc<dyn Zone>,
}

#[derive(Debug)]
pub struct Expiry {
    rules: Arc<dyn RuleBook>,
    boxes: Arc<dyn LiveInboxes>,
    audit: Arc<dyn SweepTrail>,
    rows: Arc<dyn SweptRows>,
    filing: Arc<dyn Filing>,
    clock: Arc<dyn Clock>,
    zone: Arc<dyn Zone>,
}

/// The INBOX's mail under a rule, read live and aged: what is past its rule's age at `now`, in seconds. With `only`,
/// what the rule on that token takes and no more: the server is asked for its senders alone, and mail another rule
/// decides (a sender's own under its domain's, a shorter-lived domain's) is left to that rule.
fn expired(
    s: &mut dyn LiveSession,
    expire: &[(String, i64)],
    only: Option<&str>,
    now: f64,
    zone: &dyn Zone,
) -> Result<Vec<Expired>, LiveError> {
    s.select("INBOX", true)?;
    let mut uids = BTreeSet::new();
    for (token, _) in expire.iter().filter(|(token, _)| only.is_none_or(|only| only == token)) {
        match s.uids_from(token) {
            Ok(found) => uids.extend(found),
            // A refused search finds nothing; the rule matches exactly what the others found.
            Err(LiveError::Refused(_)) => {}
            Err(lost) => return Err(lost),
        }
    }
    if uids.is_empty() {
        return Ok(Vec::new());
    }
    let uids: Vec<u32> = uids.into_iter().collect();
    let arrivals = s.arrivals(&uids)?;
    let rows = s.headers(&uids, &AGE_FIELDS)?;
    let rows = rows.into_iter().map(|h| aged_from_headers(h.uid, &h.raw, arrivals.get(&h.uid).copied(), zone));
    let mut taken = select_expired(rows.collect(), expire, now);
    if let Some(only) = only {
        taken.retain(|t| expiry_rule(&t.aged.from, expire).is_some_and(|(token, _)| token == only));
    }
    Ok(taken)
}

/// What one account's pass answers: the class of what went wrong, never what a server said.
fn answer(account: &str, planned: usize, moved: usize, stragglers: &[String], error: Option<&str>) -> Value {
    json!({"account": account, "planned": planned, "moved": moved, "stragglers": stragglers, "error": error})
}

/// A pass the server ended: the session hung up where the connection went, else logged out.
fn failed(s: &mut dyn LiveSession, account: &str, planned: usize, e: LiveError) -> Value {
    log::warning(TAG, "an account failed", &[(Field::Why, e.class())], None);
    s.close(matches!(e, LiveError::Lost(_)));
    answer(account, planned, 0, &[], Some(e.class()))
}

impl Expiry {
    pub fn new(parts: ExpiryParts) -> Expiry {
        let ExpiryParts { rules, boxes, audit, rows, filing, clock, zone } = parts;
        Expiry { rules, boxes, audit, rows, filing, clock, zone }
    }

    /// One account's pass: its INBOX mail past an expiry rule moved to Trash, verified and audited first, and the
    /// stored rows of what moved forgotten by Message-ID. What went wrong with the server, or with the audit, is in the
    /// answer, as its class alone; a dry run moves nothing.
    pub fn account(&self, account: &SweptAccount, dry: bool) -> Result<Value, Fault> {
        let email = account.email.as_str();
        let expire = self.rules.load()?.expire_hours;
        if expire.is_empty() {
            return Ok(answer(email, 0, 0, &[], None));
        }
        let mut s = match self.boxes.open(email) {
            Ok(s) => s,
            Err(class) => {
                log::warning(TAG, "an account failed", &[(Field::Why, class)], None);
                return Ok(answer(email, 0, 0, &[], Some(class)));
            }
        };
        let mut targets = match expired(&mut *s, &expire, None, self.clock.now().seconds(), &*self.zone) {
            Ok(targets) => targets,
            Err(e) => return Ok(failed(&mut *s, email, 0, e)),
        };
        match self.rows.leaving(email) {
            Ok(leaving) => targets.retain(|t| !leaving.contains(&t.aged.uid)),
            Err(fault) => {
                s.close(false);
                return Err(fault);
            }
        }
        let planned = targets.len();
        if dry || targets.is_empty() {
            s.close(false);
            return Ok(answer(email, planned, 0, &[], None));
        }
        // Before anything moves, so a crash still records what it meant to do.
        if let Err(fault) = self.audit.swept(email, &audited(&targets)) {
            log::warning(TAG, "an account failed", &[(Field::Why, fault.class)], None);
            s.close(false);
            return Ok(answer(email, planned, 0, &[], Some(fault.class)));
        }
        let uids: Vec<String> = targets.iter().map(|t| t.aged.uid.clone()).collect();
        let moved = s.trash(&account.trash).and_then(|trash| move_verified(&mut *s, &uids, &trash));
        let (moved, stragglers) = match moved {
            Ok(done) => done,
            Err(e) => return Ok(failed(&mut *s, email, planned, e)),
        };
        s.close(false);
        // Expired mail isn't a ghost for the next reconcile to find.
        let gone: Vec<(String, String)> = targets.into_iter().map(|t| (t.aged.uid, t.aged.mid)).collect();
        self.rows.forget_moved(email, &gone, &stragglers)?;
        Ok(answer(email, planned, moved, &stragglers, None))
    }

    /// One account's turn in the background round, on its gate as maintenance: it gives way to anyone holding the
    /// gate, and tries again next round. What moved changes the folders' counts.
    pub fn auto_one(&self, account: &SweptAccount) -> Result<(), Fault> {
        let Some(res) = self.boxes.on_gate_unless_held(&account.email, &mut || self.account(account, false))? else {
            return Ok(());
        };
        if let Some(class) = res.get("error").and_then(Value::as_str) {
            log::warning(TAG, "an account's turn failed", &[(Field::Why, class)], None);
            return Ok(());
        }
        let moved = res.get("moved").and_then(Value::as_u64).unwrap_or(0);
        if moved == 0 {
            return Ok(());
        }
        let moved = usize::try_from(moved).unwrap_or(usize::MAX);
        self.filing.folders_changed(&account.email, moved)?;
        log::info(TAG, "moved %(count)s expired message(s) to Trash", &[(Field::Count, &moved.to_string())]);
        Ok(())
    }

    /// `POST /api/rules` with `expire`: a person gives mail from `token`, one address or one domain, a shelf life of
    /// `hours`, in place of any it had, and 0 clears it. Clearing takes any shelf life kept before that was held to
    /// less, as removing a keep or a block does. It changes the rule book alone: no mail moves until a round, and
    /// keep and block stay as they were. `RuleChanged`, as a keep or a block answers.
    pub fn set(&self, token: Option<&str>, hours: Option<i64>) -> Result<Value, Failure> {
        let token = token_of(token.unwrap_or_default());
        let clears = hours == Some(0);
        let named = if clears { is_token(&token) } else { names_a_sender(&token) };
        if !named {
            return Err(Problem::refused(NOT_A_SENDER).into());
        }
        let Some(hours) = hours.filter(|h| clears || is_shelf_life(*h)) else {
            return Err(Problem::refused(NOT_HOURS).into());
        };
        self.rules.change(&mut |rules| {
            rules.set_expiry(&token, hours);
            Ok(())
        })?;
        Ok(json!({
            "ok": true,
            "token": token,
            "reclassified": 0,
            "rules": self.rules.load()?.to_json(),
        }))
    }

    /// One account's part of a preview, on its gate: what the rule on `token` would take of its INBOX now, or the
    /// class of why its server couldn't say.
    fn would_take(&self, account: &str, expire: &[(String, i64)], token: &str) -> Result<Vec<Expired>, &'static str> {
        let mut s = self.boxes.open(account)?;
        let taken = expired(&mut *s, expire, Some(token), self.clock.now().seconds(), &*self.zone);
        s.close(matches!(taken, Err(LiveError::Lost(_))));
        let mut taken = taken.map_err(LiveError::class)?;
        let leaving = self.rows.leaving(account).map_err(|fault| fault.class)?;
        taken.retain(|t| !leaving.contains(&t.aged.uid));
        Ok(taken)
    }

    /// `GET /api/rules/expiry`: what the next round would take under a shelf life of `hours` on `token`, were it set,
    /// with the other rules as they stand. Each account's INBOX is read live on its gate, as a round reads it, and
    /// nothing is saved or moved: how many, the newest `SHOWN` of them, and each account's count, or the class of why
    /// its server couldn't say.
    pub fn preview(&self, token: Option<&str>, hours: Option<i64>) -> Result<Value, Failure> {
        let token = token_of(token.unwrap_or_default());
        if !names_a_sender(&token) {
            return Err(Problem::refused(NOT_A_SENDER).into());
        }
        let Some(hours) = hours.filter(|h| is_shelf_life(*h)) else {
            return Err(Problem::refused(NOT_HOURS).into());
        };
        let mut rules = self.rules.load()?;
        rules.set_expiry(&token, hours);
        let expire = rules.expire_hours;
        let mut taken: Vec<(String, Expired)> = Vec::new();
        let mut results = Vec::new();
        for account in self.boxes.accounts()? {
            let email = account.email.as_str();
            let mut job = || match self.would_take(email, &expire, &token) {
                Ok(found) => {
                    let count = found.len();
                    taken.extend(found.into_iter().map(|t| (email.to_owned(), t)));
                    Ok(json!({"account": email, "count": count, "error": null}))
                }
                Err(class) => {
                    log::warning(TAG, "an account failed", &[(Field::Why, class)], None);
                    Ok(json!({"account": email, "count": 0, "error": class}))
                }
            };
            results.push(self.boxes.on_gate(email, &mut job)?);
        }
        taken.sort_by_key(|(_, t)| Reverse(t.aged.ts));
        let examples: Vec<Value> = taken
            .iter()
            .filter_map(|(account, t)| {
                let arrived = mm_kernel::when::iso(Moment::from_micros(t.aged.ts?.saturating_mul(1_000_000)));
                Some(json!({"account": account, "from_addr": t.aged.from, "subject": t.aged.subject,
                            "arrived": arrived}))
            })
            .take(SHOWN)
            .collect();
        Ok(json!({"token": token, "hours": hours, "count": taken.len(), "examples": examples, "results": results}))
    }

    /// One pass of the expiry rules over every account, when there are any: one account failing stops none of the
    /// others.
    pub fn round(&self) -> Result<(), Fault> {
        if self.rules.load()?.expire_hours.is_empty() {
            return Ok(());
        }
        for account in self.boxes.accounts()? {
            if let Err(fault) = self.auto_one(&account) {
                log::warning(TAG, "loop error", &[], Some(fault.class));
            }
        }
        Ok(())
    }
}

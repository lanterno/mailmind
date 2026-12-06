//! A webmail install's own settings, which its admin sets: the `install` block of the install home's
//! mailmind.config.json, beside nothing else of a person's. It holds no secret: the install's AI key is a sealed item
//! (`anthropic-api-key`), which each person's App reads by that name.
//!
//! ```json
//! {"install": {"ai": {"daily_limit_usd_default": 15.0},
//!              "people": {"<PersonId>": {"daily_limit_usd": 5.0}},
//!              "retention_days": 30,
//!              "accept_drop_until": "2026-12-08"}}
//! ```
//!
//! What a person's App may spend on AI in a day is at most what the admin set for them, else the install's default for
//! everyone, else $15 (`DEFAULT_DAILY_LIMIT_USD`). There is no cap across the install. How long a removed person's
//! folder is kept is `retention_days`: 30 when unset, and never under 7, read or written. `accept_drop_until` is the
//! admin saying that people missing from the directory are really gone, through the day it names, at most a week
//! ahead: a reconcile then takes a drop of more than one in five of the people (`reconcile`). Two runs on two days
//! remove someone, so it names a day after today. A value that can't be what it names (a hand edit) is its default, so
//! reading the file writes nothing.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use mm_accounts::ports::ConfigFile as _;
use mm_accounts::preferences::{AI_DAILY_LIMIT_MAX, DEFAULT_DAILY_LIMIT_USD};
use mm_kernel::errors::{Fault, Problem};
use mm_kernel::seams::Outside;
use mm_store::config::ConfigFile;
use serde_json::{Map, Value, json};

use crate::people::PersonId;

/// The block of the install's mailmind.config.json these settings are in.
pub const BLOCK: &str = "install";
/// How many days a removed person's folder is kept when the admin said nothing.
pub const RETENTION_DEFAULT: u32 = 30;
/// The fewest days a removed person's folder is kept, whatever the file says.
pub const RETENTION_FLOOR: u32 = 7;
/// What a dollar amount the admin sets past `AI_DAILY_LIMIT_MAX`, at or under nothing, is told.
const NOT_A_LIMIT: &str = "A daily AI limit is a number of dollars above 0 and at most 1000.";

/// The install's settings, in the install home's mailmind.config.json.
#[derive(Debug)]
pub struct InstallConfig {
    file: ConfigFile,
    /// One change at a time, so two admins' changes don't undo each other's.
    write: Mutex<()>,
}

impl InstallConfig {
    /// The settings in `home`'s mailmind.config.json, opened through `outside`.
    pub fn new(home: &Path, outside: Arc<dyn Outside>) -> InstallConfig {
        InstallConfig { file: ConfigFile::new(home.join("mailmind.config.json"), outside), write: Mutex::new(()) }
    }

    /// The block as it stands: empty when the file holds none, or can't be read.
    fn block(&self) -> Map<String, Value> {
        let raw = self.file.read().unwrap_or_default();
        match raw.get(BLOCK) {
            Some(Value::Object(block)) => block.clone(),
            _ => Map::new(),
        }
    }

    /// What everyone may spend on AI in a day unless the admin set otherwise for them.
    pub fn daily_limit_default(&self) -> f64 {
        let block = self.block();
        dollars(block.get("ai").and_then(|ai| ai.get("daily_limit_usd_default"))).unwrap_or(DEFAULT_DAILY_LIMIT_USD)
    }

    /// What `person` may spend on AI in a day at most: what the admin set for them, else the install's default.
    pub fn daily_limit(&self, person: &PersonId) -> f64 {
        let block = self.block();
        let theirs = block.get("people").and_then(|people| people.get(person.expose()));
        dollars(theirs.and_then(|them| them.get("daily_limit_usd"))).unwrap_or_else(|| self.daily_limit_default())
    }

    /// Set what `person` may spend on AI in a day at most, or with None go back to the install's default.
    pub fn set_daily_limit(&self, person: &PersonId, limit: Option<f64>) -> Result<(), Problem> {
        let limit = limit.map(checked).transpose()?;
        self.change(|block| {
            let people = object(block, "people");
            match limit {
                Some(limit) => {
                    object(people, person.expose()).insert("daily_limit_usd".into(), json!(limit));
                }
                None => {
                    if let Some(Value::Object(them)) = people.get_mut(person.expose()) {
                        them.remove("daily_limit_usd");
                    }
                }
            }
        })
    }

    /// Set what everyone may spend on AI in a day unless the admin set otherwise for them.
    pub fn set_daily_limit_default(&self, limit: f64) -> Result<(), Problem> {
        let limit = checked(limit)?;
        self.change(|block| {
            object(block, "ai").insert("daily_limit_usd_default".into(), json!(limit));
        })
    }

    /// How many days a removed person's folder is kept: 30 when unset, never under 7.
    pub fn retention_days(&self) -> u32 {
        let days = self.block().get("retention_days").and_then(Value::as_u64);
        days.map_or(RETENTION_DEFAULT, |days| u32::try_from(days).unwrap_or(u32::MAX).max(RETENTION_FLOOR))
    }

    /// The day, as written (`2026-12-08`), through which the admin accepts a large drop in the directory's listing.
    pub fn accept_drop_until(&self) -> Option<String> {
        self.block().get("accept_drop_until").and_then(Value::as_str).map(str::to_owned)
    }

    /// Keep removed people's folders `days` days, raised to 7: the days kept.
    pub fn set_retention_days(&self, days: u32) -> Result<u32, Problem> {
        let days = days.max(RETENTION_FLOOR);
        self.change(|block| {
            block.insert("retention_days".into(), json!(days));
        })?;
        Ok(days)
    }

    /// The block changed by `change` and written back, the rest of the file as it stands.
    fn change(&self, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), Problem> {
        let _writing = self.write.lock().unwrap_or_else(PoisonError::into_inner);
        let written = (|| -> Result<(), Fault> {
            let mut raw = self.file.read()?;
            raw.entry("accounts").or_insert_with(|| json!([]));
            change(object(&mut raw, BLOCK));
            self.file.write(&raw)
        })();
        written.map_err(|_| Problem::new(mm_kernel::errors::Kind::Unreadable, "The install's settings can't be kept."))
    }
}

/// The object `map` holds under `name`, made (or made again, over what was no object) if there is none.
fn object<'a>(map: &'a mut Map<String, Value>, name: &str) -> &'a mut Map<String, Value> {
    if !map.get(name).is_some_and(Value::is_object) {
        map.insert(name.to_owned(), Value::Object(Map::new()));
    }
    match map.get_mut(name) {
        Some(Value::Object(inner)) => inner,
        _ => unreachable!("an object was just put there"),
    }
}

/// Dollars a value says, when it is a positive, finite number no more than `AI_DAILY_LIMIT_MAX`; to the micro-dollar.
fn dollars(value: Option<&Value>) -> Option<f64> {
    let dollars = value.and_then(Value::as_f64).filter(|d| d.is_finite() && *d > 0.0 && *d <= AI_DAILY_LIMIT_MAX)?;
    Some((dollars * 1_000_000.0).round_ties_even() / 1_000_000.0)
}

/// `limit` when it can be a daily limit, to the micro-dollar.
fn checked(limit: f64) -> Result<f64, Problem> {
    dollars(Some(&json!(limit))).ok_or_else(|| Problem::refused(NOT_A_LIMIT))
}

/// What a person's App may spend on AI in a day at most, as the admin set it for them: read at each call, so a change
/// the admin makes reaches their App at once.
#[derive(Clone, Debug)]
pub struct AdminLimit {
    install: Arc<InstallConfig>,
    person: PersonId,
}

impl AdminLimit {
    pub fn new(install: Arc<InstallConfig>, person: PersonId) -> AdminLimit {
        AdminLimit { install, person }
    }

    /// The most this person may spend on AI in a day, in dollars.
    pub fn dollars(&self) -> f64 {
        self.install.daily_limit(&self.person)
    }
}

impl PartialEq for AdminLimit {
    fn eq(&self, other: &AdminLimit) -> bool {
        Arc::ptr_eq(&self.install, &other.install) && self.person == other.person
    }
}

impl Eq for AdminLimit {}

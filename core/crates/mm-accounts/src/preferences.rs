//! What a person has set for how MailMind looks and behaves: the "preferences" block of mailmind.config.json, beside
//! the accounts.
//!
//! A name the block doesn't hold, or holds something that can't be that preference (a hand edit), is that
//! preference's default, so a file with no block goes on exactly as before and reading one writes nothing. A change
//! names only what changes and leaves the rest of the file as it stands. The AI's daily limit is one more setting, but
//! the file keeps it at the top level, as it always did ("ai_daily_limit_usd"), where the Assistant reads it.
//!
//! A value is JSON as it parsed: an integer is a number written without a fraction or an exponent, and true is never
//! a number.
//!
//! AI's switch, AI mode, and its provider are preferences too (#49): whether AI is on, which provider answers, the
//! model asked (none: the provider's own) and where the provider is (none: its usual address). A change to another
//! provider that names no model or address of its own clears those, so one provider's never go to another. A model
//! on this Mac (`local`) is at an address on this Mac, or at its usual one: a server elsewhere is `compatible`, over
//! https. AI mode the file doesn't set is on when there is a key to ask with: one the file names for any provider, or
//! Claude's in ANTHROPIC_API_KEY. So whoever set Claude up keeps AI, and a fresh install starts with AI mode off.
//!
//! A person's time zone is one too: the IANA name their browser gives (`Europe/Lisbon`), or "" for the server's own. A
//! webmail person's App reads the clock in it; on a person's own machine the machine's zone stands. Only its shape is
//! judged here: whether the system has that zone is the server's to ask.

use mm_kernel::ai_provider::{self, AiProvider};
use mm_kernel::errors::Problem;
use mm_kernel::parsed::truthy;
use serde_json::{Map, Number, Value};

use crate::credential::api_key_who;

/// The Undo Send window, in seconds: its default, and the shortest and longest it may be.
pub const SEND_WINDOW: (i64, i64, i64) = (10, 5, 60);
/// At the file's top level, not in the block.
pub const AI_DAILY_LIMIT: &str = "ai_daily_limit_usd";
/// Dollars: past this is a slip of the keyboard, not a budget.
pub const AI_DAILY_LIMIT_MAX: f64 = 1000.0;
/// What the Assistant spends a day when the file names no limit it can read (decision D7).
pub const DEFAULT_DAILY_LIMIT_USD: f64 = 15.0;
const BLOCK: &str = "preferences";

/// What a preference is, and its default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A number of seconds in the Undo Send window.
    Seconds(i64),
    /// One of a closed set of words.
    Choice(&'static str, &'static [&'static str]),
    Flag(bool),
    /// A time of day, `HH:MM`.
    Time(&'static str),
    /// Dollars, as the AI's daily limit is: no default here, since the Assistant has its own.
    Dollars,
    /// A model's name, or "" for the provider's own: up to `MODEL_MOST` of `A-Za-z0-9._:/@+-`.
    Model,
    /// Where an AI provider is, or "" for its usual address: a URL `ai_provider::base_url` takes.
    BaseUrl,
    /// A time zone's IANA name, or "" for the server's own: up to `ZONE_MOST` of `A-Za-z0-9_+-` in parts split by `/`.
    Zone,
}

/// The longest model name a person may give, in characters.
pub const MODEL_MOST: usize = 200;
/// What a model on this Mac at an address off it is told.
pub const LOCAL_ELSEWHERE: &str = "A model on this Mac must be at 127.0.0.1, ::1 or localhost.";
/// The preferences that say whether AI answers (AI mode), who does, and how.
pub const AI_ENABLED: &str = "ai_enabled";
pub const AI_PROVIDER: &str = "ai_provider";
pub const AI_MODEL: &str = "ai_model";
pub const AI_BASE_URL: &str = "ai_base_url";
/// Replies drafted ahead for important mail, in the background and on viewing a message.
pub const DRAFT_AHEAD: &str = "draft_ahead";
/// The person's time zone, as their browser names it.
pub const TIME_ZONE: &str = "time_zone";
/// The longest time zone name a person may give, in characters: the longest IANA name is about half of it.
pub const ZONE_MOST: usize = 64;

/// Every preference the block may hold, in the order the page is told them, and what it is with nothing said.
const DEFAULTS: [(&str, Kind); 28] = [
    ("undo_send_seconds", Kind::Seconds(SEND_WINDOW.0)),
    ("density", Kind::Choice("comfortable", &["comfortable", "cozy", "compact"])),
    ("high_contrast", Kind::Flag(false)),
    // auto: Night while the system is dark, else by the clock; a fresh install's, and a choice the file holds stands
    ("theme", Kind::Choice("auto", &["auto", "day", "dusk", "night"])),
    ("read_width", Kind::Choice("medium", &["narrow", "medium", "wide"])),
    ("read_size", Kind::Choice("m", &["s", "m", "l", "xl"])),
    ("read_font", Kind::Choice("sans", &["sans", "serif", "mono"])),
    ("mail_colors", Kind::Choice("auto", &["auto", "dark", "original"])),
    ("single_keys", Kind::Flag(true)),
    ("conversations", Kind::Flag(true)),
    ("search_scope", Kind::Choice("all", &["all", "account"])),
    ("draft_tone", Kind::Choice("balanced", &["brief", "balanced", "warm", "formal"])),
    ("notify_new_mail", Kind::Flag(true)),
    ("notify_meetings", Kind::Flag(true)),
    ("quiet_hours", Kind::Flag(false)),
    ("quiet_from", Kind::Time("22:00")),
    ("quiet_until", Kind::Time("07:00")),
    // the first-run guide has been offered, here and in any browser from now on
    ("guide_offered", Kind::Flag(false)),
    ("morning_brief", Kind::Flag(false)),
    // the week's review written ahead on Monday morning, and read all week
    ("weekly_review", Kind::Flag(false)),
    ("auto_tidy", Kind::Flag(false)),
    // replies drafted ahead for important mail, in the background and on viewing it
    (DRAFT_AHEAD, Kind::Flag(false)),
    // AI mode, who answers, the model asked and where the provider is (#49); AI mode the file doesn't set is on
    // where there is a key (`ai_mode_unset`)
    (AI_ENABLED, Kind::Flag(false)),
    ("gentlemail_cloud_ai", Kind::Flag(false)),
    (AI_PROVIDER, Kind::Choice("anthropic", &AiProvider::IDS)),
    (AI_MODEL, Kind::Model),
    (AI_BASE_URL, Kind::BaseUrl),
    // the zone a webmail person's App reads the clock in, as their browser names it: "" for the server's own
    (TIME_ZONE, Kind::Zone),
];

/// The names a change may name and what each is, in the order a request's schema declares them: every preference,
/// then the AI's daily limit. A change is checked, and written, in this order.
pub fn changeable() -> impl Iterator<Item = (&'static str, Kind)> {
    DEFAULTS.iter().copied().chain([(AI_DAILY_LIMIT, Kind::Dollars)])
}

/// Each name an import may hold (`importable`): every preference, and not the AI's daily limit, which no browser kept.
pub fn held_names() -> [&'static str; DEFAULTS.len()] {
    DEFAULTS.map(|(name, _)| name)
}

fn default_of(name: &str) -> Option<Kind> {
    DEFAULTS.iter().find(|(n, _)| *n == name).map(|(_, d)| *d)
}

/// What a value of `name` that can't be one is told.
fn refusal(name: &str) -> String {
    match name {
        "undo_send_seconds" => {
            format!("The Undo Send window must be {} to {} seconds.", SEND_WINDOW.1, SEND_WINDOW.2)
        }
        AI_DAILY_LIMIT => format!("The AI daily limit must be more than $0 and at most ${AI_DAILY_LIMIT_MAX:.0}."),
        "quiet_from" => "Quiet hours need a time such as 22:00.".to_owned(),
        "quiet_until" => "Quiet hours need a time such as 07:00.".to_owned(),
        AI_MODEL => {
            format!(
                "The AI model\u{2019}s name must be up to {MODEL_MOST} letters, digits and . _ : / @ + - characters."
            )
        }
        AI_BASE_URL => format!(
            "The AI service\u{2019}s URL must be https, or http on this Mac, in at most {} characters, with no user, \
             password, query or fragment.",
            ai_provider::BASE_URL_MOST
        ),
        TIME_ZONE => "That isn\u{2019}t a time zone\u{2019}s name, such as Europe/Lisbon.".to_owned(),
        _ => format!("That can\u{2019}t be the {name} setting."),
    }
}

/// An integer as JSON writes one: with neither a fraction nor an exponent.
fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) if !n.is_f64() => n.as_i64().or_else(|| n.as_u64().map(|_| i64::MAX)),
        _ => None,
    }
}

/// `HH:MM`, from 00:00 to 23:59.
fn is_clock(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && matches!((b[0], b[1]), (b'0' | b'1', b'0'..=b'9') | (b'2', b'0'..=b'3'))
        && matches!(b[3], b'0'..=b'5')
        && b[4].is_ascii_digit()
}

/// A model's name as a person may give one, "" for the provider's own.
fn is_model(text: &str) -> bool {
    text.chars().count() <= MODEL_MOST && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:/@+-".contains(&b))
}

/// A time zone's IANA name as a browser gives one: parts of `A-Za-z0-9_+-` split by `/`, none empty, the first not a
/// sign, so it never climbs out of the zone files or names a rule (`EST5EDT,M3.2.0,M11.1.0` has a comma) in their
/// place. "" is the server's own zone.
pub fn is_zone_name(text: &str) -> bool {
    text.is_empty()
        || (text.len() <= ZONE_MOST
            && !text.starts_with(['+', '-'])
            && text
                .split('/')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))))
}

/// Whether `value` can be the preference `name`, as a request or a file edited by hand may say it.
fn takes(name: &str, value: &Value) -> bool {
    if name == AI_DAILY_LIMIT {
        return match value {
            Value::Number(n) => n.as_f64().is_some_and(|v| v.is_finite() && v > 0.0 && v <= AI_DAILY_LIMIT_MAX),
            _ => false,
        };
    }
    match default_of(name) {
        Some(Kind::Seconds(_)) => integer(value).is_some_and(|v| (SEND_WINDOW.1..=SEND_WINDOW.2).contains(&v)),
        Some(Kind::Choice(_, choices)) => value.as_str().is_some_and(|v| choices.contains(&v)),
        Some(Kind::Time(_)) => value.as_str().is_some_and(is_clock),
        Some(Kind::Flag(_)) => value.is_boolean(),
        Some(Kind::Model) => value.as_str().is_some_and(is_model),
        Some(Kind::BaseUrl) => value.as_str().is_some_and(|v| v.is_empty() || ai_provider::base_url(v).is_some()),
        Some(Kind::Zone) => value.as_str().is_some_and(is_zone_name),
        Some(Kind::Dollars) | None => false,
    }
}

fn block_of(raw: &Map<String, Value>) -> Option<&Map<String, Value>> {
    raw.get(BLOCK).and_then(Value::as_object)
}

/// What the file says of one preference, or None where it says nothing that preference can be.
pub fn said<'a>(raw: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    block_of(raw).and_then(|block| block.get(name)).filter(|value| takes(name, value))
}

/// `value` as the file keeps it and a reader is given it: an address without its trailing `/`.
fn kept(kind: Kind, value: &Value) -> Value {
    match (kind, value.as_str()) {
        (Kind::BaseUrl, Some(url)) => Value::from(url.trim_end_matches('/')),
        _ => value.clone(),
    }
}

/// Whether AI mode is on where the file doesn't set it: when the file names a key for any provider, wherever it keeps
/// it, or the environment gives Claude's (`key_in_environment`).
pub fn ai_mode_unset(raw: &Map<String, Value>, key_in_environment: bool) -> bool {
    key_in_environment || AiProvider::ALL.into_iter().any(|p| raw.get(api_key_who(p)).is_some_and(truthy))
}

/// Every preference as it stands: what the file says where that can be it, and else the default. It never fails. AI
/// mode the file doesn't set is `ai_mode_unset`'s, and a model on this Mac at an address off it (a hand edit) is at
/// its usual address.
pub fn read(raw: &Map<String, Value>, key_in_environment: bool) -> Map<String, Value> {
    let mut read: Map<String, Value> = DEFAULTS
        .iter()
        .map(|(name, default)| {
            let value = said(raw, name).map(|v| kept(*default, v)).unwrap_or_else(|| match default {
                Kind::Seconds(seconds) => Value::from(*seconds),
                Kind::Choice(word, _) | Kind::Time(word) => Value::from(*word),
                Kind::Flag(flag) => Value::Bool(*flag),
                Kind::Model | Kind::BaseUrl | Kind::Zone => Value::from(""),
                Kind::Dollars => Value::Null,
            });
            ((*name).to_owned(), value)
        })
        .collect();
    if said(raw, AI_ENABLED).is_none() {
        read.insert(AI_ENABLED.to_owned(), Value::Bool(ai_mode_unset(raw, key_in_environment)));
    }
    let local = read.get(AI_PROVIDER).and_then(Value::as_str) == Some(AiProvider::Local.id());
    let url = read.get(AI_BASE_URL).and_then(Value::as_str).unwrap_or_default();
    if local && !url.is_empty() && !ai_provider::on_this_machine(url) {
        read.insert(AI_BASE_URL.to_owned(), Value::from(""));
    }
    read
}

/// Of what a person asked, what is a preference, or why not: one value no preference can be refuses the whole
/// request, so a change is all or nothing. A name that is no preference is ignored, as a request's other unknown
/// names are. `asked` is in the order `changeable` names them.
pub fn changes(asked: &Map<String, Value>) -> Result<Map<String, Value>, Problem> {
    let mut wanted = Map::new();
    for (name, value) in asked {
        if name != AI_DAILY_LIMIT && default_of(name).is_none() {
            continue;
        }
        if !takes(name, value) {
            return Err(Problem::refused(refusal(name)));
        }
        let value = default_of(name).map_or_else(|| value.clone(), |kind| kept(kind, value));
        wanted.insert(name.clone(), value);
    }
    Ok(wanted)
}

/// The provider the file chooses now: what it says, where that can be one, else Claude.
pub fn provider(raw: &Map<String, Value>) -> AiProvider {
    said(raw, AI_PROVIDER).and_then(Value::as_str).and_then(AiProvider::parse).unwrap_or(AiProvider::DEFAULT)
}

/// `wanted`, where it changes the provider to another than the file chooses, with the model and the address it
/// doesn't name itself cleared, so one provider's model and address never go to another.
pub fn switching(mut wanted: Map<String, Value>, raw: &Map<String, Value>) -> Map<String, Value> {
    let to = wanted.get(AI_PROVIDER).and_then(Value::as_str).and_then(AiProvider::parse);
    if to.is_some_and(|to| to != provider(raw)) {
        for name in [AI_MODEL, AI_BASE_URL] {
            wanted.entry(name).or_insert_with(|| Value::from(""));
        }
    }
    wanted
}

/// `wanted`, unless it leaves a model on this Mac at an address off it, which is refused in words. What doesn't
/// name the provider or the address changes neither, and is never refused for them.
pub fn on_this_mac(wanted: Map<String, Value>, raw: &Map<String, Value>) -> Result<Map<String, Value>, Problem> {
    if !wanted.contains_key(AI_PROVIDER) && !wanted.contains_key(AI_BASE_URL) {
        return Ok(wanted);
    }
    let local = wanted.get(AI_PROVIDER).and_then(Value::as_str).and_then(AiProvider::parse).unwrap_or(provider(raw))
        == AiProvider::Local;
    let url = match wanted.get(AI_BASE_URL) {
        Some(url) => url.as_str().unwrap_or_default().to_owned(),
        None => read(raw, false).get(AI_BASE_URL).and_then(Value::as_str).unwrap_or_default().to_owned(),
    };
    if local && !url.is_empty() && !ai_provider::on_this_machine(&url) {
        return Err(Problem::refused(LOCAL_ELSEWHERE));
    }
    Ok(wanted)
}

/// Of what a browser held under its old keys, what can be a preference and isn't one yet. What the file already
/// says stands: the first browser to bring a value in sets it, and the next can't move it.
pub fn importable(held: &Map<String, Value>, raw: &Map<String, Value>) -> Map<String, Value> {
    held.iter()
        .filter(|(name, value)| default_of(name).is_some() && takes(name, value) && said(raw, name).is_none())
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Write `wanted` into the file's contents, and nothing else. The block comes to be only when a preference goes in
/// it.
pub fn apply(raw: &mut Map<String, Value>, wanted: &Map<String, Value>) {
    for (name, value) in wanted {
        if name == AI_DAILY_LIMIT {
            raw.insert(name.clone(), value.clone());
            continue;
        }
        if !raw.get(BLOCK).is_some_and(Value::is_object) {
            raw.insert(BLOCK.to_owned(), Value::Object(Map::new()));
        }
        if let Some(Value::Object(block)) = raw.get_mut(BLOCK) {
            block.insert(name.clone(), value.clone());
        }
    }
}

/// The AI's daily limit in dollars as the Assistant reads the file's "ai_daily_limit_usd": the number it holds (true
/// is 1, false is 0, and text is read as the number it writes), when that is positive and finite, else the default;
/// to the micro-dollar, rounded half to even.
pub fn daily_limit_usd(raw: &Map<String, Value>) -> f64 {
    let read = match raw.get(AI_DAILY_LIMIT) {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        Some(Value::String(s)) => number_written(s),
        _ => None,
    };
    let dollars = read.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(DEFAULT_DAILY_LIMIT_USD);
    (dollars * 1_000_000.0).round_ties_even() / 1_000_000.0
}

/// The number a text writes: surrounding whitespace dropped, an underscore allowed only between two digits.
fn number_written(text: &str) -> Option<f64> {
    let text = mm_kernel::text::strip(text);
    let b = text.as_bytes();
    let underscores_fit = b.iter().enumerate().all(|(i, c)| {
        *c != b'_' || (i > 0 && b[i - 1].is_ascii_digit() && b.get(i + 1).is_some_and(u8::is_ascii_digit))
    });
    if !underscores_fit {
        return None;
    }
    text.replace('_', "").parse::<f64>().ok()
}

/// A number a request gave in dollars, as a float, as the schema's `Dollars` makes it.
pub fn dollars(value: f64) -> Value {
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

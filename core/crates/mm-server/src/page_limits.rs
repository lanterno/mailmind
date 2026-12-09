//! The limits the page holds a person to before it asks, each the server's own constant, which its use case enforces,
//! and what each preference is with nothing said.
//!
//! `just gen-api` writes them into web/src/lib/api/limits.gen.ts (`mailmind-server page-limits` prints that module),
//! and `just check-web` fails when the file no longer matches, so the page keeps no copy of one: a limit that changes
//! here changes there with the next `just gen-api`. The Mac app's types take the limits the same way, as JSON
//! (`mailmind-server page-limits --json`). Nothing serves them: they are fixed for a build, as the API's types are,
//! and a tab of another build offers a reload. A limit the page doesn't hold anyone to stays out.

use mm_accounts::preferences;
use serde_json::{Map, Value};

/// Every limit, by the name the page knows it by, in the order the module lists them.
pub fn limits() -> [(&'static str, u64); 13] {
    [
        // the longest an AI service's URL may be
        ("ai_base_url_chars", mm_kernel::ai_provider::BASE_URL_MOST as u64),
        // the most a person may set the AI's daily limit to, in dollars
        ("ai_daily_limit_usd", preferences::AI_DAILY_LIMIT_MAX as u64),
        // the longest an AI model's name may be
        ("ai_model_chars", preferences::MODEL_MOST as u64),
        // what one message's files may come to, decoded
        ("attach_bytes", mm_compose::spec::MAX_ATTACH_BYTES as u64),
        // the rows one /api/command/file (or /api/bulk/file) may name: the page sends more as more requests
        ("bulk_rows", mm_mailbox::filing::BULK_MAX as u64),
        // what is read of a person's word on what a drafted reply should say
        ("instruction_chars", mm_assistant::prompts::INSTRUCTION_MAX as u64),
        // the most a place's route may come to as JSON: a longer one lasts only as long as the page
        ("place_bytes", mm_store::places::MOST_BYTES as u64),
        // the places one /api/places may name: the page sends more as more requests
        ("places_at_once", mm_store::places::MOST_AT_ONCE as u64),
        // the fewest days the install's admin may keep a removed person's mail
        ("retention_days_fewest", u64::from(crate::install_config::RETENTION_FLOOR)),
        // the most days they may keep it
        ("retention_days_most", crate::routes::admin::RETENTION_MOST.unsigned_abs()),
        // the copies one /api/command/snooze (or /api/snooze) may name: the page sends more as more requests
        ("snooze_copies", mm_attention::snoozing::BULK_CAP as u64),
        // the most seconds a person may set Undo Send's window to
        ("undo_send_longest", preferences::SEND_WINDOW.2 as u64),
        // the fewest: the window itself is read off each send's answer, not fixed for a build
        ("undo_send_shortest", preferences::SEND_WINDOW.1 as u64),
    ]
}

/// What each preference is with nothing said, in the order the page is told them, then the AI's daily limit: the page
/// starts from the server's own defaults and keeps no copy of them.
pub fn preference_defaults() -> Map<String, Value> {
    let mut defaults = preferences::read(&Map::new(), false);
    defaults.insert(
        preferences::AI_DAILY_LIMIT.to_owned(),
        preferences::dollars(mm_assistant::limits::DEFAULT_DAILY_LIMIT_USD),
    );
    defaults
}

/// web/src/lib/api/limits.gen.ts, whole: each limit and each default as one constant.
pub fn module() -> String {
    let said: String = limits().iter().map(|(name, value)| format!("  {name}: {value},\n")).collect();
    let defaults: String = preference_defaults().iter().map(|(name, value)| format!("  {name}: {value},\n")).collect();
    format!(
        "// Written by `just gen-api` from core/crates/mm-server/src/page_limits.rs: the limits the page holds a person \
         to and what each\n// preference is with nothing said, each the server's own. Never edit it by hand: `just \
         check-web` fails when it no longer matches.\nexport const LIMITS = {{\n{said}}} as const;\n\nexport const \
         PREFERENCE_DEFAULTS = {{\n{defaults}}} as const;\n"
    )
}

/// The same, as JSON: `{"limits": {...}, "preference_defaults": {...}}`, each in the module's order.
pub fn json() -> Value {
    let limits: Map<String, Value> =
        limits().iter().map(|(name, value)| ((*name).to_owned(), Value::from(*value))).collect();
    let mut said = Map::new();
    said.insert("limits".to_owned(), Value::Object(limits));
    said.insert("preference_defaults".to_owned(), Value::Object(preference_defaults()));
    Value::Object(said)
}

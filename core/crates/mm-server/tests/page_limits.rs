//! The limits the page holds a person to, as `just gen-api` writes them for the page and for the Mac app.

use mm_accounts::preferences;
use mm_server::page_limits;
use serde_json::Value;

#[test]
fn each_limit_is_named_once_in_the_order_the_page_reads_them() {
    let names: Vec<&str> = page_limits::limits().iter().map(|(name, _)| *name).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(names, sorted);
}

#[test]
fn a_limit_is_the_constant_its_use_case_enforces() {
    let limit = |name: &str| page_limits::limits().iter().find(|(n, _)| *n == name).map(|(_, value)| *value);
    assert_eq!(limit("bulk_rows"), Some(mm_mailbox::filing::BULK_MAX as u64));
    assert_eq!(limit("attach_bytes"), Some(25 << 20));
    assert_eq!(limit("undo_send_shortest"), Some(5));
    assert_eq!(limit("undo_send_longest"), Some(60));
    assert_eq!(limit("ai_daily_limit_usd"), Some(1000));
    assert_eq!(limit("retention_days_fewest"), Some(u64::from(mm_server::install_config::RETENTION_FLOOR)));
    assert_eq!(limit("retention_days_fewest"), Some(7));
    assert_eq!(limit("retention_days_most"), Some(3650));
}

#[test]
fn the_defaults_are_every_preference_with_nothing_said_then_the_daily_limit() {
    let defaults = page_limits::preference_defaults();
    let names: Vec<&str> = defaults.keys().map(String::as_str).collect();
    let changeable: Vec<&str> = preferences::changeable().map(|(name, _)| name).collect();
    assert_eq!(names, changeable);
    assert_eq!(defaults.get("undo_send_seconds"), Some(&Value::from(10)));
    assert_eq!(defaults.get("theme"), Some(&Value::from("auto")));
    assert_eq!(defaults.get("ai_enabled"), Some(&Value::Bool(false)));
    assert_eq!(defaults.get("ai_daily_limit_usd").and_then(Value::as_f64), Some(15.0));
}

#[test]
fn the_module_is_the_two_constants_the_page_imports() {
    let module = page_limits::module();
    assert!(module.starts_with("// Written by `just gen-api` from core/crates/mm-server/src/page_limits.rs"));
    assert!(module.contains("export const LIMITS = {\n  ai_base_url_chars: 500,\n"));
    assert!(module.contains(
        "\n  undo_send_shortest: 5,\n} as const;\n\nexport const PREFERENCE_DEFAULTS = {\n  undo_send_seconds: 10,\n"
    ));
    assert!(module.contains("  density: \"comfortable\",\n"));
    assert!(module.ends_with("  ai_daily_limit_usd: 15.0,\n} as const;\n"));
}

#[test]
fn the_json_says_what_the_module_says() {
    let json = page_limits::json();
    let limits = json.get("limits").and_then(Value::as_object).expect("limits");
    assert_eq!(limits.len(), page_limits::limits().len());
    for (name, value) in page_limits::limits() {
        assert_eq!(limits.get(name), Some(&Value::from(value)));
    }
    assert_eq!(json.get("preference_defaults"), Some(&Value::Object(page_limits::preference_defaults())));
}

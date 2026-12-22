//! The search grammar: what a query reads as, on a machine whose zone is UTC.

use mm_discovery::query::{Kind, MAX_CHARS, QuerySpec, Value, Wall};

type Read = (Kind, Option<Value>, Option<&'static str>, bool, bool);

/// UTC: the moment a wall-clock time names there.
fn utc(wall: Wall) -> Option<i64> {
    let month = i64::from(wall.month);
    let year = i64::from(wall.year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(wall.day) - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    Some(days * 86_400 + i64::from(wall.hour * 3600 + wall.minute * 60 + wall.second))
}

fn parsed(text: &str) -> Vec<Read> {
    QuerySpec::parse(text, utc).clauses.into_iter().map(|c| (c.kind, c.value, c.field, c.negated, c.narrows)).collect()
}

fn words(text: &str) -> Option<Value> {
    Some(Value::Text(text.to_owned()))
}

fn text(found: &str) -> Read {
    (Kind::Text, words(found), None, false, true)
}

fn at(kind: Kind, seconds: i64) -> Vec<Read> {
    vec![(kind, Some(Value::Seconds(seconds)), None, false, true)]
}

#[test]
fn each_operator_reads_into_its_clause() {
    let cases: [(&str, Read); 22] = [
        ("hello", text("hello")),
        ("from:lin", (Kind::Field, words("lin"), Some("from"), false, true)),
        ("FROM:Lin", (Kind::Field, words("Lin"), Some("from"), false, true)),
        ("from:", text("from:")),
        ("is:UNREAD", (Kind::Flag, None, Some("unread"), false, true)),
        ("is:read", (Kind::Flag, None, Some("read"), false, false)),
        ("is:snoozed", (Kind::Snoozed, None, None, false, false)),
        ("is:newsletter", (Kind::Bucket, words("newsletters/marketing"), None, false, true)),
        ("is:personal", (Kind::Bucket, words("personal/protected"), None, false, false)),
        ("is:nothing", text("is:nothing")),
        ("bucket:receipts", (Kind::Bucket, words("receipts/transactional"), None, false, true)),
        ("bucket:Anything", (Kind::Bucket, words("anything"), None, false, true)),
        ("category:Finance", (Kind::Category, words("finance"), None, false, true)),
        ("label:Travel", (Kind::Label, words("Travel"), None, false, true)),
        ("label:\"Two words\"", (Kind::Label, words("Two words"), None, false, true)),
        ("has:Attachment", (Kind::Attachment, None, None, false, true)),
        ("has:pdf", text("has:pdf")),
        ("in:Archive", (Kind::Folder, words("Archive"), None, false, false)),
        ("account:bea@example.test", (Kind::Account, words("bea@example.test"), None, false, false)),
        ("-in:Trash", (Kind::Folder, words("Trash"), None, true, false)),
        ("-is:snoozed", (Kind::Snoozed, None, None, true, false)),
        ("from:\"Ada L\"", (Kind::Field, words("Ada L"), Some("from"), false, true)),
    ];
    for (query, want) in cases {
        assert_eq!(parsed(query), vec![want], "{query:?}");
    }
    assert_eq!(parsed("in:Sent Items"), vec![(Kind::Folder, words("Sent"), None, false, false), text("Items")]);
}

#[test]
fn starred_is_flagged_as_the_app_calls_it() {
    let flagged = parsed("is:flagged");
    assert_eq!(flagged, vec![(Kind::Flag, None, Some("flagged"), false, true)]);
    assert_eq!(parsed("is:starred"), flagged);
    assert_eq!(parsed("is:Starred"), flagged);
    assert_eq!(parsed("-is:starred"), vec![(Kind::Flag, None, Some("flagged"), true, true)]);
    // Only `is:` takes it: anywhere else it is a word to find.
    assert_eq!(parsed("starred"), vec![text("starred")]);
    assert_eq!(parsed("has:starred"), vec![text("has:starred")]);
}

#[test]
fn a_dash_negates_what_follows_it() {
    assert_eq!(parsed("-hello"), vec![(Kind::Text, words("hello"), None, true, true)]);
    assert_eq!(parsed("-"), vec![text("-")]);
    assert_eq!(parsed("--x"), vec![(Kind::Text, words("-x"), None, true, true)]);
    assert_eq!(parsed("-\"a b\""), vec![(Kind::Text, words("a b"), None, true, true)]);
}

#[test]
fn quotes_keep_a_phrase_and_a_backslash_keeps_what_follows_it() {
    assert_eq!(parsed("\"a phrase\""), vec![text("a phrase")]);
    assert_eq!(parsed("x\"y z\"w"), vec![text("xy zw")]);
    // A quoted empty word, and one of only space, say nothing.
    assert_eq!(parsed("\"\" '' \" \""), vec![]);
    // Outside quotes a backslash keeps any character; inside double quotes only a quote or a backslash, and
    // inside single quotes nothing.
    assert_eq!(parsed("a\\b"), vec![text("ab")]);
    assert_eq!(parsed("\\ a"), vec![text(" a")]);
    assert_eq!(parsed("\"\\\"a\\\"\""), vec![text("\"a\"")]);
    assert_eq!(parsed("\"a\\b\""), vec![text("a\\b")]);
    assert_eq!(parsed("'\\'"), vec![text("\\")]);
}

#[test]
fn words_part_only_at_a_space_a_tab_cr_and_lf() {
    assert_eq!(parsed("a\tb\rc\nd"), vec![text("a"), text("b"), text("c"), text("d")]);
    for inside in ["a\u{b}b", "a\u{a0}b", "a\u{1c}b", "a\u{3000}b"] {
        assert_eq!(parsed(inside), vec![text(inside)]);
    }
    assert_eq!(parsed("caf\u{e9} \u{2615} \u{200b}"), vec![text("caf\u{e9}"), text("\u{2615}"), text("\u{200b}")]);
}

#[test]
fn an_open_quote_or_a_last_backslash_leaves_the_words_between_any_space() {
    assert_eq!(parsed("\"lunch plans"), vec![text("\"lunch"), text("plans")]);
    assert_eq!(parsed("'open \u{85} split\u{3000}here"), vec![text("'open"), text("split"), text("here")]);
    assert_eq!(parsed("a\\"), vec![text("a\\")]);
    assert_eq!(parsed("\"a\\"), vec![text("\"a\\")]);
}

#[test]
fn space_is_unicodes_white_space() {
    assert_eq!(parsed("\u{85}\u{3000}from:lin\u{2003} "), vec![(Kind::Field, words("lin"), Some("from"), false, true)]);
    let spaces = "\t\n\u{b}\u{c}\r \u{85}\u{a0}\u{1680}\u{2000}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}";
    assert_eq!(QuerySpec::parse(spaces, utc), QuerySpec::default());
    // A zero-width space is not space, and nor are the information separators.
    assert_eq!(parsed("\u{200b}"), vec![text("\u{200b}")]);
    assert_eq!(parsed("\u{1c}from:lin"), vec![text("\u{1c}from:lin")]);
}

#[test]
fn a_query_is_cut_at_max_chars_after_the_space_around_it() {
    let a = "a".repeat(MAX_CHARS + 50);
    assert_eq!(parsed(&format!("\u{3000}{a}")), vec![text(&a[..MAX_CHARS])]);
    // The cut leaves a backslash last, and the words are what's between the spaces.
    let backslash = format!("{}\\ b", "a".repeat(MAX_CHARS - 1));
    assert_eq!(parsed(&backslash), vec![text(&backslash[..MAX_CHARS])]);
    // The cut leaves a quote open.
    let open = format!("   {}\"y z", "x".repeat(MAX_CHARS - 2));
    assert_eq!(parsed(&open), vec![text(&format!("{}\"y", "x".repeat(MAX_CHARS - 2)))]);
    let quote = format!("{} \"a b", "x".repeat(MAX_CHARS - 3));
    assert_eq!(parsed(&quote), vec![text(&"x".repeat(MAX_CHARS - 3)), text("\"a")]);
}

#[test]
fn a_word_is_lowercased_by_its_full_mapping() {
    // A Kelvin sign lowercases to k, so it names an operator and a bucket.
    assert_eq!(parsed("BUC\u{212a}ET:x"), vec![(Kind::Bucket, words("x"), None, false, true)]);
    assert_eq!(parsed("is:mar\u{212a}eting"), vec![(Kind::Bucket, words("newsletters/marketing"), None, false, true)]);
    let category = |found: &str| vec![(Kind::Category, words(found), None, false, true)];
    assert_eq!(parsed("category:\u{130}stanbul"), category("i\u{307}stanbul"));
    // A capital sigma that ends a word is a final sigma, past case-ignorable characters.
    assert_eq!(parsed("category:\u{3a3}\u{391}\u{3a3}"), category("\u{3c3}\u{3b1}\u{3c2}"));
    assert_eq!(
        parsed("bucket:\u{3a3}\u{391}\u{345}\u{3a3}\u{345}"),
        vec![(Kind::Bucket, words("\u{3c3}\u{3b1}\u{345}\u{3c2}\u{345}"), None, false, true)]
    );
    // A sigma after a letter with no case is no final one.
    assert_eq!(parsed("category:\u{5d0}\u{3a3}"), category("\u{5d0}\u{3c3}"));
}

#[test]
fn a_day_is_from_the_midnight_the_zone_places() {
    assert_eq!(parsed("after:2026-11-02"), at(Kind::After, 1_793_577_600));
    assert_eq!(parsed("before:1970-01-02"), at(Kind::Before, 86_400));
    assert_eq!(parsed("after:2024-02-29"), at(Kind::After, 1_709_164_800));
    assert_eq!(parsed("before:0001-01-01"), at(Kind::Before, -62_135_596_800));
    let an_hour_ahead = |wall| utc(wall).map(|seconds| seconds - 3600);
    let spec = QuerySpec::parse("after:2026-11-02", an_hour_ahead);
    assert_eq!(spec.clauses[0].value, Some(Value::Seconds(1_793_577_600 - 3600)));
    // A day the zone can't place says nothing.
    assert_eq!(QuerySpec::parse("after:2026-11-02 lunch", |_| None).clauses.len(), 1);
}

#[test]
fn only_a_day_written_yyyy_mm_dd_is_a_date_and_anything_else_is_left_out() {
    for query in [
        "before:someday",
        // A time, with an offset or without, and the other forms ISO 8601 has.
        "before:2026-11-02T09:00:00+00:00",
        "after:2026-11-02T09:30",
        "after:2026-11-02T12:00Z",
        "after:20261102",
        "after:2026-W45",
        "after:2026-W45-1",
        "after:2026-306",
        // Not quite the form.
        "after:2026-1-2",
        "after:26-11-02",
        "after:2026/11/02",
        "after:+2026-11-02",
        "after:2026-11-02T",
        "after:\u{ff12}026-11-02",
        // A day the calendar doesn't have.
        "after:2026-13-01",
        "after:2026-00-10",
        "after:2026-11-00",
        "after:2026-11-31",
        "after:2026-02-29",
        "after:2100-02-29",
        "after:0000-01-01",
    ] {
        assert_eq!(parsed(query), vec![], "{query:?}");
    }
    assert_eq!(parsed("before:"), vec![text("before:")]);
    assert_eq!(parsed("after:2026-11-02 12:00"), [at(Kind::After, 1_793_577_600), vec![text("12:00")]].concat());
}

#[test]
fn parse_with_reads_dates_as_it_is_told() {
    let spec = QuerySpec::parse_with("before:soon -after:later", |written| (written == "soon").then_some(7));
    let read: Vec<_> = spec.clauses.into_iter().map(|c| (c.kind, c.value, c.negated)).collect();
    assert_eq!(read, vec![(Kind::Before, Some(Value::Seconds(7)), false)]);
}

#[test]
fn what_a_query_says_about_itself() {
    let spec = |text| QuerySpec::parse(text, utc);
    for narrow in
        ["from:lin", "lin", "is:unread", "is:receipts", "has:attachment", "after:2026-01-01", "-from:bea from:lin"]
    {
        assert!(spec(narrow).narrows(), "{narrow:?}");
    }
    for wide in ["", "in:INBOX", "account:ada@example.test", "is:read", "is:snoozed", "is:personal", "-lin", "-is:junk"]
    {
        assert!(!spec(wide).narrows(), "{wide:?}");
    }
    assert!(spec("from:lin in:Archive").names_folder());
    assert!(!spec("from:lin -in:Archive").names_folder());
    assert!(spec("from:lin is:snoozed").finds_snoozed() && !spec("-is:snoozed").finds_snoozed());
    assert!(!spec("from:lin").finds_snoozed());
}

#[test]
fn each_kind_has_its_name() {
    let kinds = [
        (Kind::Text, "text"),
        (Kind::Field, "field"),
        (Kind::Flag, "flag"),
        (Kind::Snoozed, "snoozed"),
        (Kind::Bucket, "bucket"),
        (Kind::Category, "category"),
        (Kind::Attachment, "attachment"),
        (Kind::Folder, "folder"),
        (Kind::Label, "label"),
        (Kind::Account, "account"),
        (Kind::Before, "before"),
        (Kind::After, "after"),
    ];
    for (kind, name) in kinds {
        assert_eq!(kind.name(), name);
    }
}

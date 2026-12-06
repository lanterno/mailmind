//! The environment as a program prints it: the names it holds, never a value, which may be a secret. And what some
//! variables are read as.

#![allow(clippy::unwrap_used)]

use mm_server::environment::Environment;

#[test]
fn printing_the_environment_names_its_variables_and_shows_no_value() {
    let key = "5e".repeat(32);
    let env = Environment::from_pairs([
        ("MAILMIND_DB_KEY", key.as_str()),
        ("ANTHROPIC_API_KEY", "sk-ant-not-a-real-key"),
        ("MAILMIND_PROFILE", "full"),
    ]);
    let shown = format!("{env:?}");
    for name in ["MAILMIND_DB_KEY", "ANTHROPIC_API_KEY", "MAILMIND_PROFILE"] {
        assert!(shown.contains(name), "{shown}");
    }
    for value in [key.as_str(), "sk-ant-not-a-real-key", "full"] {
        assert!(!shown.contains(value), "{shown}");
    }
}

#[test]
fn the_bridges_password_and_its_1password_item_are_read_as_set_and_empty_is_unset() {
    let env = Environment::from_pairs([
        ("MAILMIND_PROTON_BRIDGE_PASS", " bridge-password "),
        ("MAILMIND_PROTON_OP_ITEM", "Proton Bridge"),
    ]);
    let given = env.bridge();
    assert_eq!(given.password.as_ref().map(mm_kernel::seams::Secret::expose), Some(" bridge-password "));
    assert_eq!(given.op_reference().as_deref(), Some("op://Private/Proton Bridge/password"));
    let given =
        Environment::from_pairs([("MAILMIND_PROTON_BRIDGE_PASS", ""), ("MAILMIND_PROTON_OP_ITEM", "")]).bridge();
    assert!(given.password.is_none() && given.op_item.is_none());
    assert!(Environment::default().bridge().op_reference().is_none());
}

#[test]
fn mailmind_model_is_read_without_the_space_around_it_and_blank_is_unset() {
    let model = |value: &str| Environment::from_pairs([("MAILMIND_MODEL", value)]).model();
    assert_eq!(model("claude-sonnet-5-5"), Some("claude-sonnet-5-5".to_owned()));
    // A space, a line break, and the separators that count as space too (U+001C to U+001F).
    assert_eq!(model(" \tclaude-sonnet-5-5\n"), Some("claude-sonnet-5-5".to_owned()));
    assert_eq!(model("\u{1c}claude-sonnet-5-5\u{1f}\u{a0}"), Some("claude-sonnet-5-5".to_owned()));
    for blank in ["", " ", "\n\t", "\u{1d}\u{3000}"] {
        assert_eq!(model(blank), None, "{blank:?}");
    }
    assert_eq!(Environment::default().model(), None);
}

#[test]
fn the_page_folder_is_the_repos_build_unless_mailmind_web_dir_names_one() {
    use mm_server::environment::{WEB_DIR, repo_root};
    let built = repo_root().join("web/dist");
    assert_eq!(Environment::default().page_folder(), Ok(built.clone()));
    assert_eq!(Environment::from_pairs([(WEB_DIR, "")]).page_folder(), Ok(built));

    let folder = tempfile::tempdir().unwrap();
    let page = folder.path().join("page");
    std::fs::create_dir(&page).unwrap();
    let named = page.to_str().unwrap();
    assert_eq!(Environment::from_pairs([(WEB_DIR, named)]).page_folder(), Ok(page.clone()));
    // `..` is worked out from the text, and a leading `~` is the home folder's.
    let roundabout = format!("{named}/../page");
    assert_eq!(Environment::from_pairs([(WEB_DIR, roundabout.as_str())]).page_folder(), Ok(page.clone()));
    let home = folder.path().to_str().unwrap();
    assert_eq!(Environment::from_pairs([(WEB_DIR, "~/page"), ("HOME", home)]).page_folder(), Ok(page.clone()));

    // A folder that isn't there, or a file, is refused, naming the variable.
    let file = folder.path().join("index.html");
    std::fs::write(&file, "<!doctype html>").unwrap();
    for wrong in [folder.path().join("missing"), file] {
        let refused = Environment::from_pairs([(WEB_DIR, wrong.to_str().unwrap())]).page_folder().unwrap_err();
        assert!(refused.starts_with("MAILMIND_WEB_DIR is not a directory"), "{refused}");
    }
}

#[test]
fn the_page_folders_variable_is_declared() {
    let names: Vec<&str> = mm_server::environment::VARIABLES.iter().map(|(name, _)| *name).collect();
    assert!(names.contains(&"MAILMIND_WEB_DIR"), "{names:?}");
}

#[test]
fn mailmind_public_name_is_declared_and_read_strictly_saying_nothing_of_its_value() {
    use mm_server::environment::{PUBLIC_NAME, VARIABLES};
    assert!(VARIABLES.iter().any(|(name, _)| *name == PUBLIC_NAME));
    assert_eq!(Environment::default().public_name(), Ok(None));
    assert_eq!(Environment::from_pairs([(PUBLIC_NAME, "")]).public_name(), Ok(None));
    let named = Environment::from_pairs([(PUBLIC_NAME, "WebMail.Example.Test:443")]).public_name().unwrap().unwrap();
    assert_eq!((named.authority(), named.origin()), ("webmail.example.test", "https://webmail.example.test"));
    let refused = Environment::from_pairs([(PUBLIC_NAME, "https://secretive.example.test")]).public_name().unwrap_err();
    assert!(refused.starts_with("MAILMIND_PUBLIC_NAME is not a public host name"), "{refused}");
    assert!(!refused.contains("secretive"), "{refused}");
}

#[test]
fn a_persons_environment_keeps_only_the_variables_a_person_may_see() {
    use mm_server::environment::{INSTALL_ONLY, PERSON_VARIABLES, VARIABLES};
    let mut pairs: Vec<(&str, &str)> = VARIABLES.iter().map(|(name, _)| (*name, "set")).collect();
    pairs.extend([("PATH", "/usr/bin"), ("HOME", "/home/ada"), ("TZ", "Europe/Berlin"), ("ADA_PASSWORD", "set")]);
    let install = Environment::from_pairs(pairs);
    let person = install.for_person();
    for name in PERSON_VARIABLES {
        assert_eq!(person.raw(name), Some("set"), "{name}");
    }
    // The install's zone, which the person's App takes for theirs where they chose none.
    assert_eq!(person.zone(), Some("Europe/Berlin"));
    for name in INSTALL_ONLY.into_iter().chain(["PATH", "HOME", "ADA_PASSWORD"]) {
        assert_eq!(person.raw(name), None, "{name}");
    }
    assert!(person.db_key().is_none() && person.anthropic_key().is_none());
    let bridge = person.bridge();
    assert!(bridge.password.is_none() && bridge.op_item.is_none());
    // What it is read as still holds for what it keeps.
    let person = Environment::from_pairs([("MAILMIND_PROFILE", "read-only"), ("MAILMIND_DB_KEY", "5e")]).for_person();
    assert!(person.read_only());
    let shown = format!("{person:?}");
    assert!(shown.contains("MAILMIND_PROFILE") && !shown.contains("MAILMIND_DB_KEY"), "{shown}");
}

#[test]
fn every_declared_variable_is_either_a_persons_or_the_installs_alone() {
    use mm_server::environment::{INSTALL_ONLY, PERSON_VARIABLES, VARIABLES};
    for (name, _) in VARIABLES {
        let person = PERSON_VARIABLES.contains(&name);
        let install = INSTALL_ONLY.contains(&name);
        assert!(person != install, "{name} must be in PERSON_VARIABLES or INSTALL_ONLY, and not both");
    }
    for name in PERSON_VARIABLES.into_iter().chain(INSTALL_ONLY) {
        assert!(VARIABLES.iter().any(|(declared, _)| *declared == name), "{name} is not in VARIABLES");
    }
}

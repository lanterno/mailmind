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

#[test]
fn the_sign_in_variables_are_declared_and_the_installs_alone() {
    use mm_server::environment::{
        INSTALL_ONLY, MAIL_HOST, MAIL_IMAP_PORT, MAIL_SMTP_PORT, SIGN_IN_CLIENT, SIGN_IN_ISSUER, SIGN_IN_VIA, VARIABLES,
    };
    for name in [SIGN_IN_ISSUER, SIGN_IN_VIA, SIGN_IN_CLIENT, MAIL_HOST, MAIL_IMAP_PORT, MAIL_SMTP_PORT] {
        assert!(VARIABLES.iter().any(|(declared, _)| *declared == name), "{name}");
        assert!(INSTALL_ONLY.contains(&name), "{name}");
    }
}

#[test]
fn without_an_issuer_there_is_no_sign_in_and_with_one_the_rest_have_defaults() {
    use mm_server::environment::SignInSettings;
    assert_eq!(Environment::default().sign_in(), Ok(None));
    assert_eq!(Environment::from_pairs([("MAILMIND_SIGN_IN_ISSUER", " ")]).sign_in(), Ok(None));
    let read = Environment::from_pairs([("MAILMIND_SIGN_IN_ISSUER", "https://mail.example.test")]).sign_in();
    assert_eq!(
        read,
        Ok(Some(SignInSettings {
            issuer: "https://mail.example.test".into(),
            via: "http://127.0.0.1:8080".into(),
            client: "mailmind-webmail".into(),
            mail_name: "mail.example.test".into(),
            mail_host: "mail.example.test".into(),
            imap_port: 993,
            smtp_port: 465,
        }))
    );
    let given = Environment::from_pairs([
        ("MAILMIND_SIGN_IN_ISSUER", "https://mail.example.test:8443"),
        ("MAILMIND_SIGN_IN_VIA", "http://127.0.0.1:18080"),
        ("MAILMIND_SIGN_IN_CLIENT", "webmail-test"),
        ("MAILMIND_MAIL_HOST", "127.0.0.1"),
        ("MAILMIND_MAIL_IMAP_PORT", "10993"),
        ("MAILMIND_MAIL_SMTP_PORT", "10465"),
    ])
    .sign_in()
    .unwrap()
    .unwrap();
    assert_eq!(
        (given.via.as_str(), given.client.as_str(), given.mail_host.as_str(), given.imap_port, given.smtp_port),
        ("http://127.0.0.1:18080", "webmail-test", "127.0.0.1", 10993, 10465)
    );
    // The mail host is the issuer's host, whatever port the issuer names.
    let ported = Environment::from_pairs([("MAILMIND_SIGN_IN_ISSUER", "https://mail.example.test:8443")]);
    assert_eq!(ported.sign_in().unwrap().unwrap().mail_host, "mail.example.test");
}

#[test]
fn an_issuer_that_isnt_an_https_origin_or_a_port_that_isnt_one_is_refused_naming_the_variable_alone() {
    for issuer in ["http://mail.example.test", "mail.example.test", "https://mail.example.test/path", "https://"] {
        let refused = Environment::from_pairs([("MAILMIND_SIGN_IN_ISSUER", issuer)]).sign_in().unwrap_err();
        assert!(refused.starts_with("MAILMIND_SIGN_IN_ISSUER is not an https origin"), "{refused}");
        assert!(!refused.contains("mail.example.test/path"), "{refused}");
    }
    // Discovery's issuer must be the one given exactly, so one written otherwise than a provider writes its own,
    // which no discovery would match, is refused at the start rather than at every sign-in.
    for issuer in ["https://mail.example.test/", "https://Mail.Example.Test", "HTTPS://mail.example.test"] {
        let refused = Environment::from_pairs([("MAILMIND_SIGN_IN_ISSUER", issuer)]).sign_in().unwrap_err();
        assert!(refused.starts_with("MAILMIND_SIGN_IN_ISSUER must be in lower case with no / at its end"), "{refused}");
    }
    // A test's issuer on loopback may be plain http.
    assert!(Environment::from_pairs([("MAILMIND_SIGN_IN_ISSUER", "http://127.0.0.1:18080")]).sign_in().is_ok());
    for port in ["0", "65536", "imap", "-1"] {
        let refused = Environment::from_pairs([
            ("MAILMIND_SIGN_IN_ISSUER", "https://mail.example.test"),
            ("MAILMIND_MAIL_IMAP_PORT", port),
        ])
        .sign_in()
        .unwrap_err();
        assert_eq!(refused, "MAILMIND_MAIL_IMAP_PORT is not a port from 1 to 65535");
    }
}

#[test]
fn people_mode_needs_the_install_key_and_a_public_name_and_refuses_a_database_key() {
    let dir = tempfile::tempdir().unwrap();
    let key_file = dir.path().join("install-key");
    std::fs::write(&key_file, "5e".repeat(32)).unwrap();
    let key_file = key_file.to_str().unwrap();
    let issuer = ("MAILMIND_SIGN_IN_ISSUER", "https://mail.example.test");
    let public = ("MAILMIND_PUBLIC_NAME", "webmail.example.test");
    let install_key = ("MAILMIND_INSTALL_KEY_FILE", key_file);
    assert_eq!(Environment::from_pairs([public, install_key]).people_mode(), Ok(None));
    assert!(Environment::from_pairs([issuer, public, install_key]).people_mode().unwrap().is_some());
    let no_key = Environment::from_pairs([issuer, public]).people_mode().unwrap_err();
    assert!(no_key.contains("MAILMIND_INSTALL_KEY_FILE"), "{no_key}");
    let no_name = Environment::from_pairs([issuer, install_key]).people_mode().unwrap_err();
    assert!(no_name.contains("MAILMIND_PUBLIC_NAME"), "{no_name}");
    let db_key = "7c".repeat(32);
    let refused = Environment::from_pairs([issuer, public, install_key, ("MAILMIND_DB_KEY", db_key.as_str())])
        .people_mode()
        .unwrap_err();
    assert!(refused.contains("refuses MAILMIND_DB_KEY"), "{refused}");
    assert!(!refused.contains(&db_key), "{refused}");
}

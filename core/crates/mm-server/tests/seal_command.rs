//! `mailmind-server seal ITEM`: an install's secrets sealed from standard input, found again under the install's key,
//! never printed, never sealed without that key, and never put over one already sealed unless `--replace` says so.
//! Every install here is a new, fictional one in a temp directory.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use mm_kernel::seams::Keychain;
use mm_server::environment::{Environment, INSTALL_KEY_FILE};
use mm_server::real::Unguarded;
use mm_server::seal_command::{ITEMS, Made, Refused, run};
use mm_server::sealed_keychain::{FOLDER, SealedKeychain};

const SECRET: &str = "stalwart-api-key-for-example.test-0123456789";
const OTHER: &str = "another-secret-for-example.test";

/// A data directory and an install key file beside it, readable by its owner alone.
fn install() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    let key_file = dir.path().join("install-key");
    fs::write(&key_file, format!("{}\n", "a7".repeat(32))).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&key_file, fs::Permissions::from_mode(0o400)).unwrap();
    }
    (dir, home, key_file)
}

fn environment(home: &Path, key_file: Option<&Path>) -> Environment {
    let mut pairs = vec![("MAILMIND_HOME", home.to_str().unwrap())];
    if let Some(key_file) = key_file {
        pairs.push((INSTALL_KEY_FILE, key_file.to_str().unwrap()));
    }
    Environment::from_pairs(pairs)
}

/// `seal` with `words`, `input` on standard input (None: a terminal), and what it said.
fn seal(environment: &Environment, words: &[&str], input: Option<&str>) -> (Result<(), Refused>, Vec<String>) {
    let args: Vec<String> = words.iter().map(|w| (*w).to_owned()).collect();
    let mut said = Vec::new();
    let mut bytes = input.map(str::as_bytes);
    let input = bytes.as_mut().map(|b| b as &mut dyn Read);
    let done = run(&args, environment, Arc::new(Unguarded), input, &mut |line| said.push(line.to_owned()));
    (done, said)
}

fn found(home: &Path, key_file: &Path, item: &str) -> Option<String> {
    let sealed = SealedKeychain::open(key_file, home, Arc::new(Unguarded)).unwrap();
    sealed.find(item).unwrap().map(|s| s.expose().to_owned())
}

#[test]
fn the_set_is_closed_and_only_the_salt_is_made_at_random() {
    let names: Vec<(&str, Made)> = ITEMS.to_vec();
    assert_eq!(
        names,
        [("oauth-client-secret", Made::Given), ("stalwart-api-key", Made::Given), ("people-salt", Made::Random)]
    );
    let (_dir, home, key_file) = install();
    let environment = environment(&home, Some(&key_file));
    for words in [
        &["ai-key"][..],
        &["database-key"],
        &["../stalwart-api-key"],
        &[],
        &["stalwart-api-key", "oauth-client-secret"],
        &["stalwart-api-key", "--force"],
        &["stalwart-api-key", "--replace", "--replace"],
        &["stalwart-api-key", "--random"],
        &["people-salt"],
    ] {
        let (done, said) = seal(&environment, words, Some(SECRET));
        assert_eq!(done.as_ref().map_err(Refused::code), Err(2), "{words:?}");
        assert!(said.is_empty());
        // Nothing asked of it is echoed back.
        assert!(!done.unwrap_err().words().contains("ai-key"));
    }
    assert_eq!(fs::read_dir(home.join(FOLDER)).map(Iterator::count).unwrap_or(0), 0);
}

#[test]
fn a_secret_read_on_standard_input_is_found_again_without_its_line_end() {
    let (_dir, home, key_file) = install();
    let environment = environment(&home, Some(&key_file));
    let (done, said) = seal(&environment, &["stalwart-api-key"], Some(&format!("{SECRET}\n")));
    assert_eq!(done, Ok(()));
    assert_eq!(said, ["Sealed stalwart-api-key."]);
    let (done, _) = seal(&environment, &["oauth-client-secret"], Some(&format!("{OTHER}\r\n")));
    assert_eq!(done, Ok(()));
    assert_eq!(found(&home, &key_file, "stalwart-api-key").as_deref(), Some(SECRET));
    assert_eq!(found(&home, &key_file, "oauth-client-secret").as_deref(), Some(OTHER));
    // Sealed, not written as given.
    for entry in fs::read_dir(home.join(FOLDER)).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        assert!(!bytes.windows(OTHER.len()).any(|w| w == OTHER.as_bytes()));
    }
}

#[test]
fn no_secret_or_one_it_does_not_keep_is_refused() {
    let (_dir, home, key_file) = install();
    let environment = environment(&home, Some(&key_file));
    for input in [None, Some(""), Some("\n"), Some("two\nlines"), Some("tab\there"), Some("caf\u{e9}")] {
        let (done, said) = seal(&environment, &["stalwart-api-key"], input);
        assert_eq!(done.as_ref().map_err(Refused::code), Err(2), "{input:?}");
        assert!(said.is_empty());
    }
    let long = "x".repeat(16 * 1024 + 1);
    assert_eq!(seal(&environment, &["stalwart-api-key"], Some(&long)).0.map_err(|r| r.code()), Err(2));
    assert_eq!(found(&home, &key_file, "stalwart-api-key"), None);
}

#[test]
fn nothing_is_sealed_without_the_install_key() {
    let (_dir, home, key_file) = install();
    let (done, said) = seal(&environment(&home, None), &["stalwart-api-key"], Some(SECRET));
    assert_eq!(done, Err(Refused::NoInstallKey));
    assert_eq!(done.unwrap_err().code(), 4);
    assert!(said.is_empty());
    assert!(!home.join(FOLDER).exists());

    // A key file named but missing, or open to others, seals nothing either.
    let missing = home.join("no-such-key");
    let (done, _) = seal(&environment(&home, Some(&missing)), &["stalwart-api-key"], Some(SECRET));
    assert_eq!(done.map_err(|r| r.code()), Err(1));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&key_file, fs::Permissions::from_mode(0o644)).unwrap();
        let (done, _) = seal(&environment(&home, Some(&key_file)), &["stalwart-api-key"], Some(SECRET));
        let refused = done.unwrap_err();
        assert_eq!(refused.code(), 1);
        assert!(!refused.words().contains(SECRET));
    }
}

#[test]
fn random_makes_64_hex_digits_and_refuses_standard_input() {
    let (_dir, home, key_file) = install();
    let environment = environment(&home, Some(&key_file));
    let (done, said) = seal(&environment, &["people-salt", "--random"], Some(SECRET));
    assert_eq!(done.as_ref().map_err(Refused::code), Err(2));
    assert!(said.is_empty());
    assert_eq!(found(&home, &key_file, "people-salt"), None);

    // Nothing piped, or a terminal that is never read.
    assert_eq!(seal(&environment, &["people-salt", "--random"], Some("")).0, Ok(()));
    let salt = found(&home, &key_file, "people-salt").unwrap();
    assert_eq!(salt.len(), 64);
    assert!(salt.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));

    assert_eq!(seal(&environment, &["--replace", "--random", "people-salt"], None).0, Ok(()));
    let again = found(&home, &key_file, "people-salt").unwrap();
    assert_ne!(again, salt);
}

#[test]
fn a_sealed_item_is_kept_unless_replace_is_given() {
    let (_dir, home, key_file) = install();
    let environment = environment(&home, Some(&key_file));
    assert_eq!(seal(&environment, &["oauth-client-secret"], Some(SECRET)).0, Ok(()));

    let (done, said) = seal(&environment, &["oauth-client-secret"], Some(OTHER));
    assert_eq!(done, Err(Refused::AlreadySealed("oauth-client-secret")));
    assert_eq!(done.unwrap_err().code(), 3);
    assert!(said.is_empty());
    assert_eq!(found(&home, &key_file, "oauth-client-secret").as_deref(), Some(SECRET));
    let (done, _) = seal(&environment, &["people-salt", "--random"], None);
    assert_eq!(done, Ok(()));
    let salt = found(&home, &key_file, "people-salt");
    assert_eq!(seal(&environment, &["people-salt", "--random"], None).0.map_err(|r| r.code()), Err(3));
    assert_eq!(found(&home, &key_file, "people-salt"), salt);

    let (done, said) = seal(&environment, &["oauth-client-secret", "--replace"], Some(OTHER));
    assert_eq!(done, Ok(()));
    assert_eq!(said, ["Sealed oauth-client-secret."]);
    assert_eq!(found(&home, &key_file, "oauth-client-secret").as_deref(), Some(OTHER));
}

/// The program itself over `home`, `input` piped in, and its exit status, standard output and standard error.
fn program(home: &Path, key_file: Option<&Path>, words: &[&str], input: &str) -> (Option<i32>, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mailmind-server"));
    command.arg("seal").args(words).env_clear().env("MAILMIND_HOME", home);
    if let Some(key_file) = key_file {
        command.env(INSTALL_KEY_FILE, key_file);
    }
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    (done.status.code(), String::from_utf8(done.stdout).unwrap(), String::from_utf8(done.stderr).unwrap())
}

#[test]
fn the_program_prints_no_secret_and_exits_with_fixed_codes() {
    let (_dir, home, key_file) = install();
    let (code, out, err) = program(&home, Some(&key_file), &["stalwart-api-key"], &format!("{SECRET}\n"));
    assert_eq!((code, out.as_str(), err.as_str()), (Some(0), "Sealed stalwart-api-key.\n", ""));
    assert_eq!(found(&home, &key_file, "stalwart-api-key").as_deref(), Some(SECRET));

    for (words, key, input, expected) in [
        (&["stalwart-api-key"][..], true, OTHER, 3),
        (&["stalwart-api-key"], false, OTHER, 4),
        (&["nonsense"], true, OTHER, 2),
        (&["people-salt", "--random"], true, OTHER, 2),
        (&["stalwart-api-key", "--replace"], true, OTHER, 0),
        (&["people-salt", "--random"], true, "", 0),
    ] {
        let (code, out, err) = program(&home, key.then_some(key_file.as_path()), words, input);
        assert_eq!(code, Some(expected), "{words:?}: {err}");
        for printed in [&out, &err] {
            assert!(!printed.contains(SECRET) && !printed.contains(OTHER), "{words:?}");
        }
    }
    let salt = found(&home, &key_file, "people-salt").unwrap();
    assert_eq!(found(&home, &key_file, "stalwart-api-key").as_deref(), Some(OTHER));
    // The salt made at random is never printed either.
    let (_, out, err) = program(&home, Some(&key_file), &["people-salt", "--random", "--replace"], "");
    let salt_now = found(&home, &key_file, "people-salt").unwrap();
    assert_ne!(salt, salt_now);
    assert!(!out.contains(&salt_now) && !err.contains(&salt_now));
}

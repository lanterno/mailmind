//! The install's sealed secrets, on a server with no Keychain: what is kept is found again by the next process that
//! has the key, by nobody without it, and never lies on the disk as it was given.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mm_kernel::seams::{Keychain, KeychainProblem, Secret};
use mm_server::environment::{Environment, INSTALL_KEY_FILE, Settings, VARIABLES};
use mm_server::real::Unguarded;
use mm_server::sealed_keychain::{FOLDER, SealedKeychain};

const SECRET: &str = "a-password-for-ada@example.test";

/// A data directory and a key file beside it, holding `key`, readable by its owner alone.
fn install(key: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    let key_file = dir.path().join("install-key");
    fs::write(&key_file, format!("{key}\n")).unwrap();
    set_mode(&key_file, 0o400);
    (dir, home, key_file)
}

fn open(key_file: &Path, home: &Path) -> Result<SealedKeychain, String> {
    SealedKeychain::open(key_file, home, Arc::new(Unguarded))
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_secret_kept_is_found_by_the_next_process_with_the_key() {
    let (_dir, home, key_file) = install(&"5e".repeat(32));
    let sealed = open(&key_file, &home).unwrap();
    assert_eq!(sealed.find("database-key").unwrap().map(|s| s.expose().to_owned()), None);
    sealed.put("database-key", &Secret::new(SECRET.into())).unwrap();
    drop(sealed);

    let again = open(&key_file, &home).unwrap();
    assert_eq!(again.find("database-key").unwrap().unwrap().expose(), SECRET);
}

#[test]
fn put_replaces_put_new_keeps_the_first_and_delete_says_whether_there_was_one() {
    let (_dir, home, key_file) = install(&"5e".repeat(32));
    let sealed = open(&key_file, &home).unwrap();
    sealed.put("item", &Secret::new("first".into())).unwrap();
    sealed.put("item", &Secret::new("second".into())).unwrap();
    assert_eq!(sealed.find("item").unwrap().unwrap().expose(), "second");

    sealed.put_new("item", &Secret::new("third".into())).unwrap();
    assert_eq!(sealed.find("item").unwrap().unwrap().expose(), "second");
    sealed.put_new("other", &Secret::new("fourth".into())).unwrap();
    assert_eq!(sealed.find("other").unwrap().unwrap().expose(), "fourth");

    assert!(sealed.delete("item").unwrap());
    assert!(!sealed.delete("item").unwrap());
    assert!(sealed.find("item").unwrap().is_none());
    // Nothing is left beside the items: each was written aside and put in place, or taken away.
    let mut left: Vec<String> =
        fs::read_dir(home.join(FOLDER)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["other"]);
}

#[test]
fn the_disk_holds_no_secret_as_given_and_only_its_owner_reads_it() {
    let (_dir, home, key_file) = install(&"5e".repeat(32));
    let sealed = open(&key_file, &home).unwrap();
    sealed.put("database-key", &Secret::new(SECRET.into())).unwrap();
    sealed.put("database-key", &Secret::new(SECRET.into())).unwrap();
    let file = home.join(FOLDER).join("database-key");
    let bytes = fs::read(&file).unwrap();
    assert!(!bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()));
    #[cfg(unix)]
    {
        assert_eq!(mode(&home.join(FOLDER)), 0o700);
        assert_eq!(mode(&file), 0o600);
    }
    // The same secret kept twice is sealed differently each time.
    sealed.put("again", &Secret::new(SECRET.into())).unwrap();
    assert_ne!(fs::read(home.join(FOLDER).join("again")).unwrap()[1..], bytes[1..]);
}

#[test]
fn another_key_opens_nothing_and_says_nothing_of_what_it_was_asked() {
    let (dir, home, key_file) = install(&"5e".repeat(32));
    open(&key_file, &home).unwrap().put("database-key", &Secret::new(SECRET.into())).unwrap();
    let other = dir.path().join("other-key");
    fs::write(&other, "a7".repeat(32)).unwrap();
    set_mode(&other, 0o600);
    let wrong = open(&other, &home).unwrap();
    assert_eq!(wrong.find("database-key").unwrap_err(), KeychainProblem);
    assert!(!format!("{wrong:?}").contains("5e5e"));
}

#[test]
fn an_items_file_under_another_name_does_not_open() {
    let (_dir, home, key_file) = install(&"5e".repeat(32));
    let sealed = open(&key_file, &home).unwrap();
    sealed.put("ai-key", &Secret::new(SECRET.into())).unwrap();
    let folder = home.join(FOLDER);
    fs::copy(folder.join("ai-key"), folder.join("database-key")).unwrap();
    assert_eq!(sealed.find("database-key").unwrap_err(), KeychainProblem);
    // Nor does one cut short or with a byte changed.
    let mut bytes = fs::read(folder.join("ai-key")).unwrap();
    fs::write(folder.join("short"), &bytes[..10]).unwrap();
    assert_eq!(sealed.find("short").unwrap_err(), KeychainProblem);
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(folder.join("ai-key"), &bytes).unwrap();
    assert_eq!(sealed.find("ai-key").unwrap_err(), KeychainProblem);
}

#[test]
fn a_name_that_could_leave_the_folder_or_an_empty_secret_is_refused() {
    let (_dir, home, key_file) = install(&"5e".repeat(32));
    let sealed = open(&key_file, &home).unwrap();
    for name in ["../escape", "a/b", ".hidden", ""] {
        assert_eq!(sealed.put(name, &Secret::new(SECRET.into())), Err(KeychainProblem), "{name}");
        assert_eq!(sealed.find(name).unwrap_err(), KeychainProblem, "{name}");
    }
    assert_eq!(sealed.put("item", &Secret::new(String::new())), Err(KeychainProblem));
    assert!(!home.parent().unwrap().join("escape").exists());
}

#[test]
fn a_key_file_that_holds_no_key_or_that_others_can_read_is_refused() {
    let (dir, home, key_file) = install(&"5e".repeat(32));
    for text in ["", "5e", &"zz".repeat(32), &"5e".repeat(33)] {
        let bad = dir.path().join("bad");
        let _ = fs::remove_file(&bad);
        fs::write(&bad, text).unwrap();
        set_mode(&bad, 0o600);
        let refused = open(&bad, &home).unwrap_err();
        assert!(refused.contains("64 hex digits"), "{refused}");
        assert!(!refused.contains(text) || text.is_empty(), "{refused}");
    }
    #[cfg(unix)]
    {
        for open_to_others in [0o604, 0o620, 0o602] {
            set_mode(&key_file, open_to_others);
            let refused = open(&key_file, &home).unwrap_err();
            assert!(refused.contains("other users"), "{refused}");
        }
        // A container's secret is often its group's to read: that is allowed.
        set_mode(&key_file, 0o640);
        open(&key_file, &home).unwrap();
    }
    let missing = open(&dir.path().join("none"), &home).unwrap_err();
    assert!(missing.contains("can't be read"), "{missing}");
}

#[test]
fn the_install_key_files_variable_is_read_as_mailmind_home_is_and_declared() {
    assert!(VARIABLES.iter().any(|(name, _)| *name == INSTALL_KEY_FILE));
    assert_eq!(Environment::default().install_key_file(), Ok(None));
    assert_eq!(Environment::from_pairs([(INSTALL_KEY_FILE, "")]).install_key_file(), Ok(None));

    let (dir, _home, key_file) = install(&"5e".repeat(32));
    let named = key_file.to_str().unwrap();
    assert_eq!(Environment::from_pairs([(INSTALL_KEY_FILE, named)]).install_key_file(), Ok(Some(key_file.clone())));
    let home = dir.path().to_str().unwrap();
    assert_eq!(
        Environment::from_pairs([(INSTALL_KEY_FILE, "~/install-key"), ("HOME", home)]).install_key_file(),
        Ok(Some(key_file))
    );
    for wrong in [dir.path().join("none"), dir.path().to_path_buf()] {
        let refused = Environment::from_pairs([(INSTALL_KEY_FILE, wrong.to_str().unwrap())]).install_key_file();
        assert!(refused.unwrap_err().starts_with("MAILMIND_INSTALL_KEY_FILE is not a file"));
    }
}

#[test]
fn the_server_keeps_its_secrets_sealed_where_the_variable_names_a_key() {
    let (_dir, home, key_file) = install(&"5e".repeat(32));
    let settings = Settings { home: home.clone() };
    let environment = Environment::from_pairs([(INSTALL_KEY_FILE, key_file.to_str().unwrap())]);
    let seams = mm_server::real::seams_for(&environment, &settings).unwrap();
    seams.keychain.put("database-key", &Secret::new(SECRET.into())).unwrap();
    assert!(home.join(FOLDER).join("database-key").is_file());
    assert_eq!(open(&key_file, &home).unwrap().find("database-key").unwrap().unwrap().expose(), SECRET);
}

/// A person's sealed folder under `home`, which `People` makes as `people/<id>/sealed`.
fn person_folder(home: &Path, id: &str) -> PathBuf {
    let person = home.join("people").join(id);
    fs::create_dir_all(&person).unwrap();
    person.join(FOLDER)
}

fn open_for(key_file: &Path, home: &Path, id: &str) -> SealedKeychain {
    SealedKeychain::open_for(key_file, &person_folder(home, id), id.as_bytes(), Arc::new(Unguarded)).unwrap()
}

#[test]
fn an_item_sealed_for_one_person_does_not_open_for_another_nor_for_the_install() {
    let (_dir, home, key_file) = install(&"5e".repeat(32));
    let ada = open_for(&key_file, &home, "ada");
    ada.put("database-key", &Secret::new(SECRET.into())).unwrap();
    let ada_file = home.join("people/ada").join(FOLDER).join("database-key");
    assert!(ada_file.is_file());
    #[cfg(unix)]
    assert_eq!(mode(&home.join("people/ada").join(FOLDER)), 0o700);

    // Bob's folder has no such item; Ada's file copied into it doesn't open under Bob's key, nor the install's.
    let bob = open_for(&key_file, &home, "bob");
    assert!(bob.find("database-key").unwrap().is_none());
    fs::copy(&ada_file, home.join("people/bob").join(FOLDER).join("database-key")).unwrap();
    assert_eq!(bob.find("database-key").unwrap_err(), KeychainProblem);
    let install = open(&key_file, &home).unwrap();
    fs::copy(&ada_file, home.join(FOLDER).join("database-key")).unwrap();
    assert_eq!(install.find("database-key").unwrap_err(), KeychainProblem);

    // Nor does an item the install sealed open for a person.
    install.put("ai-key", &Secret::new(SECRET.into())).unwrap();
    fs::copy(home.join(FOLDER).join("ai-key"), home.join("people/ada").join(FOLDER).join("ai-key")).unwrap();
    assert_eq!(ada.find("ai-key").unwrap_err(), KeychainProblem);
}

#[test]
fn a_persons_key_is_derived_the_same_way_every_time() {
    use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
    use ring::hkdf;

    let (_dir, home, key_file) = install(&"5e".repeat(32));
    // The next process finds what this one kept.
    open_for(&key_file, &home, "ada").put("item", &Secret::new(SECRET.into())).unwrap();
    assert_eq!(open_for(&key_file, &home, "ada").find("item").unwrap().unwrap().expose(), SECRET);

    // And an item sealed by hand under HKDF-SHA256(install key, no salt, "mailmind person\0" + id) opens: the
    // derivation is pinned, so no release can change it and lose every person's secrets.
    let info = [b"mailmind person\0".as_slice(), b"ada"].concat();
    let info = [info.as_slice()];
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, &[]).extract(&[0x5e_u8; 32]);
    let key = LessSafeKey::new(UnboundKey::from(prk.expand(&info, &CHACHA20_POLY1305).unwrap()));
    let nonce = [7u8; NONCE_LEN];
    let mut sealed = b"sealed-by-hand".to_vec();
    let aad = [b"mailmind sealed item\0".as_slice(), b"by-hand"].concat();
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(aad), &mut sealed).unwrap();
    let file = [&[1u8][..], &nonce, &sealed].concat();
    fs::write(home.join("people/ada").join(FOLDER).join("by-hand"), file).unwrap();
    assert_eq!(open_for(&key_file, &home, "ada").find("by-hand").unwrap().unwrap().expose(), "sealed-by-hand");
}

#[test]
fn a_persons_keychain_refuses_a_key_file_the_install_would() {
    let (dir, home, _key_file) = install(&"5e".repeat(32));
    let bad = dir.path().join("bad");
    fs::write(&bad, "5e").unwrap();
    set_mode(&bad, 0o600);
    let refused =
        SealedKeychain::open_for(&bad, &person_folder(&home, "ada"), b"ada", Arc::new(Unguarded)).unwrap_err();
    assert!(refused.contains("64 hex digits"), "{refused}");
}

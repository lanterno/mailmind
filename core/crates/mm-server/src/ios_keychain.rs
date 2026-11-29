//! Generic passwords in this iPhone or iPad app's Keychain access group.
use mm_kernel::seams::{Keychain, KeychainProblem, Secret, keepable_name, keepable_secret};
use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

#[derive(Debug)]
pub struct DeviceKeychain;

const SERVICE: &str = "io.github.lanterno.mailmind";
const ITEM_NOT_FOUND: i32 = -25300;

impl Keychain for DeviceKeychain {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        if !keepable_name(item) {
            return Err(KeychainProblem);
        }
        match get_generic_password(SERVICE, item) {
            Ok(bytes) => String::from_utf8(bytes).map(|s| Some(Secret::new(s))).map_err(|_| KeychainProblem),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
            Err(_) => Err(KeychainProblem),
        }
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        if !keepable_name(item) || !keepable_secret(secret.expose()) {
            return Err(KeychainProblem);
        }
        set_generic_password(SERVICE, item, secret.expose().as_bytes()).map_err(|_| KeychainProblem)
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        if !keepable_name(item) {
            return Err(KeychainProblem);
        }
        match delete_generic_password(SERVICE, item) {
            Ok(()) => Ok(true),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(false),
            Err(_) => Err(KeychainProblem),
        }
    }
}

//! An Android credential store supplied by the shell, behind the same seam as the Apple Keychain.
use std::fmt;
use std::sync::Arc;

use mm_kernel::seams::{Keychain, KeychainProblem, Secret, keepable_name, keepable_secret};

/// A platform credential operation failed. Neither the item nor the secret crosses back in the error.
#[derive(Debug, uniffi::Error)]
pub enum DeviceCredentialProblem {
    Unavailable,
}

impl fmt::Display for DeviceCredentialProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the platform credential store did not answer")
    }
}

impl From<uniffi::UnexpectedUniFFICallbackError> for DeviceCredentialProblem {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unavailable
    }
}

#[uniffi::export(with_foreign)]
pub trait DeviceCredentials: Send + Sync {
    fn find(&self, item: String) -> Result<Option<String>, DeviceCredentialProblem>;
    fn put(&self, item: String, secret: String) -> Result<(), DeviceCredentialProblem>;
    fn put_new(&self, item: String, secret: String) -> Result<(), DeviceCredentialProblem>;
    fn delete(&self, item: String) -> Result<bool, DeviceCredentialProblem>;
}

pub(crate) struct DeviceKeychain(pub Arc<dyn DeviceCredentials>);

impl fmt::Debug for DeviceKeychain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceKeychain")
    }
}

impl Keychain for DeviceKeychain {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        check_item(item)?;
        self.0.find(item.to_owned()).map(|value| value.map(Secret::new)).map_err(|_| KeychainProblem)
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        check_secret(item, secret)?;
        self.0.put(item.to_owned(), secret.expose().to_owned()).map_err(|_| KeychainProblem)
    }

    fn put_new(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        check_secret(item, secret)?;
        self.0.put_new(item.to_owned(), secret.expose().to_owned()).map_err(|_| KeychainProblem)
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        check_item(item)?;
        self.0.delete(item.to_owned()).map_err(|_| KeychainProblem)
    }
}

fn check_item(item: &str) -> Result<(), KeychainProblem> {
    keepable_name(item).then_some(()).ok_or(KeychainProblem)
}

fn check_secret(item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
    check_item(item)?;
    keepable_secret(secret.expose()).then_some(()).ok_or(KeychainProblem)
}

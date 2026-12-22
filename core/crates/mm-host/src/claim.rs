//! One app a home. Two in one process would each run the workers over one mailbox, and the second would take a message
//! the first is sending for one a crash left behind, and send it again.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::held;

/// The homes this process has open.
static OPEN: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// A home held for the one app over it, until this is dropped.
#[derive(Debug)]
pub(crate) struct Claim(PathBuf);

impl Claim {
    /// Hold `folder`, by where it really is, so that a link to it is the same home: None while an app has it open.
    pub(crate) fn on(folder: &Path) -> Option<Claim> {
        let home = folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
        // The lock is let go before there is a claim, as dropping one takes it.
        let free = held(&OPEN).insert(home.clone());
        free.then(|| Claim(home))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        held(&OPEN).remove(&self.0);
    }
}

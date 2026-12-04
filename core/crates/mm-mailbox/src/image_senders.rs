//! The senders whose remote images load without asking: a person says so once for an address, and it is kept. What
//! names one, what is read back of those kept, what a change makes of them, and the use case /api/sender/images lists
//! and changes them through and a message opened reads. A message's body still holds its images back unless its reader asks: this
//! only says whose it may ask for unprompted.

use std::collections::BTreeSet;
use std::sync::Arc;

use mm_kernel::errors::{Failure, Fault, Problem};
use mm_kernel::text;
use serde_json::{Map, Value, json};

use crate::ports::ImageSendersStore;

/// The longest an address runs (RFC 5321's path, less its brackets), in characters.
pub const MAX_ADDRESS: usize = 254;
/// What anything but one address is refused with, which the page and the Mac app show as said.
pub const NOT_AN_ADDRESS: &str = "Images are always shown for one address, such as name@example.com.";

/// What parts an address, or quotes or comments in one.
const SETS_APART: &[char] = &['@', '<', '>', '(', ')', '[', ']', ',', ';', ':', '"', '\\'];

/// Some of an address: not empty, with no space, control character or mark that sets parts apart.
fn plain(part: &str) -> bool {
    !part.is_empty() && !part.chars().any(|c| c.is_whitespace() || c.is_control() || SETS_APART.contains(&c))
}

/// An address as it is kept, and as a sender's is compared with those kept: trimmed, in lowercase.
fn as_kept(raw: &str) -> String {
    text::strip(raw).to_lowercase()
}

/// The address this names, as it is kept (trimmed, in lowercase), or None for what isn't one address with nothing
/// beside it: `name@host`, as a message's sender is stored. Two addresses, a name in brackets or a bare domain is
/// none.
pub fn address_of(raw: Option<&Value>) -> Option<String> {
    let address = as_kept(raw?.as_str()?);
    let (local, host) = address.rsplit_once('@')?;
    let fits = address.chars().count() <= MAX_ADDRESS && plain(local) && host.split('.').all(plain);
    fits.then_some(address)
}

/// The addresses out of whatever was kept, each once and in order. It never fails, and drops what isn't one.
pub fn clean(raw: Option<&Value>) -> Vec<String> {
    let found: BTreeSet<String> =
        raw.and_then(Value::as_array).into_iter().flatten().filter_map(|item| address_of(Some(item))).collect();
    found.into_iter().collect()
}

/// Whether a message from `from_addr` may load its images unasked: its sender, whatever its case, is among those
/// kept. One with no sender never may.
pub fn allowed(kept: &[String], from_addr: Option<&str>) -> bool {
    from_addr.is_some_and(|from_addr| kept.contains(&as_kept(from_addr)))
}

/// Those kept with `address` among them (`allow`) or gone from them, in order, or None if that changes nothing.
pub fn changed(kept: &[String], address: &str, allow: bool) -> Option<Vec<String>> {
    if kept.iter().any(|a| a == address) == allow {
        return None;
    }
    let mut after: BTreeSet<&str> = kept.iter().map(String::as_str).collect();
    if allow {
        after.insert(address);
    } else {
        after.remove(address);
    }
    Some(after.into_iter().map(str::to_owned).collect())
}

/// The senders whose images load without asking, as /api/sender/images changes them and a message opened reads
/// them. A change touches only what this Mac keeps, and nothing on a mail server, so a read-only process makes it
/// too.
#[derive(Debug)]
pub struct ImageSenders {
    store: Arc<dyn ImageSendersStore>,
}

impl ImageSenders {
    pub fn new(store: Arc<dyn ImageSendersStore>) -> ImageSenders {
        ImageSenders { store }
    }

    /// Whether a message from `from_addr` may load its images unasked. One with no sender never may, and asks
    /// nothing of the store.
    pub fn allowed(&self, from_addr: Option<&str>) -> Result<bool, Fault> {
        let Some(from_addr) = from_addr.filter(|a| !a.is_empty()) else { return Ok(false) };
        Ok(allowed(&clean(self.store.read()?.as_ref()), Some(from_addr)))
    }

    /// What a GET of /api/sender/images answers: the senders kept, in order, as far as what is kept holds
    /// addresses, so Settings can list them and let one go.
    pub fn listing(&self) -> Result<Value, Failure> {
        Ok(json!({"senders": clean(self.store.read()?.as_ref())}))
    }

    /// What /api/sender/images asked for: `address` among those kept (`allow`) or gone from them, and the address
    /// as it is kept. Saying the same again changes nothing and answers the same. What isn't an address is refused
    /// in `NOT_AN_ADDRESS`' words, which never hold what was asked.
    pub fn change(&self, asked: &Map<String, Value>) -> Result<Value, Failure> {
        let address = address_of(asked.get("address")).ok_or_else(|| Problem::refused(NOT_AN_ADDRESS))?;
        let allow = asked.get("allow").and_then(Value::as_bool).ok_or_else(Problem::bad_request)?;
        self.store.change(&mut |raw| {
            let after = changed(&clean(raw.as_ref()), &address, allow)?;
            Some(Value::Array(after.into_iter().map(Value::String).collect()))
        })?;
        Ok(json!({"ok": true, "address": address, "allow": allow}))
    }
}

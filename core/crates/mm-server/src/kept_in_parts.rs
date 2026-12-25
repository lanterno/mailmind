//! A keychain that keeps a secret of any length, in parts where it is long.
//!
//! The Mac's `security` reads a line of 4,096 bytes at most, and a secret goes in as hex, two for each of its
//! characters: one much past two thousand would be cut. A token a provider gives may be, and none says how long. So a
//! secret is kept as its first `LONGEST` characters under its item, and each part after under a name of its own.
//! The first says how many there are, and every part which keep it is of, so one that a keep cut short left beside
//! another's isn't read as a secret: it is as if none were kept.

use std::sync::Arc;

use mm_kernel::seams::{Keychain, KeychainProblem, Secret, keepable_secret};
use zeroize::Zeroizing;

/// The longest part, in characters.
const LONGEST: usize = 1500;

#[derive(Debug)]
pub struct InParts(pub Arc<dyn Keychain>);

/// The name of `item`'s part `n`, the first being the item's own.
fn part(item: &str, n: usize) -> String {
    if n == 1 { item.to_owned() } else { format!("{item}=part{n}") }
}

/// A first part's count of parts, its keep and its characters.
fn first(kept: &str) -> Option<(usize, &str, &str)> {
    let mut fields = kept.splitn(3, '.');
    let count = fields.next()?.parse().ok().filter(|count| *count >= 1)?;
    Some((count, fields.next()?, fields.next()?))
}

impl InParts {
    fn count(&self, item: &str) -> Result<usize, KeychainProblem> {
        let kept = self.0.find(item)?;
        Ok(kept.as_ref().and_then(|kept| first(kept.expose())).map_or(1, |(count, ..)| count))
    }
}

impl Keychain for InParts {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        let Some(kept) = self.0.find(item)? else { return Ok(None) };
        let Some((count, keep, characters)) = first(kept.expose()) else { return Ok(None) };
        let mut whole = Zeroizing::new(characters.to_owned());
        for n in 2..=count {
            let next = self.0.find(&part(item, n))?;
            let of_this_keep = next.as_ref().and_then(|next| next.expose().strip_prefix(keep)?.strip_prefix('.'));
            let Some(characters) = of_this_keep else { return Ok(None) };
            whole.push_str(characters);
        }
        Ok(Some(Secret::new(whole.to_string())))
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        // Printable ASCII, so a cut between any two bytes is one between characters.
        if !keepable_secret(secret.expose()) {
            return Err(KeychainProblem);
        }
        let before = self.count(item)?;
        let mut keep = [0u8; 8];
        getrandom::fill(&mut keep).map_err(|_| KeychainProblem)?;
        let keep: String = keep.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut rest = secret.expose();
        let count = rest.len().div_ceil(LONGEST);
        let (head, after) = rest.split_at(rest.len().min(LONGEST));
        rest = after;
        // The first last: until it is there, the secret before it still is, or none.
        for n in 2..=count {
            let (characters, after) = rest.split_at(rest.len().min(LONGEST));
            rest = after;
            self.0.put(&part(item, n), &Secret::new(format!("{keep}.{characters}")))?;
        }
        self.0.put(item, &Secret::new(format!("{count}.{keep}.{head}")))?;
        (count + 1..=before).try_for_each(|n| self.0.delete(&part(item, n)).map(drop))
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        let count = self.count(item)?;
        let held = self.0.delete(item)?;
        (2..=count).try_for_each(|n| self.0.delete(&part(item, n)).map(drop))?;
        Ok(held)
    }
}

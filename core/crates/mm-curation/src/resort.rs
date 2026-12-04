//! Mail sorted under an older classifier, sorted again once (#20). The classifier no longer finds its patterns inside
//! longer words, but what it sorted before kept its bucket: a rule's change sorts again only the mail that rule covers
//! (`screener::reclassify`). When `classifier::VERSION` moves past the one the database says stored mail was sorted
//! under, a start sorts every stored message no rule decides again, here alone: a bucket is the database's, and nothing
//! moves on a server.
//!
//! The store keeps what the classifier read of a message but whether it carried a List-ID header. A message is read as
//! listed where its reason says the classifier found List headers, or ingest kept a way out from its List-Unsubscribe,
//! and as unlisted where its reason says it got past the list check, or ingest read no List-Unsubscribe (`none`, a
//! List-ID alone taken as none, as the Screener's re-sort and a sweep's plan take it). Where nothing says (a row from
//! before the way out was kept), it is sorted again only when the classifier makes the same of it either way, and
//! else left as it was judged.

use mm_kernel::errors::Failure;
use mm_kernel::log::{self, Field};

use crate::classifier::{self, VERSION, by_rule, classify, listed_by_reason};
use crate::ports::{Classified, Reclassified, Resorting, RuleBook};
use crate::rules::RuleSets;
use crate::text::lower;

/// How many stored messages one write block sorts again.
pub const BATCH: usize = 2000;

/// Whether a stored message carried List headers, as far as what was kept says: what its reason says
/// (`classifier::listed_by_reason`), else whether ingest kept a way out from its List-Unsubscribe or read none there.
/// None where nothing says.
pub fn listed(row: &Classified) -> Option<bool> {
    if let Some(said) = listed_by_reason(row.reason.as_deref()) {
        return Some(said);
    }
    if row.list_unsub_raw.as_deref().is_some_and(|raw| !raw.is_empty()) {
        return Some(true);
    }
    match row.list_unsub_method.as_deref() {
        Some("none") => Some(false),
        Some(way) if !way.is_empty() => Some(true),
        _ => None,
    }
}

/// What the classifier makes of a stored message now, where that is new: None for one a rule decides, now or when it
/// was sorted (the Screener sorts those again as a rule changes), one it makes the same of, and one whose List headers
/// the store can't say and that it would make something else of with them than without.
pub fn resorted(row: &Classified, rules: &RuleSets) -> Option<Reclassified> {
    if by_rule(row.reason.as_deref()) {
        return None;
    }
    let addr = lower(row.from_addr.as_deref().unwrap_or_default()).into_owned();
    let (subject, name) = (row.subject.as_deref().unwrap_or_default(), row.from_name.as_deref().unwrap_or_default());
    let read = |listed: bool| classify(&addr, subject, name, listed, rules);
    let said = match listed(row) {
        Some(listed) => read(listed),
        None => {
            let (without, with) = (read(false), read(true));
            if (without.bucket, &without.reason) != (with.bucket, &with.reason) {
                return None;
            }
            without
        }
    };
    if by_rule(Some(&said.reason))
        || (Some(said.bucket.name()), Some(said.reason.as_ref())) == (row.bucket.as_deref(), row.reason.as_deref())
    {
        return None;
    }
    Some(Reclassified {
        pk: row.pk,
        bucket: said.bucket.name(),
        confidence: said.confidence.name(),
        reason: said.reason.into_owned(),
        is_junk: said.bucket.is_junk(),
    })
}

/// Sort stored mail again under this classifier, where it was last sorted under an older one, a batch a write block,
/// then say it is sorted under this one: how many messages changed, which the log says by their count alone, or None
/// where there was nothing to do. A failure leaves the version as it was, so the next start sorts again; a batch sorted
/// twice changes nothing the second time.
pub fn once(stored: &dyn Resorting, rules: &dyn RuleBook) -> Result<Option<usize>, Failure> {
    if stored.sorted_under()? >= VERSION {
        return Ok(None);
    }
    let sets = rules.load()?.sets();
    let sort = |row: &Classified| resorted(row, &sets);
    let (mut after, mut moved) = (0, 0);
    while let Some((last, changed)) = stored.resort(after, BATCH, &sort)? {
        after = last;
        moved += changed;
    }
    stored.sorted(classifier::VERSION)?;
    log::info(
        "curation",
        "stored mail sorted again under the classifier's newest version: %(count)s message(s) changed bucket",
        &[(Field::Count, &moved.to_string())],
    );
    Ok(Some(moved))
}

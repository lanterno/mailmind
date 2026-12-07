//! The person's keep and block rules, as the classifier reads them: four sets, held once and asked of every message.
//!
//! Reading and storing the rules stays with the app. This is only what a message is matched against: a sender rule
//! names an address exactly, and a domain rule covers the domain and every sub-domain of it. A sender rule made from
//! an address a sync read before #21, an 8-bit byte in it as U+FFFD, names what it named then (`named_then`).

use std::collections::HashSet;

/// The keep and block lists, each entry as the rules wrote it: the app lower-cases them when it reads them.
#[derive(Debug, Clone, Default)]
pub struct RuleSets {
    keep_senders: HashSet<String>,
    block_senders: HashSet<String>,
    keep_domains: HashSet<String>,
    block_domains: HashSet<String>,
    /// The keep and block sender rules that hold a U+FFFD: rarely any.
    keep_read_then: Vec<String>,
    block_read_then: Vec<String>,
}

/// The rules among `senders` made from an address a sync read before #21.
fn read_then(senders: &HashSet<String>) -> Vec<String> {
    senders.iter().filter(|rule| rule.contains('\u{fffd}')).cloned().collect()
}

/// Whether a sender rule made from an address a sync read before #21 names `addr`: each U+FFFD in it stood for a
/// header byte that isn't UTF-8, which a sync reads now as the character windows-1252 gives it, never ASCII. So the
/// rule names every address it named then, as it was kept for, and an address made of ASCII alone never.
pub fn named_then(rule: &str, addr: &str) -> bool {
    let mut written = addr.chars();
    rule.chars().all(|c| match written.next() {
        Some(read) if c == '\u{fffd}' => !read.is_ascii(),
        Some(read) => read == c,
        None => false,
    }) && written.next().is_none()
}

impl RuleSets {
    /// The four lists, in the order the rule book names them.
    pub fn new(
        keep_senders: impl IntoIterator<Item = String>,
        block_senders: impl IntoIterator<Item = String>,
        keep_domains: impl IntoIterator<Item = String>,
        block_domains: impl IntoIterator<Item = String>,
    ) -> Self {
        let keep_senders: HashSet<String> = keep_senders.into_iter().collect();
        let block_senders: HashSet<String> = block_senders.into_iter().collect();
        Self {
            keep_read_then: read_then(&keep_senders),
            block_read_then: read_then(&block_senders),
            keep_senders,
            block_senders,
            keep_domains: keep_domains.into_iter().collect(),
            block_domains: block_domains.into_iter().collect(),
        }
    }

    /// A keep rule names this address.
    pub fn keeps_sender(&self, addr: &str) -> bool {
        self.keep_senders.contains(addr) || self.keep_read_then.iter().any(|rule| named_then(rule, addr))
    }

    /// A block rule names this address.
    pub fn blocks_sender(&self, addr: &str) -> bool {
        self.block_senders.contains(addr) || self.block_read_then.iter().any(|rule| named_then(rule, addr))
    }

    /// A keep rule covers this domain.
    pub fn keeps_domain(&self, domain: &str) -> bool {
        domain_listed(domain, &self.keep_domains)
    }

    /// A block rule covers this domain.
    pub fn blocks_domain(&self, domain: &str) -> bool {
        domain_listed(domain, &self.block_domains)
    }
}

/// `domain` is `entry` or one of its sub-domains, and no lookalike: `mail.example.test` is covered by
/// `example.test`, and `badexample.test` isn't.
pub fn domain_covers(domain: &str, entry: &str) -> bool {
    domain == entry || domain.strip_suffix(entry).is_some_and(|rest| rest.ends_with('.'))
}

/// Whether an entry of `listed` covers `domain`. The entries that could are the domain itself and what follows each
/// of its dots, so this asks the set for those, however many entries it holds.
pub fn domain_listed(domain: &str, listed: &HashSet<String>) -> bool {
    listed.contains(domain) || domain.match_indices('.').any(|(dot, _)| listed.contains(&domain[dot + 1..]))
}

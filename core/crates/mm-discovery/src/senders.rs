//! What is said of a sender beside their name as a message opens: how many of their messages there are, how many
//! were answered, and how long ago the first came. One read, so opening a message asks nothing more of the page.

use std::fmt;
use std::sync::Arc;

use mm_kernel::errors::Fault;
use mm_kernel::relative::ago;
use mm_kernel::seams::{Clock, Moment};
use serde_json::{Value, json};

use crate::ports::{ContactMail, Tally};

/// The address a sender's facts are for, lowercase, or None for what couldn't be one.
pub fn address(addr: Option<&str>) -> Option<String> {
    let a = mm_kernel::text::strip(addr.unwrap_or_default()).to_lowercase();
    a.contains('@').then_some(a)
}

/// How long ago a moment a tally holds was, as a sender's facts and card say it; None for none, or for 0.
pub fn since(ts: Option<i64>, now: Moment) -> Option<String> {
    ts.filter(|t| *t != 0).map(|t| ago(Some(t), now))
}

/// The facts of a tally.
pub fn facts(tally: &Tally, now: Moment) -> Value {
    json!({"count": tally.n, "replied": tally.replied, "first_ago": since(tally.first, now)})
}

pub struct SenderFacts {
    mail: Arc<dyn ContactMail>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for SenderFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SenderFacts").finish_non_exhaustive()
    }
}

impl SenderFacts {
    pub fn new(mail: Arc<dyn ContactMail>, clock: Arc<dyn Clock>) -> SenderFacts {
        SenderFacts { mail, clock }
    }

    /// What is said of the sender `addr`, null for what can't be an address.
    pub fn facts(&self, addr: Option<&str>) -> Result<Value, Fault> {
        let Some(a) = address(addr) else { return Ok(Value::Null) };
        Ok(facts(&self.mail.tally(&a)?, self.clock.now()))
    }
}

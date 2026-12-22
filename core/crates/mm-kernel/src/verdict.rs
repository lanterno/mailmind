//! What the AI's verdict on a message asks of you. Each question has its one answer here: the lists and the routes
//! ask these, and a shell reads what they say instead of working it out.
//!
//! A verdict is the importance (1 to 5), the category and the next step the AI wrote. A message with no verdict yet
//! has none of them, and asks nothing of you.

pub const ACTION_NEEDED: &str = "action-needed";

fn has_step(action: Option<&str>) -> bool {
    !crate::text::strip(action.unwrap_or_default()).is_empty()
}

/// Worth drafting a reply to ahead of time. A next step alone isn't: it never spends a call.
fn reply_worthy(importance: Option<i64>, category: Option<&str>) -> bool {
    importance.unwrap_or(0) >= 4 || category == Some(ACTION_NEEDED)
}

/// The to-do test: a next step, an action-needed category, or importance 4 and up.
pub fn needs_you(importance: Option<i64>, category: Option<&str>, action: Option<&str>) -> bool {
    has_step(action) || reply_worthy(importance, category)
}

/// A next step that belongs on the agenda, not every low-priority nudge.
fn commitment_worthy(importance: Option<i64>, category: Option<&str>, action: Option<&str>) -> bool {
    has_step(action) && (importance.unwrap_or(0) >= 3 || category == Some(ACTION_NEEDED))
}

/// Noise Tidy offers to file: low importance, no next step, plain info or other. A missing importance counts as low,
/// since filing is reversible.
fn safe_to_file(importance: Option<i64>, category: Option<&str>, action: Option<&str>) -> bool {
    // `importance or 1`: a 0 counts as missing.
    importance.filter(|i| *i != 0).unwrap_or(1) <= 2 && !has_step(action) && matches!(category, Some("info" | "other"))
}

/// All it asks of you.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asks {
    pub needs_you: bool,
    pub reply_worthy: bool,
    pub commitment_worthy: bool,
    pub safe_to_file: bool,
}

impl Asks {
    /// What a verdict asks, of a message that is `junk` or not. One read as junk asks nothing, whatever the AI said of
    /// it before: the brief leaves junk out and a sweep files it, so mail from a sender blocked after the AI read it
    /// stops needing you in the lists as it does in the brief.
    pub fn of(importance: Option<i64>, category: Option<&str>, action: Option<&str>, junk: bool) -> Asks {
        if junk {
            return Asks::default();
        }
        Asks {
            needs_you: needs_you(importance, category, action),
            reply_worthy: reply_worthy(importance, category),
            commitment_worthy: commitment_worthy(importance, category, action),
            safe_to_file: safe_to_file(importance, category, action),
        }
    }
}

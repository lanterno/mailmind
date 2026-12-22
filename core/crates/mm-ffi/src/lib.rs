//! The contract for Swift and Kotlin, through UniFFI.
//!
//! Only this crate knows UniFFI exists, so replacing the generator (with BoltFFI, say) changes this crate and nothing
//! else. The types that cross are `mm_app`'s own (`contract`), and the calls are its calls, answered by the app in the
//! shell's own process (`CoreHost`) or, for a demo, by a store alone (`Session`). What crosses is kept small on
//! purpose: a view sends a batch of rows at most once a page, never a row at a time.

use std::sync::Arc;

use mm_app::{
    Addressee, CloseView, MailList, MessageKey, MessageRow, OpenList, OpenedList, Refusal, RowsShown, ShowRows,
    ViewAnswer,
};
use zeroize::Zeroize;

uniffi::setup_scaffolding!();

mod contract;
// The app in the shell's own process: its routes and the contract's calls answered, its events heard.
#[cfg(feature = "android-host")]
mod device;
#[cfg(feature = "host")]
mod host;
#[cfg(feature = "host")]
pub use host::{
    CoreAnswer, CoreEvent, CoreHeader, CoreHome, CoreHost, EventListener, EventSubscription, HostProblem,
    NotOpenedKind, TestWorldProblem,
};

/// A mailbox that is only a store, with no mail server behind it: a demo's. It answers the calls `CoreHost` does for
/// its folders' lists, and nothing that changes mail. Each call reads the database and blocks until it is answered:
/// call them off the main thread.
#[derive(Debug, uniffi::Object)]
pub struct Session {
    inner: mm_app::Session,
}

#[uniffi::export]
impl Session {
    /// Open the database at `database` with `key`, 32 bytes from the platform's key store. The bytes are wiped
    /// here once the core holds them.
    #[uniffi::constructor]
    pub fn open(database: String, mut key: Vec<u8>) -> Result<Arc<Session>, Refusal> {
        let bytes: Result<[u8; 32], _> = key.as_slice().try_into();
        key.zeroize();
        let key = mm_app::DbKey::from_bytes(bytes.map_err(|_| Refusal::invalid("a database key is 32 bytes"))?);
        Ok(Arc::new(Session { inner: mm_app::Session::open(std::path::Path::new(&database), &key)? }))
    }

    /// Open a list as a view, with the rows shown first.
    pub fn open_list(&self, list: MailList, shown: RowsShown) -> Result<OpenedList, Refusal> {
        self.inner.open_list(OpenList { list, keep: None, shown })
    }

    /// Show other rows of a view: those the shell lacks, or none.
    pub fn show_rows(&self, view: u32, shown: RowsShown) -> Result<ViewAnswer, Refusal> {
        self.inner.show_rows(ShowRows { view, shown })
    }

    /// Let a view go, which the shell no longer shows.
    pub fn close_view(&self, view: u32) -> Result<(), Refusal> {
        self.inner.close_view(CloseView { view })
    }
}

/// The most rows a shell may show of a list at once: a call that asks for more is refused.
#[uniffi::export]
pub fn most_rows_shown() -> u32 {
    mm_app::MOST_SHOWN
}

/// Make a fictional mailbox of `count` messages at `path`, for a shell's demo mode. Every address is at
/// example.test. It refuses a path where something already is.
#[uniffi::export]
pub fn build_fixture(path: String, count: u32) -> Result<(), Refusal> {
    let key = mm_app::DbKey::from_bytes(mm_fixtures::FIXTURE_KEY);
    mm_fixtures::build(std::path::Path::new(&path), &key, count, mm_fixtures::SEED)?;
    Ok(())
}

/// The key a fixture is made with. It guards only fictional mail.
#[uniffi::export]
pub fn fixture_key() -> Vec<u8> {
    mm_fixtures::FIXTURE_KEY.to_vec()
}

/// A call that does nothing, to measure what crossing costs.
#[uniffi::export]
pub fn probe_noop() {}

/// `count` fictional rows, to measure what carrying a batch costs.
#[uniffi::export]
pub fn probe_rows(count: u32) -> Vec<MessageRow> {
    (0..count)
        .map(|i| MessageRow {
            key: MessageKey(i64::from(i)),
            account: "ada@example.test".into(),
            folder: "INBOX".into(),
            uid: i64::from(i) + 1,
            sender: "Ada Example".into(),
            sender_address: "ada@example.test".into(),
            sent_to: vec![Addressee { name: Some("Lin Example".into()), address: "lin@example.test".into() }],
            sent_to_more: 0,
            subject: "Quarterly plan for Monday".into(),
            snippet: "I have attached the latest version with the changes we talked about. Could you take a look \
                      before the end of the week?"
                .into(),
            date: 1_793_491_200 - i64::from(i) * 600,
            when: String::new(),
            unread: i % 7 == 0,
            flagged: false,
            attachment: i % 9 == 0,
            junk: false,
            thread: format!("<{i}@example.test>"),
            count: 1,
            thread_count: 1,
            whole: false,
            needs_you: i % 5 == 0,
            reply_worthy: false,
            action: String::new(),
            summary: String::new(),
            bucket: None,
        })
        .collect()
}

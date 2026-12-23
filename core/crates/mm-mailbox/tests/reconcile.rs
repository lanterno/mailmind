//! What a reconcile may take away and what a sync's failure is called (`syncing::error_kind`). Values in and values
//! out.

use mm_kernel::errors::Fault;
use mm_mailbox::ingest::SyncError;
use mm_mailbox::reconcile::{EVERY_AT_LEAST, Pruned, empty_search, next_round, renumbered};
use mm_mailbox::session::ServerError;
use mm_mailbox::sync_health::may_pass;
use mm_mailbox::syncing::error_kind;
use serde_json::json;

#[test]
fn one_cycle_of_reconcile_spreads_across_the_accounts_a_round_at_least_thirty_seconds_apart() {
    assert_eq!(next_round(1800, 3), 600);
    assert_eq!(next_round(1800, 0), 1800);
    assert_eq!(next_round(1800, 1), 1800);
    assert_eq!(next_round(60, 7), EVERY_AT_LEAST);
}

#[test]
fn a_folder_the_server_renumbered_is_never_pruned() {
    assert_eq!(renumbered(Some(9), Some(7)).as_deref(), Some("UIDVALIDITY changed (7->9) \u{2014} prune skipped"));
    for (server, stored) in
        [(Some(7), Some(7)), (None, Some(7)), (Some(7), None), (Some(0), Some(7)), (Some(9), Some(0))]
    {
        assert_eq!(renumbered(server, stored), None, "{server:?} {stored:?}");
    }
}

#[test]
fn an_empty_search_against_mail_stored_prunes_nothing_unless_forced() {
    assert_eq!(empty_search(0, 3, false).as_deref(), Some("empty SEARCH against non-empty store \u{2014} skipped"));
    assert_eq!(empty_search(0, 3, true), None);
    assert_eq!(empty_search(0, 0, false), None);
    assert_eq!(empty_search(2, 3, false), None);
}

#[test]
fn an_accounts_result_reads_as_the_answer_shows_it() {
    let pruned = Pruned {
        account: "ada@example.test".into(),
        live: 16,
        stored: 17,
        ghosts: 1,
        pruned: 1,
        folders: 1,
        error: None,
    };
    assert_eq!(
        pruned.to_json(),
        json!({"account": "ada@example.test", "live": 16, "stored": 17, "ghosts": 1, "pruned": 1, "error": null,
               "folders": 1})
    );
}

#[test]
fn a_syncs_failure_is_called_by_its_class_alone() {
    let unreachable = |class| SyncError::Server(ServerError::Unreachable(class));
    assert_eq!(error_kind(unreachable("TLSPinMismatch")), "TLS_PIN");
    assert_eq!(error_kind(unreachable("Timeout")), "TIMEOUT");
    assert_eq!(error_kind(SyncError::Server(ServerError::Refused("LoginRefused"))), "AUTH");
    assert_eq!(error_kind(unreachable("ConnectionRefused")), "NETWORK");
    assert_eq!(error_kind(unreachable("NameNotResolved")), "NETWORK");
    assert_eq!(error_kind(unreachable("ConnectionLost")), "NETWORK");
    assert_eq!(error_kind(unreachable("TlsError")), "NETWORK");
    assert_eq!(error_kind(unreachable("GentleMailUnreachable")), "NETWORK");
    assert_eq!(error_kind(SyncError::Server(ServerError::Failed(Fault::new("SignInUnreachable")))), "NETWORK");
    // A certificate no trusted root vouches for is no trouble that may pass.
    assert!(!may_pass("CertificateNotVerified", error_kind(unreachable("CertificateNotVerified"))));
    assert_eq!(error_kind(SyncError::Server(ServerError::Refused("BadMailbox"))), "IMAP");
    assert_eq!(error_kind(SyncError::Store(Fault::new("StorageError"))), "UNKNOWN");
    assert_eq!(error_kind(SyncError::UnknownAccount), "UNKNOWN");
    // No password to send: nothing was sent, and only a password typed again helps.
    assert_eq!(error_kind(SyncError::Server(ServerError::Failed(Fault::new("NoCredential")))), "NO_PASSWORD");
    // The only one is written in the config file, which is never used: the same kind, since the same thing helps.
    assert_eq!(error_kind(SyncError::Server(ServerError::Failed(Fault::new("PlaintextSecret")))), "NO_PASSWORD");
}

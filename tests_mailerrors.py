"""Behavioural tests for the shared failure vocabulary (mailerrors.py).

Hermetic: builds exception objects directly and never opens a socket, a mailbox
or the config file, so this passes in a clean clone with no accounts configured.

The suite exists because of a real bug. `server._sanitize_conn_error` classified
by searching the exception MESSAGE for words like "password", so
"Proton Bridge password not configured" — a missing local file — was reported as
AUTHENTICATIONFAILED, i.e. as a credential the server had rejected. The remedies
are opposite (write a config file vs. rotate a password), and the wrong one was
shown. Most of what follows guards the two properties that make that
unrepresentable: classification reads types, never text, and the isinstance arms
are ordered so the overlapping hierarchies resolve the right way.

Run:  python3 tests_mailerrors.py      (exits non-zero on any failure)
"""
import os
import ssl
import sys
import socket
import imaplib
import smtplib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import mailerrors as E  # noqa: E402

_failed = []


def check(label, got, want):
    if got == want:
        print(f"  ok    {label}")
    else:
        _failed.append(label)
        print(f"  FAIL  {label}\n          expected {want!r}\n          got      {got!r}")


def check_true(label, cond):
    check(label, bool(cond), True)


# --------------------------------------------------------------- the actual bug
def test_missing_credential_is_not_an_auth_failure():
    """The regression this module was written for."""
    e = E.CredentialMissing(
        "Proton Bridge password not configured. Set MAILMIND_PROTON_BRIDGE_PASS, "
        "or MAILMIND_PROTON_OP_ITEM (a 1Password item id), or write it to "
        "/home/u/.config/mailmind/proton_bridge_pass (chmod 600).")
    check("missing credential -> NO_CREDENTIAL", E.classify(e), E.NO_CREDENTIAL)
    check("missing credential reads as config, not rejection",
          E.describe(e), "no credential configured")
    check_true("missing credential is not AUTH_REJECTED", E.classify(e) != E.AUTH_REJECTED)
    check_true("missing credential is a config error", E.is_config_error(E.classify(e)))
    check_true("missing credential is not worth retrying", not E.is_transient(E.classify(e)))


def test_configured_but_unresolvable_is_distinct():
    e = E.CredentialUnavailable("env var MAIL_PW not set for a@b.test")
    check("unresolvable credential -> CREDENTIAL_ERROR", E.classify(e), E.CREDENTIAL_ERROR)
    check_true("unresolvable credential is a config error", E.is_config_error(E.classify(e)))


def test_classification_ignores_the_message():
    """The message is attacker- and server-controlled prose; only the type decides.

    Each of these carries wording that the old substring matcher would have read as
    an authentication failure.
    """
    cases = [
        (ConnectionRefusedError(111, "Connection refused: check your password"), E.CONN_REFUSED),
        (socket.gaierror(-2, "invalid login host: Name or service not known"), E.HOST_NOT_FOUND),
        (TimeoutError("timed out waiting for credential prompt"), E.TIMEOUT),
        (imaplib.IMAP4.error("NO [ALERT] invalid password"), E.IMAP_ERROR),
    ]
    for e, want in cases:
        check(f"message text ignored: {type(e).__name__} -> {want}", E.classify(e), want)


def test_untyped_runtime_error_stays_unknown():
    """A bare RuntimeError with the same prose is NOT promoted to a credential error.

    This is the point of the typed exceptions: the meaning lives in the class, so
    prose alone can never claim it.
    """
    e = RuntimeError("Proton Bridge password not configured")
    check("untyped RuntimeError -> UNKNOWN", E.classify(e), E.UNKNOWN)
    check("unknown describes as its class name", E.describe(e), "RuntimeError")


# ------------------------------------------------------------- ordering hazards
def test_ssl_cert_error_beats_valueerror():
    """ssl.SSLCertVerificationError subclasses BOTH SSLError and ValueError.

    If the ValueError arm ran first it would be treated as one of our own validation
    messages and `describe()` would return its text verbatim — text that names the
    host and the presented certificate.
    """
    check_true("SSLCertVerificationError really is a ValueError",
               issubclass(ssl.SSLCertVerificationError, ValueError))
    e = ssl.SSLCertVerificationError(
        "[SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed for mail.internal.test")
    check("cert failure -> TLS_ERROR", E.classify(e), E.TLS_ERROR)
    check("cert failure does not echo its message", E.describe(e), "tls error")


def test_smtp_arms_beat_the_generic_oserror_arms():
    """Every smtplib exception is an OSError; a generic arm first would eat them all."""
    check_true("SMTPException really is an OSError", issubclass(smtplib.SMTPException, OSError))
    cases = [
        (smtplib.SMTPAuthenticationError(535, b"5.7.8 Username and Password not accepted"),
         E.AUTH_REJECTED),
        (smtplib.SMTPRecipientsRefused({"x@y.test": (550, b"No such user")}), E.RECIPIENT_REFUSED),
        (smtplib.SMTPSenderRefused(553, b"bad sender", "a@b.test"), E.RECIPIENT_REFUSED),
        (smtplib.SMTPDataError(554, b"message rejected"), E.REJECTED),
        (smtplib.SMTPServerDisconnected("connection closed"), E.CONN_LOST),
        (smtplib.SMTPConnectError(421, b"cannot connect"), E.CONN_REFUSED),
        (smtplib.SMTPException("something else"), E.SMTP_ERROR),
    ]
    for e, want in cases:
        check(f"{type(e).__name__} -> {want}", E.classify(e), want)


def test_login_rejection_is_named_auth_but_retried_as_an_outage():
    """The two questions are answered separately, and deliberately differently.

    LoginUnreachable is an OSError so `mailops._UNREACHABLE` catches it and a mutation
    made during a Bridge restart is queued rather than applied to the local mirror
    only — while the user is still told, correctly, that authentication failed.
    """
    e = E.LoginUnreachable("b'[AUTHENTICATIONFAILED] Incorrect login credentials'")
    check("LoginUnreachable -> AUTH_REJECTED", E.classify(e), E.AUTH_REJECTED)
    check_true("LoginUnreachable is an OSError (so it is queued + retried)",
               isinstance(e, OSError))
    check_true("LoginUnreachable is transient", E.is_transient(E.classify(e)))


def test_credential_errors_are_never_queued():
    """The opposite call from LoginUnreachable, and the reason CredentialError is a
    RuntimeError: an unconfigured credential will not fix itself, so a mutation must
    fail loudly instead of sitting in the offline queue being retried forever."""
    for e in (E.CredentialMissing("none"), E.CredentialUnavailable("op failed")):
        check_true(f"{type(e).__name__} is not an OSError", not isinstance(e, OSError))
    import mailops  # noqa: E402  — imported here so the rest of the suite stays dependency-free
    check_true("CredentialMissing is outside mailops._UNREACHABLE",
               not isinstance(E.CredentialMissing("x"), mailops._UNREACHABLE))
    check_true("LoginUnreachable is inside mailops._UNREACHABLE",
               isinstance(E.LoginUnreachable("x"), mailops._UNREACHABLE))


# ---------------------------------------------------------------- presentation
def test_every_code_has_a_label():
    codes = {v for k, v in vars(E).items() if k.isupper() and isinstance(v, str)}
    missing = sorted(c for c in codes if c not in E.LABELS)
    check("every code has a label", missing, [])


def test_label_handles_absent_and_legacy_codes():
    check("no recorded error renders as nothing", E.label(None), "")
    check("empty code renders as nothing", E.label(""), "")
    check("a legacy code from an older build renders as itself", E.label("AUTH"), "AUTH")
    check("a known code renders as its phrase", E.label(E.TIMEOUT), "timeout")


def test_describe_only_echoes_our_own_messages():
    """Exactly one class of message is passed through: the ValueErrors we raise
    ourselves in compose/smtpsend validation. Everything else gets a fixed phrase."""
    check("our own validation message survives",
          E.describe(ValueError("no envelope recipients")), "no envelope recipients")
    check("and is truncated", len(E.describe(ValueError("x" * 500))), 80)
    server_prose = "535 5.7.8 Username and Password not accepted for user@example.com"
    check_true("a server banner never reaches the caller",
               server_prose not in E.describe(smtplib.SMTPAuthenticationError(535, server_prose.encode())))


def test_code_sets_are_coherent():
    check("config and transient codes are disjoint",
          sorted(E.CONFIG_CODES & E.TRANSIENT_CODES), [])
    unknown = sorted((E.CONFIG_CODES | E.TRANSIENT_CODES) - set(E.LABELS))
    check("every code in a set has a label", unknown, [])


def run():
    tests = [v for k, v in sorted(globals().items()) if k.startswith("test_") and callable(v)]
    for t in tests:
        t()
    print(f"\n{len(tests)} test function(s); {len(_failed)} failing assertion(s)")
    return not _failed


if __name__ == "__main__":
    sys.exit(0 if run() else 1)

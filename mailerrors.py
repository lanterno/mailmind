"""One vocabulary for every transport and credential failure — stdlib only.

This module replaced three independent classifiers that used three different
techniques and three different vocabularies for the same failures:

    server._classify_sync_error    exception TYPE NAME substrings  -> "AUTH" / "NETWORK" / ...
    server._sanitize_conn_error    exception MESSAGE substrings    -> "AUTHENTICATIONFAILED" / ...
    smtpsend.sanitize_smtp_error   isinstance                      -> "auth failed" / ...

They disagreed on spelling ("AUTH" vs "AUTHENTICATIONFAILED" vs "auth failed")
and, worse, on meaning. The message-substring one was outright wrong: the string
"Proton Bridge password not configured" contains the word *password*, so a
missing local config file was reported to the user as a rejected credential —
sending them off to rotate a password that had never been sent to a server at
all. Two failures with opposite remedies rendered identically.

Two rules keep that from coming back:

1. **Classify by exception TYPE, never by message text.** A class name cannot
   carry a credential or a server banner; a message can. Type-based dispatch is
   what makes the output safe to persist and to show, and it is what forces the
   "not configured" / "server said no" distinction to be modelled as separate
   exception types rather than guessed at from prose.
2. **A code is machine state; a label is for humans.** `classify()` returns a
   stable code that goes in the DB and the JSON; `label()` renders it. Never
   parse a label, and never show a bare code to a user.

`classify()` order is load-bearing where the exception hierarchies overlap — see
the comments in it. This module imports nothing from the project, so it can be
imported from anywhere (config, mailsecrets, accounts) without a cycle.
"""
import ssl
import socket
import imaplib
import smtplib

# ------------------------------------------------------------------ exceptions

class CredentialError(RuntimeError):
    """A credential could not be produced locally — nothing was ever sent to a server.

    Deliberately NOT an OSError, and so deliberately not a member of
    `mailops._UNREACHABLE`: a mutation attempted with an unusable credential must
    fail loudly rather than land in the offline queue, where it would be retried
    forever against a problem that only a human editing config can fix.
    """


class CredentialMissing(CredentialError):
    """Nothing is configured at all — no file, no env var, no 1Password ref."""


class CredentialUnavailable(CredentialError):
    """Something IS configured but would not resolve (op read failed, env var unset)."""


class LoginUnreachable(OSError):
    """A connect-time login failure (expired/revoked credentials, Bridge restart).

    Subclasses OSError so it IS a member of `mailops._UNREACHABLE` — a mutation
    during an auth outage is queued and retried rather than silently applied to
    the local mirror only. That is the opposite call from CredentialError above,
    and on purpose: a server that rejects a credential today may accept it in ten
    minutes (Bridge mid-restart), whereas an unconfigured credential will not fix
    itself. `classify()` still reports it as AUTH_REJECTED — how a failure is
    retried and what it is called are separate questions.
    """


# ----------------------------------------------------------------------- codes
# Stable machine values. They are persisted (sync_state.last_error_kind, the
# outbox's error column) and shipped in JSON, so treat them as an on-disk
# contract: add freely, rename never.

NO_CREDENTIAL     = "NO_CREDENTIAL"
CREDENTIAL_ERROR  = "CREDENTIAL_ERROR"
AUTH_REJECTED     = "AUTH_REJECTED"
INVALID_REQUEST   = "INVALID_REQUEST"
RECIPIENT_REFUSED = "RECIPIENT_REFUSED"
REJECTED          = "REJECTED"
SMTP_ERROR        = "SMTP_ERROR"
CONN_REFUSED      = "CONN_REFUSED"
CONN_LOST         = "CONN_LOST"
HOST_NOT_FOUND    = "HOST_NOT_FOUND"
TIMEOUT           = "TIMEOUT"
TLS_ERROR         = "TLS_ERROR"
IMAP_ERROR        = "IMAP_ERROR"
NETWORK           = "NETWORK"
UNKNOWN           = "UNKNOWN"

LABELS = {
    NO_CREDENTIAL:     "no credential configured",
    CREDENTIAL_ERROR:  "credential unavailable",
    AUTH_REJECTED:     "authentication failed",
    INVALID_REQUEST:   "invalid request",
    RECIPIENT_REFUSED: "recipient refused",
    REJECTED:          "rejected by server",
    SMTP_ERROR:        "send failed",
    CONN_REFUSED:      "connection refused",
    CONN_LOST:         "connection lost",
    HOST_NOT_FOUND:    "host not found",
    TIMEOUT:           "timeout",
    TLS_ERROR:         "tls error",
    IMAP_ERROR:        "imap error",
    NETWORK:           "network error",
    UNKNOWN:           "unknown error",
}

# Failures a human must fix in config — retrying one changes nothing. Callers with
# a retry loop (outbox.py) use this to give up immediately instead of burning the
# full backoff schedule on a problem no amount of waiting resolves.
CONFIG_CODES = frozenset({NO_CREDENTIAL, CREDENTIAL_ERROR, INVALID_REQUEST})

# Failures that plausibly clear on their own: the server is down, the network is
# out, Bridge is restarting. Everything else is either a config problem (above) or
# a definitive rejection of this particular message.
TRANSIENT_CODES = frozenset({CONN_REFUSED, CONN_LOST, HOST_NOT_FOUND, TIMEOUT,
                             TLS_ERROR, NETWORK, AUTH_REJECTED})


def classify(e):
    """The stable code for an exception. Reads the type only, never the message."""
    # Our own credential types first — they are RuntimeErrors and would otherwise
    # fall all the way through to UNKNOWN.
    if isinstance(e, CredentialMissing):
        return NO_CREDENTIAL
    if isinstance(e, CredentialError):
        return CREDENTIAL_ERROR

    # SMTP specifics before the generic OSError arms: every smtplib exception is an
    # OSError, so a generic arm placed first would swallow all of them as NETWORK.
    if isinstance(e, smtplib.SMTPAuthenticationError):
        return AUTH_REJECTED
    if isinstance(e, (smtplib.SMTPRecipientsRefused, smtplib.SMTPSenderRefused)):
        return RECIPIENT_REFUSED
    if isinstance(e, smtplib.SMTPDataError):
        return REJECTED
    if isinstance(e, smtplib.SMTPServerDisconnected):
        return CONN_LOST
    if isinstance(e, smtplib.SMTPConnectError):
        return CONN_REFUSED

    # An IMAP login the server refused. OSError-derived (see the class docstring),
    # so it must precede the generic OSError arms too.
    if isinstance(e, LoginUnreachable):
        return AUTH_REJECTED

    # ssl.SSLCertVerificationError inherits from BOTH SSLError and ValueError, so
    # this arm MUST come before the ValueError arm below. Reversed, a failed
    # certificate check would be treated as one of our own validation messages and
    # its text — which names the host and the certificate — returned verbatim.
    if isinstance(e, ssl.SSLError):
        return TLS_ERROR

    # Our own validation failures. `describe()` passes these through verbatim
    # because we author every one of them; see the guard immediately above for why
    # that is only safe once the ssl arm has run.
    if isinstance(e, ValueError):
        return INVALID_REQUEST

    if isinstance(e, imaplib.IMAP4.abort):
        return CONN_LOST
    if isinstance(e, socket.gaierror):
        return HOST_NOT_FOUND
    if isinstance(e, ConnectionRefusedError):
        return CONN_REFUSED
    if isinstance(e, (socket.timeout, TimeoutError)):
        return TIMEOUT
    if isinstance(e, ConnectionError):
        return CONN_LOST
    if isinstance(e, smtplib.SMTPException):
        return SMTP_ERROR
    if isinstance(e, imaplib.IMAP4.error):
        return IMAP_ERROR
    if isinstance(e, OSError):
        return NETWORK
    return UNKNOWN


def label(code):
    """The human phrase for a code.

    A falsy code means "no error recorded" and renders as the empty string — a healthy
    account must not be described as an "unknown error". A code we do not know is a row
    written by an older build; it renders as itself rather than blanking out.
    """
    if not code:
        return ""
    return LABELS.get(code, code)


def describe(e):
    """A short, secret-free phrase for an exception — for the UI and for logs.

    The two escape hatches both stay inside the no-secrets rule: our own ValueError
    messages are ones we wrote, and a class name is never sensitive.
    """
    code = classify(e)
    if code == INVALID_REQUEST:
        return str(e)[:80]
    if code == UNKNOWN:
        return type(e).__name__
    return LABELS[code]


def is_config_error(code):
    """True when only a human editing config can fix it — do not retry."""
    return code in CONFIG_CODES


def is_transient(code):
    """True when the failure may clear on its own — worth a retry."""
    return code in TRANSIENT_CODES

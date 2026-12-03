"""Which MailSession adapter (mailmind.mailbox.application.session) the mail goes through, and how
a session opens.

Every account's mail goes through imaplib (mailbox.adapters.imap.imaplib_session) over accounts.connect,
unless it asks for IMAPClient ("imap_adapter": "imapclient" in its config) and the process offers
it. Only front.build offers it, loading it then, so the command line never imports it and
an account's ask changes nothing there. That ask is how IMAPClient soaks on real accounts before
it becomes the default. use(kind) makes `kind` every account's, as the contract tests do.

Either way a session opens the same way: no transaction open across it, the account's TLS
context, the loopback certificate pin before LOGIN, a refused login as accounts.LoginUnreachable and
CredentialsRejected on the bus, every command checked by txguard, and in a read-only process a
ReadOnlySession.
"""
from collections import Counter
import imaplib

from mailmind.accounts.api import CredentialsRejected, TLSPinMismatch, login_id, provider_of
from mailmind.assistant.adapters import sqlite as assistant_store
from mailmind.attention.adapters import sqlite as attention_store
from mailmind.compose.adapters import sqlite as compose_store
from mailmind.curation.adapters import sqlite as curation_store
from mailmind.discovery.adapters import fts
from mailmind.mailbox.adapters import image_senders_store, reconcile_trail
from mailmind.mailbox.adapters import sqlite as store
from mailmind.mailbox.adapters.sqlite import stored_mail  # noqa: F401  (all the other contexts' wiring reaches of the store)
from mailmind.mailbox.adapters.imap.imap_names import BadValue, imap_quote
from mailmind.mailbox.adapters.imap.imaplib_session import ImaplibSession
from mailmind.mailbox.application.bodies import Bodies
from mailmind.mailbox.application.digest import Digest
from mailmind.mailbox.application.commands import MailCommands
from mailmind.mailbox.application.copies import Copies
from mailmind.mailbox.application.filing import Filing
from mailmind.mailbox.application.folder_changes import FolderChanges
from mailmind.mailbox.application.folders import Folders
from mailmind.mailbox.application.image_senders import ImageSenders
from mailmind.mailbox.application.pool import Pool
from mailmind.mailbox.application.queries import Queries
from mailmind.mailbox.application.realtime import Realtime
from mailmind.mailbox.application.reconcile import Reconciler
from mailmind.mailbox.application.stats import LiveStats
from mailmind.mailbox.application.reversal import Reversals
from mailmind.mailbox.application.server_ops import ServerOps
from mailmind.mailbox.application.sync import Ingest
from mailmind.mailbox.application.syncing import Syncing
from mailmind.mailbox.application.tidying import Tidying
from mailmind.mailbox.application.warm import Warming
from mailmind.mailbox.application.session import MailSession, ReadOnlySession
from mailmind.platform import bus, profile
from mailmind.platform import undo as undo_stack
from mailmind.platform.db import audit, txguard
from mailmind.platform.db.uow import UnitOfWork
from mailmind.platform.logging import get_logger
from mailmind.platform.undo import Undo
from mailmind.platform.workers import gates

from mailmind.bootstrap import accounts         # the connection's TLS, pin, login and credential, until they move into Accounts

log = get_logger("mailbox")

store.bind_index(fts)


def _conversations_merged(c, merged):
    """Each context that keeps something under a thread id moves its own rows. A table keyed on a thread id joins here,
    through its owner's rekey_thread. Plain calls on the merge's connection, not the bus: it must commit or roll back
    with the messages it follows, and it must hold for whatever opens the store, wired or not (the command line)."""
    for rekey in (attention_store.rekey_thread, assistant_store.rekey_thread, compose_store.rekey_thread):
        rekey(c, merged.account, merged.survivor, merged.absorbed)


store.bind_merges(_conversations_merged)


FORGET_WAIT = 30        # seconds a removed account's mail waits for what holds its gate, then goes anyway


def forget_account(email):
    """What this Mac keeps of `email`'s mail, let go as its account is removed and a person asks for it: the index's rows,
    each context's own under its address, Undo's entries and the audit trails' records of it, then the Mailbox's, in one
    block. Its mail on the server is untouched. How many stored copies went.

    It goes on the account's gate, once what holds the gate (opening a body, a move, reconcile) has ended, or after
    FORGET_WAIT anyway, as the account is already gone; and again as each sync that was reading its mail lands, so what one
    stored after the removal goes too."""
    try:
        forgotten = gates.run(email, lambda: _forget_account(email), priority=gates.Priority.INTERACTIVE,
                              deadline=FORGET_WAIT)
    except gates.Busy:
        log.warning("a removed account's gate stayed held: its mail goes anyway")
        forgotten = _forget_account(email)
    ingest.flights.after(email, lambda: _forget_again(email))
    return forgotten


def _forget_account(email):
    with UnitOfWork().write() as c:
        fts.forget_account(c, email)
        for forget in (attention_store.forget_account, assistant_store.forget_account, compose_store.forget_account,
                       curation_store.forget_account, undo_stack.forget_account, audit.forget_account):
            forget(c, email)
        return store.forget_account(c, email)


def _forget_again(email):
    """What a sync that was reading a removed account's mail stored, as it lands."""
    try:
        _forget_account(email)
    except Exception as e:
        log.warning("what a removed account's sync read couldn't go", exc_info=e)


KINDS = ("imaplib", "imapclient")
_kind = "imaplib"               # every account's, but one asking for another this process offers
_offered = {"imaplib"}


def offer(kind):
    """Let an account that asks for `kind` have it."""
    if kind not in KINDS:
        raise ValueError(f"no mail session adapter {kind!r}")
    if kind == "imapclient":
        from mailmind.mailbox.adapters.imap import imapclient_session  # noqa: F401  (missing: fail now, not mid-sync)
    _offered.add(kind)


def use(kind):
    """Open every account's sessions through `kind` from now on, but one asking for another."""
    global _kind
    offer(kind)
    _kind = kind


def reset():
    """imaplib for every account, and nothing else offered: how a process starts."""
    global _kind
    _kind = "imaplib"
    _offered.intersection_update({"imaplib"})


def kind_for(acct):
    """The adapter the account `acct` (an accounts.config.accounts() entry) goes through."""
    asked = acct.get("imap_adapter")
    return asked if asked in _offered else _kind


def describe():
    """The adapters in use, for the startup line: each with how many accounts it serves, the
    one every account gets first. A configuration that can't be read counts no account."""
    try:
        counts = Counter(kind_for(a) for a in accounts.config.accounts())
    except Exception:
        counts = Counter()
    rest = sorted(k for k in counts if k != _kind)
    return ", ".join([f"mail through {_kind}"] + [
        f"{k} for {counts[k]} account{'' if counts[k] == 1 else 's'} that asked" for k in rest])


def open_session(acct, timeout=60) -> MailSession:
    """A logged-in MailSession for the account `acct` (an accounts.config.accounts() entry). A login its server refused waits out
    its hold (accounts.logins): nothing is sent, and it raises as the refusal did, so each caller does as it did then."""
    if accounts.logins.held(acct):
        raise accounts.LoginUnreachable("a login its server refused is held back", refused=True)
    return try_login(acct, timeout)


def try_login(acct, timeout=60) -> MailSession:
    """open_session whatever the hold says, for someone who asked. What the server answers counts as any login's does."""
    try:
        session = session_for(acct, timeout)
    except accounts.LoginUnreachable as e:
        if e.refused:
            bus.publish(CredentialsRejected(acct["email"], login_id(acct)))
        raise
    accounts.logins.accepted(acct["email"])
    return session


def session_for(acct, timeout=60) -> MailSession:
    """A session for `acct`, saved or not, as a draft is tried: nothing is asked of a hold, or told of how it went."""
    if kind_for(acct) == "imaplib":
        return ImaplibSession(accounts.connect(acct, timeout=timeout))
    from mailmind.mailbox.adapters.imap import imapclient_session
    txguard.refuse_network("an IMAP connection")
    host, port = acct["host"], acct["port"]
    try:
        session = imapclient_session.connect(
            host, port, starttls=bool(acct["starttls"]), ssl_context=accounts.tls_context(host), timeout=timeout,
            check_tls=lambda imap: accounts.check_pin(acct, host, port, imap),
            username=acct["email"], password=lambda: accounts.config.resolve_credential(acct),
            guard=lambda imap: txguard.guard_calls(imap, "send", "IMAP command"))
    except (TLSPinMismatch, imaplib.IMAP4.abort):
        raise
    except BadValue:                     # no server was asked: it would say no every time
        raise
    except imaplib.IMAP4.error as e:     # a login NO/BAD is the connection's fault, not a command's
        raise accounts.login_failed(e) from e
    return session if profile.writes_allowed() else ReadOnlySession(session)


def _open(acct, **kw):
    """open_session, for every session the Mailbox opens. One that couldn't be made is told to the sync, which says so at
    once when the trouble may pass and its own sync isn't the one asking: not in a process that only reads, whose sync
    never runs on its own to see the server back."""
    try:
        return open_session(acct, **kw)
    except Exception as e:
        if profile.writes_allowed():
            syncing.unreached(acct["email"], e)
        raise


class _Accounts:
    def deep_link(self, row, wmap=None):
        """The message in its provider's web client (ProviderProfile.deep_link), else the account's
        webmail (e.g. Nextcloud Mail), else ""."""
        return provider_of({"kind": row["kind"]}).deep_link(
            account=row["account"], message_id=row["message_id"], subject=row["subject"],
            webmail=(wmap or {}).get(row["account"]))

    def alias_map(self):
        return accounts.config.alias_map()

    def webmail_map(self):
        return accounts.config.webmail_map()

    def colour_map(self):
        return accounts.config.colour_map()

    def signature_map(self):
        return accounts.config.signature_map()

    def signature_default(self):
        return accounts.config.signature_default()

    """What the Mailbox asks of Accounts."""

    def get(self, email):
        return accounts.get(email)

    def accounts(self):
        return accounts.accounts()

    def trash_folder(self, acct):
        return accounts.trash_folder(acct)

    def profile(self, acct):
        return provider_of(acct)

    def quiet_error(self, e):
        return accounts.quiet_error(e)

    def error_kind(self, e):
        return accounts.error_kind(e)

    def may_pass(self, e):
        return accounts.may_pass(e)

    def try_login_again(self, email):
        accounts.logins.forget(email)

    def preload_creds(self):
        return accounts.preload_creds()


class _Curation:
    def classify(self, addr, subject, name, has_unsub):
        from mailmind.bootstrap import curation
        return curation.classify(addr, subject, name, has_unsub)

    def is_junk(self, bucket):
        from mailmind.bootstrap import curation
        return curation.is_junk(bucket)

    def by_rule(self, reason):
        from mailmind.bootstrap import curation
        return curation.by_rule(reason)

    def plan_stored(self, acct):
        from mailmind.bootstrap import curation
        return curation.sweeps.plan_stored(acct)

    def buckets(self):
        from mailmind.bootstrap import curation
        return [{"name": b, "is_junk": b in curation.JUNK_BUCKETS} for b in
                [curation.SPAM, curation.BLOCKED, curation.MKT, curation.NOTIF,
                 curation.RECEIPT, curation.PROTECTED, curation.PERSONAL]]

    def arrival_flags(self, c, pk):
        from mailmind.bootstrap import curation
        return curation.filters.on_arrival(c, pk)

    def flags_queued(self):
        filing.flags_queued()


class _Attention:
    def snooze(self, body):
        from mailmind.bootstrap import attention
        return attention.snoozing.snooze(body)

    def on_ingest(self, c, account):
        from mailmind.bootstrap import attention
        return attention.muting.on_ingest(c, account)

    def resolve_followups(self, c, account):
        from mailmind.bootstrap import attention
        return attention.book.resolve_followups(c, account)

    def muted_count(self, c, accounts):
        from mailmind.bootstrap import attention
        return attention.book.muted_count(c, accounts)

    def waiting_count(self, c, accounts):
        from mailmind.bootstrap import attention
        return attention.book.waiting_count(c, accounts)

    def replylater_count(self, c, accounts):
        from mailmind.bootstrap import attention
        return attention.book.replylater_count(c, accounts)

    def list_muted(self, c, accounts):
        from mailmind.bootstrap import attention
        return attention.book.list_muted(c, accounts)

    def list_waiting(self, c, accounts):
        from mailmind.bootstrap import attention
        return attention.book.list_waiting(c, accounts)

    def waiting_on_others(self, c, accounts, limit):
        from mailmind.bootstrap import attention
        return attention.book.waiting_on_others(c, accounts, limit)

    def list_replylater(self, c, accounts):
        from mailmind.bootstrap import attention
        return attention.book.list_replylater(c, accounts)

    def wake_due(self):
        from mailmind.bootstrap import attention
        return attention.snoozing.wake_due()


class _Reader:
    """What another context adds to a message as it opens."""
    def invite_of(self, pk, parsed):
        from mailmind.bootstrap import calendar
        return calendar.invites.of(pk, parsed)

    def draft_info(self, row):
        from mailmind.bootstrap import compose
        return compose.drafts.info(row)

    def sender_facts(self, addr):
        from mailmind.bootstrap import discovery
        return discovery.contacts.facts(addr)


def _reverse_snooze(d):
    from mailmind.bootstrap import attention
    return attention.snoozing.reverse(d)


def _reverse_mute(d):
    from mailmind.bootstrap import attention
    return attention.muting.reverse(d)


def _reverse_block(d):
    from mailmind.bootstrap import curation
    return curation.cleanup.reverse_block(d)


def _after_undo():
    stats.invalidate()
    folders.invalidate()            # undo re-added or removed a message: refresh the rail's badges


def _kick(job):
    """A job's next round now."""
    from mailmind.bootstrap import background
    background._kick(job)


def _server_back(account):
    """The account's server answers again: the changes queued for it go now, and its IDLE worker, resting after a connection
    that failed, connects now rather than at the end of a rest that may have grown to minutes."""
    try:
        commands.release(account)
    finally:
        realtime.hurry(account)


def _ai_status():
    from mailmind.bootstrap import assistant
    return assistant.status.report()


_uow = UnitOfWork()
_directory = _Accounts()
_attention = _Attention()


def assemble():
    """The Mailbox's objects, made afresh: the caches, the pool, the sync status, IDLE's workers (none started), Undo's
    stack, and imaplib for every account with nothing else offered. Importing this module assembles them once, which is
    all the command line needs; wiring.assemble makes a new set of every context's."""
    global copies, server_ops, commands, pool, ingest, warm, realtime, stats, folders, queries, bodies, reversals, undo, \
        filing, tidying, syncing, reconciler, digest, folder_changes, image_senders
    reset()
    copies = Copies(_open, imap_quote)
    server_ops = ServerOps(_uow, store, _directory, _open, imap_quote)
    commands = MailCommands(_uow, store, _directory, server_ops)
    pool = Pool(_directory, _open)
    ingest = Ingest(_uow, store, _directory, _open, pool, _Curation(), _attention, fts)
    realtime = Realtime(_directory, _open)
    stats = LiveStats(_directory, _Curation())
    folders = Folders(_uow, store, _directory, pool, ingest, _attention, commands, stats)
    ingest.forgetting_gone(folders.gone)        # a body fetched, or Undo's read, from a folder another client deleted
    warm = Warming(_directory, _open, lambda *a, **kw: ingest.sync_folder(*a, **kw), folders.gone)
    queries = Queries(_uow, store, _attention, folders, _directory)
    image_senders = ImageSenders(_uow, image_senders_store)
    bodies = Bodies(_uow, store, ingest, _Reader(), image_senders)
    reversals = Reversals(_uow, store, _directory, server_ops, commands, ingest)
    undo = Undo(_uow, {"move": reversals.move, "gmail_archive": reversals.gmail_archive,
                       "sweep_back": lambda d: reversals.sweep_back([d])[0], "snooze": _reverse_snooze,
                       "mute": _reverse_mute, "unblock": _reverse_block}, _after_undo, _directory.quiet_error,
                together={"sweep_back": reversals.sweep_back})
    filing = Filing(_uow, store, _directory, commands, ingest, undo, stats, folders, _attention)
    tidying = Tidying(_uow, store, filing, undo)
    syncing = Syncing(_uow, store, _directory, ingest, warm, folders, _attention, _kick, _server_back)
    reconciler = Reconciler(_uow, store, _directory, pool, folders, stats, reconcile_trail)
    digest = Digest(_uow, store, _directory, syncing, _ai_status)
    folder_changes = FolderChanges(_uow, store, _directory, commands, folders)


assemble()

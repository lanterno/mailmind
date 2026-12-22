"""A small fictional mail world, built by the server's own sync.

Three accounts live on the fake IMAP server: Ada on a plain IMAP host, Bea behind Proton Bridge
and Cy on Gmail. Their mail is the .eml corpus beside this file, placed by MAIL below. `build_template`
delivers it, writes a MailMind config that points at the server, and has the server (support/served.py) sync
every folder that holds mail, so the database is what the server itself makes of that mail.

Every address is on example.test and every name is made up.

Delivery is deterministic: the same MAIL into a new FakeIMAPServer gets the same UIDs and
UIDVALIDITY, so conftest builds the database once and copies it for each test.
"""
import json
import os
import re

ROOT = os.path.dirname(os.path.abspath(__file__))
CORPUS = os.path.join(ROOT, "corpus")

ADA, BEA, CY = "ada@example.test", "bea@example.test", "cy@example.test"

# Each account's password, a canary (support/canaries.py): no log, answer or request to an AI provider may hold one.
PASSWORDS = {ADA: "canary-password-ada-7Kq2Vw", BEA: "canary-password-bea-3Hn8Zr", CY: "canary-password-cy-5Tx4Pm"}
# The message whose body carries a canary phrase, and the phrase. It is in Bea's Folders/Clients, which nothing sends to
# an AI provider unasked, so it goes in a request only when a test asks about that message (`asks_ai_about`).
BODY_CANARY = ("bea-clients-01-harbor.eml", "heron-quartz-4471")

# (email, kind, alias, extra folders)
ACCOUNTS = (
    (ADA, "imap", "Ada", ()),
    (BEA, "proton", "Bea", ("Folders/Clients", "Labels/Important")),
    (CY, "gmail", "Cy", ()),
)

SEEN, ANSWERED, DRAFT, FLAGGED = "\\Seen", "\\Answered", "\\Draft", "\\Flagged"

# IMAP commands that change mail on the server, as the fake records them
WRITES = {"APPEND", "CREATE", "DELETE", "RENAME", "STORE", "COPY", "MOVE", "EXPUNGE",
          "UID STORE", "UID COPY", "UID MOVE", "UID EXPUNGE"}

# (corpus file, account, folder, flags, Gmail thread: the file whose X-GM-THRID it shares)
MAIL = (
    ("ada-inbox-01-lunch.eml", ADA, "INBOX", (SEEN, ANSWERED), None),
    ("ada-inbox-02-lunch-confirm.eml", ADA, "INBOX", (), None),
    ("ada-inbox-03-newsletter.eml", ADA, "INBOX", (), None),
    ("ada-inbox-04-ci.eml", ADA, "INBOX", (SEEN,), None),
    ("ada-inbox-05-receipt.eml", ADA, "INBOX", (), None),
    ("ada-inbox-06-outlook-invite.eml", ADA, "INBOX", (), None),
    ("ada-inbox-07-forward-rfc822.eml", ADA, "INBOX", (FLAGGED,), None),
    ("ada-inbox-08-boundaryless.eml", ADA, "INBOX", (), None),
    ("ada-inbox-09-rfc2047-folded.eml", ADA, "INBOX", (), None),
    ("ada-inbox-10-raw-utf8.eml", ADA, "INBOX", (), None),
    ("ada-inbox-11-html-cid.eml", ADA, "INBOX", (), None),
    ("ada-inbox-12-scam.eml", ADA, "INBOX", (), None),
    ("ada-sent-01-lunch-reply.eml", ADA, "Sent", (SEEN,), None),
    ("ada-drafts-01-thunderbird-v1.eml", ADA, "Drafts", (SEEN, DRAFT), None),
    ("ada-drafts-02-thunderbird-v2.eml", ADA, "Drafts", (SEEN, DRAFT), None),
    ("ada-archive-01-old-thread.eml", ADA, "Archive", (SEEN,), None),
    ("ada-trash-01-promo.eml", ADA, "Trash", (SEEN,), None),
    ("bea-inbox-01-client.eml", BEA, "INBOX", (), None),
    ("bea-inbox-02-security.eml", BEA, "INBOX", (SEEN,), None),
    ("bea-clients-01-harbor.eml", BEA, "Folders/Clients", (SEEN,), None),
    ("bea-drafts-01-apple-mail.eml", BEA, "Drafts", (SEEN, DRAFT), None),
    ("cy-inbox-01-thread-start.eml", CY, "INBOX", (SEEN, ANSWERED), None),
    ("cy-sent-01-thread-reply.eml", CY, "[Gmail]/Sent Mail", (SEEN,), "cy-inbox-01-thread-start.eml"),
    ("cy-inbox-02-thread-end.eml", CY, "INBOX", (), "cy-inbox-01-thread-start.eml"),
    ("cy-inbox-03-unrelated.eml", CY, "INBOX", (), None),
)


def raw(name):
    with open(os.path.join(CORPUS, name), "rb") as f:
        return f.read()


def message_id(name):
    import email.parser
    return (email.parser.BytesHeaderParser().parsebytes(raw(name)).get("Message-ID") or "").strip()


def copy_of(pk):
    """The copy the row `pk` is, as a request names one: its message's key, its folder and its uid there. None for a pk with
    no row."""
    import stored
    with stored.read() as c:
        r = c.execute("SELECT message_key, folder, uid FROM messages WHERE pk=?", (pk,)).fetchone()
    return {"key": r["message_key"], "folder": r["folder"], "uid": r["uid"]} if r else None


def variant(name, **headers):
    """Corpus file `name` with some headers replaced, for a test that needs one more message like
    it: variant("ada-inbox-03-newsletter.eml", Message_ID="<issue-219@loom.example.test>").
    Underscores in a keyword become hyphens."""
    data = raw(name)
    head, sep, body = data.partition(b"\r\n\r\n") if b"\r\n\r\n" in data else data.partition(b"\n\n")
    for k, v in headers.items():
        field = k.replace("_", "-").encode()
        head, n = re.subn(rb"(?im)^" + re.escape(field) + rb":[^\r\n]*", field + b": " + v.encode(), head)
        assert n == 1, f"{name} has no single {field.decode()} header"
    return head + sep + body


def populate(server):
    """Create the accounts on `server` and deliver MAIL. Returns {file: (account, folder, uid)}."""
    for email, kind, _, extra in ACCOUNTS:
        server.add_account(email, password=PASSWORDS[email], kind=kind, folders=extra)
    placed = {}
    for name, acct, folder, flags, thread in MAIL:
        uid = server.deliver(acct, folder, raw(name), flags=flags, thread_of=raw(thread) if thread else None)
        placed[name] = (acct, folder, uid)
    return placed


def config(server, smtp=None):
    """The MailMind config for the world's accounts on `server`, sending through `smtp` if given."""
    accounts = []
    for email, _, alias, _ in ACCOUNTS:
        entry = {**server.config_entry(email), "alias": alias}
        if smtp is not None:
            entry.update(smtp_host="127.0.0.1", smtp_port=smtp.port, smtp_starttls=True)
        accounts.append(entry)
    return {"accounts": accounts}


def write_config(server, data_dir, smtp=None):
    with open(os.path.join(data_dir, "mailmind.config.json"), "w") as f:
        json.dump(config(server, smtp), f, indent=2)


def connect_smtp(server, smtp):
    """Give each world account a login on `smtp`, and file what Gmail accounts send in their
    [Gmail]/Sent Mail, threaded with the mail it answers, as Gmail itself does."""
    import email.parser
    kinds = {email_: kind for email_, kind, _, _ in ACCOUNTS}
    for user in kinds:
        smtp.add_user(user, server.accounts[user].password)

    def file_sent(delivery):
        if kinds.get(delivery.user) == "gmail":
            head = email.parser.BytesHeaderParser().parsebytes(delivery.data)
            server.deliver(delivery.user, "[Gmail]/Sent Mail", delivery.data, flags=(SEEN,),
                           thread_of=(head.get("In-Reply-To") or "").strip() or None)
    smtp.on_message = file_sent


def synced_folders():
    """(account, folder) for every folder MAIL puts mail in, INBOX first per account."""
    seen = []
    for _, acct, folder, _, _ in MAIL:
        if (acct, folder) not in seen:
            seen.append((acct, folder))
    return sorted(seen, key=lambda af: ([a for a, *_ in ACCOUNTS].index(af[0]), af[1] != "INBOX"))


def build_template(directory, now, keychain):
    """The world's database, built in `directory` by the server's own first sync with its clock at `now`, from MAIL
    delivered to a fake IMAP server that keeps its passwords in `keychain` (the tests' stand-in, which the server reads
    through a file of its own for the build). Returns its path and where each corpus file landed, which a new server given
    the same MAIL places alike, so a copy serves any number of runs."""
    import fake_keychain
    import served
    import stored
    from fakes.imap_server import FakeIMAPServer
    before = os.environ.get(fake_keychain.VARIABLE)
    kept = os.path.join(directory, "keychain.json")
    os.environ[fake_keychain.VARIABLE] = kept          # where the fake keeps each password, and the server reads it
    try:
        with FakeIMAPServer(keychain=keychain) as srv:
            placed = populate(srv)
            write_config(srv, directory)
            with served.over(directory, now) as server:
                for acct, folder in synced_folders():
                    server.work("sync", acct, folder)
    finally:
        if before is None:
            os.environ.pop(fake_keychain.VARIABLE, None)
        else:
            os.environ[fake_keychain.VARIABLE] = before
        for left in (kept, kept + ".tmp"):
            if os.path.exists(left):
                os.unlink(left)
    path = os.path.join(directory, stored.NAME)
    stored.checkpoint(path)
    return path, placed


class World:
    """A built world for one test: the running fake IMAP and SMTP servers, where each corpus file
    landed, and the data directory holding the database."""

    def __init__(self, server, placed, data_dir, smtp=None):
        self.server, self.placed, self.dir, self.smtp = server, placed, data_dir, smtp
        # How a folder is synced after `deliver`: the server a suite started does it (served.Served.work).
        self.sync = None
        # What each corpus message is known by in `message_identity`, read while every one has its row: its key is
        # looked up by that, so it is found once its copies have gone, and found anew if the account is set up again.
        self._identities = self._read_identities()

    def _read_identities(self):
        import stored
        found = {}
        with stored.read() as c:
            for name, (acct, folder, uid) in self.placed.items():
                r = c.execute("""SELECT i.identity FROM messages m JOIN message_identity i
                                 ON i.key=m.message_key AND i.account=m.account
                                 WHERE m.account=? AND m.folder=? AND m.uid=?""", (acct, folder, uid)).fetchone()
                if r is not None:
                    found[name] = r["identity"]
        return found

    def add_account(self, user, password="app-password", kind=None, folders=()):
        """One more account on the fake IMAP server, and its login on the fake SMTP server: its config entry, which
        sends there as the world's accounts do, so a test of its login logs in at both."""
        entry = self.server.add_account(user, password=password, kind=kind, folders=folders)
        if self.smtp is not None:
            self.smtp.add_user(user, password)
            entry.update(smtp_host="127.0.0.1", smtp_port=self.smtp.port, smtp_starttls=True)
        return entry

    def uid(self, name):
        return self.placed[name][2]

    def pk(self, name):
        """The message's row in the database, by account, folder and UID."""
        import stored
        acct, folder, uid = self.placed[name]
        with stored.read() as c:
            r = c.execute("SELECT pk FROM messages WHERE account=? AND folder=? AND uid=?",
                          (acct, folder, uid)).fetchone()
        return r["pk"] if r else None

    def key(self, name):
        """The message's key: what the page and every request name it by, wherever its copies are now."""
        import stored
        with stored.read() as c:
            r = c.execute("SELECT key FROM message_identity WHERE account=? AND identity=?",
                          (self.placed[name][0], self._identities.get(name))).fetchone()
        return r["key"] if r else None

    def copy(self, name):
        """The message's copy where the corpus put it, as a request names one: its key, folder and uid there."""
        return {"key": self.key(name), "folder": self.placed[name][1], "uid": self.placed[name][2]}

    def whole(self, name):
        """The conversation the message is in, as a command names the row that stands for it: by the message's copy."""
        row = self.row(name)
        return {"copy": self.copy(name), "conversation": {"account": row["account"], "thread_id": row["thread_id"]}}

    def deliver(self, acct, folder, data, flags=()):
        """Put one more message on the server and have the server under test run its own incremental sync of that
        folder, as the background sync would. Returns its UID."""
        uid = self.server.deliver(acct, folder, data, flags=flags)
        if self.sync is None:
            raise RuntimeError("no server is started to sync the folder: the test needs the app fixture")
        self.sync(acct, folder)
        return uid

    def server_flags(self, name, *flags):
        """Another client leaves `name` with these flags alone on the server, where the corpus put it, and tells the app
        nothing."""
        acct, folder, uid = self.placed[name]
        with self.server.lock:
            self.server.mailbox(acct, folder).messages[uid].flags = set(flags)

    def mark(self):
        """A point in the server's command log, for writes()."""
        return len(self.server.commands)

    def writes(self, since=0):
        """The commands since mark() that change mail on the server, as "<account> [<selected
        mailbox>] <command>", without the command's tag."""
        return [f"{c['user']} [{c['mailbox']}] {c['line'].split(' ', 1)[1]}"
                for c in self.server.commands[since:] if c["command"] in WRITES]

    def where(self, name):
        """Where the corpus message `name` is now, found by its Message-ID: on the server (account,
        mailbox, UID, flags) and in the database (account, folder, UID and the flag columns). A row
        a queued move is taking away (pending_removal) is listed nowhere, so it isn't here either."""
        import stored
        mid = message_id(name)
        server = []
        with self.server.lock:
            for user, acct in self.server.accounts.items():
                for box_name, box in acct.mailboxes.items():
                    for uid, m in box.messages.items():
                        if (m.headers().get("Message-ID") or "").strip() == mid:
                            server.append([user, box_name, uid, sorted(m.flags)])
        with stored.read() as c:
            db = [dict(r) for r in c.execute(
                "SELECT account, folder, uid, seen, flagged, answered, draft, is_junk FROM messages "
                "WHERE message_id=? AND pending_removal IS NULL ORDER BY account, folder, uid", (mid,))]
        return {"server": sorted(server), "db": db}

    def where_id(self, message_id):
        """Where on the server the message with this Message-ID is, as where()'s "server" list."""
        with self.server.lock:
            return sorted([user, box_name, uid, sorted(m.flags)]
                          for user, acct in self.server.accounts.items()
                          for box_name, box in acct.mailboxes.items()
                          for uid, m in box.messages.items()
                          if (m.headers().get("Message-ID") or "").strip() == message_id)

    def queued_move(self, name, dest):
        """A move to a folder someone chose, as the app leaves one in the queue and on the undo stack before it goes."""
        import stored
        from datetime import datetime, timezone
        acct, folder, _ = self.placed[name]
        row, mid = self.row(name), message_id(name)
        with stored.write() as c:
            id_ = stored.queue_command(c, {
                "account": acct, "idempotency_key": f"move:{acct}:{mid}:{name}", "kind": "move", "message_id": mid,
                "src_folder": folder, "dest": dest, "next_attempt_at": 0, "created_at": "2026-11-02T12:00:00+00:00",
                "params": json.dumps({"pk": row["pk"], "uid": row["uid"], "epoch": stored.get_uidvalidity(c, acct, folder),
                                      "seen": bool(row["seen"]), "subject": row["subject"], "thread_id": row["thread_id"]})})
            stored.mark_pending_removal(c, row["pk"], id_)
            stored.push_undo(c, json.dumps({
                "kind": "move", "command": id_, "account": acct, "src_folder": folder, "dest_folder": dest,
                "message_id": mid, "label": "Moved", "subject": row["subject"], "thread_id": row["thread_id"]}),
                datetime.now(timezone.utc).isoformat())
        return id_

    def row(self, name):
        import stored
        with stored.read() as c:
            return dict(stored.get_message(c, self.pk(name)))

    def cut_off(self, *pks):
        """These rows as a sync leaves a message its first 64 KiB didn't hold whole: no body kept and no text, so the
        backfill or opening it fetches it. The corpus is all short, so a sync keeps its Inbox's bodies whole; a test of
        fetching one has it forgotten first."""
        import stored
        with stored.write() as c:
            for pk in pks:
                c.execute("DELETE FROM bodies WHERE message_pk=?", (pk,))
                c.execute("DELETE FROM attachments WHERE message_pk=?", (pk,))
                c.execute("UPDATE messages SET body_fetched=0, body_text=NULL, has_attach=0 WHERE pk=?", (pk,))

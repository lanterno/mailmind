"""What MailMind files on a server is in its folder's list at once, with no one opening the folder again (#90): a draft
saved, by the person or the push job, and a message sent, whether MailMind files its copy in Sent or the server does.
The copy is read back into the store before the lists are told, so a view that hears the change shows it, and a draft
saved again never leaves its list without it. Where a copy can't be read back, a draft's, a sent one's or one an Undo
put back, its folder is read again in the background, and `folder-synced` says so. A folder no list has opened stores
nothing, and one its server has numbered afresh is read again rather than have the copy stored under another message's
number.

What a person writes is then in its conversation at once, and is never taken for what they answer or put aside: Reply
still answers the other person's message, Reply later still shows it, and a message that began a conversation meets no
pin made after it. Nor is a note to oneself, stored in Sent as it goes, mail already seen as it arrives.

A view here is the page's (`/api/view/open`); `/api/view/changed` starts no sync, so what it shows is what was stored."""
import json
import time
from datetime import timedelta
from urllib.parse import urlencode

import pytest

from event_stream import Stream
from fixtures import world as w
from server_constants import OUTBOX_BACKOFF_CAP, OUTBOX_MAX_ATTEMPTS
import stored as store

LUNCH = "ada-inbox-01-lunch.eml"
OLD_THREAD = "ada-archive-01-old-thread.eml"
GMAIL_SENT = "[Gmail]/Sent Mail"


class Listed:
    """A folder's list on screen: how many it holds, as its view last said, and what the store lists there."""

    def __init__(self, app, account, folder):
        self.app, self.at = app, (account, folder)
        r = app.post("/api/view/open", {"list": "folder", "account": account, "folder": folder, "first": 0, "count": 50})
        assert r.status == 200 and not r.json.get("catching_up") and not r.json.get("syncing"), r.json
        self.view, self.total = r.json["view"], r.json["total"]

    def hears(self):
        """The change heard, which asks no server anything."""
        r = self.app.post("/api/view/changed", {"view": self.view})
        assert r.status == 200, r.json
        if r.json["batch"]:
            self.total = r.json["batch"]["total"]
        return self

    def rows(self):
        return store.q("SELECT subject, uid, body_text FROM messages WHERE account=? AND folder=? AND "
                       "pending_removal IS NULL ORDER BY uid", *self.at)


def subjects(listed):
    return [r["subject"] for r in listed.rows()]


def until(stream, topic, **data):
    """What the stream carries up to the first `topic` whose data holds `data`, as (topic, data) pairs, it last."""
    heard = []
    while True:
        lines = dict(line.split(": ", 1) for line in stream.event().split("\n") if ": " in line)
        said = json.loads(lines["data"]) if "data" in lines else {}
        heard.append((lines.get("event"), said))
        if lines.get("event") == topic and all(said.get(k) == v for k, v in data.items()):
            return heard


def listening(app):
    stream = Stream(app)
    stream.frame()
    return stream


def swatches(**kw):
    return {"account": w.ADA, "mode": "new", "to": ["lin@example.test"], "subject": "Swatch order", "text": "Two of each.",
            "idempotency_key": "k-swatches", **kw}


def save(app, **kw):
    r = app.post("/api/draft", swatches(**kw))
    assert r.status == 200, r.json
    return r.json


def send(app, body):
    """A message sent, its Undo window passed, and one pass of the outbox."""
    r = app.post("/api/send", body)
    assert r.status == 200 and r.json["queued"], r.json
    app.clock.shift(timedelta(seconds=r.json["undo_seconds"] + 1))
    app.work("outbox")


def selected(world, since, account, folder):
    """How often the folder was selected on its server since: a sync of it, or a copy read back."""
    return [c["line"] for c in world.server.commands[since:]
            if c["user"] == account and c["command"] in ("SELECT", "EXAMINE") and f'"{folder}"' in c["line"]]


# -- a draft ------------------------------------------------------------------------------------------------------------

def test_a_draft_saved_is_in_its_list_as_the_list_hears_of_it(app, world):
    drafts = Listed(app, w.ADA, "Drafts")
    before = drafts.total
    stream = listening(app)
    saved = save(app)
    until(stream, "reconcile", account=w.ADA, folder="Drafts")
    assert drafts.hears().total == before + 1
    [row] = [r for r in drafts.rows() if r["subject"] == "Swatch order"]
    assert "Two of each." in row["body_text"]
    # Saved again, the new copy is there as the old one goes: one row, never none.
    app.clock.shift(timedelta(minutes=1))
    save(app, draft_id=saved["draft_id"], base_version=saved["version"], text="Three of each.")
    until(stream, "reconcile", account=w.ADA, folder="Drafts")
    assert drafts.hears().total == before + 1
    [again] = [r for r in drafts.rows() if r["subject"] == "Swatch order"]
    assert again["uid"] != row["uid"] and "Three of each." in again["body_text"]
    stream.close()


def test_a_draft_the_push_job_saves_is_in_its_list_too(app, world):
    drafts = Listed(app, w.ADA, "Drafts")
    before = drafts.total
    save(app, autosave=True)
    assert drafts.hears().total == before
    app.clock.shift(timedelta(minutes=2))
    stream = listening(app)
    app.work("drafts")
    until(stream, "reconcile", account=w.ADA, folder="Drafts")
    stream.close()
    assert drafts.hears().total == before + 1


def test_a_drafts_copy_that_cant_be_read_back_has_its_folder_read_again(app, world):
    drafts = Listed(app, w.ADA, "Drafts")
    before = drafts.total
    stream = listening(app)
    world.server.fail("UID FETCH", user=w.ADA)
    saved = save(app)
    assert saved["pushed"] is True, saved
    until(stream, "folder-synced", account=w.ADA, folder="Drafts", ok=True)
    stream.close()
    assert drafts.hears().total == before + 1


def test_a_folder_no_list_has_opened_stores_no_copy(app, world):
    # Bea's Sent, which no sync has read.
    since = world.mark()
    app.get(f"/api/folders?account={w.BEA}")
    send(app, {"account": w.BEA, "mode": "new", "to": ["ivo@harbor.example.test"], "subject": "Keys", "text": "With Lin.",
               "idempotency_key": "k-keys"})
    app.settle()
    assert len(world.server.messages(w.BEA, "Sent")) == 1
    assert store.q("SELECT 1 FROM messages WHERE account=? AND folder='Sent'", w.BEA) == []
    assert selected(world, since, w.BEA, "Sent") == []


# -- a message sent -----------------------------------------------------------------------------------------------------

def test_a_message_sent_is_in_sent_once_it_has_gone(app, world):
    sent = Listed(app, w.ADA, "Sent")
    before = sent.total
    app.get(f"/api/folders?account={w.ADA}")
    stream, since = listening(app), world.mark()
    send(app, swatches())
    heard = until(stream, "reconcile", account=w.ADA, folder="Sent")
    stream.close()
    # The tray hears it went first: reading the copy back keeps no one waiting.
    assert "outbox" in [topic for topic, _ in heard]
    assert sent.hears().total == before + 1
    [row] = [r for r in sent.rows() if r["subject"] == "Swatch order"]
    assert "Two of each." in row["body_text"]
    # By the UID its server gave it, with no search of the whole of Sent.
    assert [c["line"] for c in world.server.commands[since:] if c["command"] == "UID SEARCH"] == []


def test_a_message_its_server_files_in_sent_is_there_too(app, world):
    sent = Listed(app, w.CY, GMAIL_SENT)
    before = sent.total
    app.get(f"/api/folders?account={w.CY}")
    stream = listening(app)
    send(app, swatches(account=w.CY))
    until(stream, "reconcile", account=w.CY, folder=GMAIL_SENT)
    stream.close()
    assert sent.hears().total == before + 1
    assert subjects(sent).count("Swatch order") == 1


def test_a_copy_its_server_files_late_comes_as_sent_opens(app, world):
    sent = Listed(app, w.CY, GMAIL_SENT)
    before = sent.total
    app.get(f"/api/folders?account={w.CY}")
    files, world.smtp.on_message = world.smtp.on_message, None
    stream = listening(app)
    send(app, swatches(account=w.CY))
    heard = until(stream, "folder-synced", account=w.CY, folder=GMAIL_SENT, ok=True)
    stream.close()
    assert ("reconcile", GMAIL_SENT) not in [(topic, said.get("folder")) for topic, said in heard]
    assert sent.hears().total == before
    files(world.smtp.messages[-1])
    app.settle()
    assert Listed(app, w.CY, GMAIL_SENT).total == before + 1      # with no minute's wait


@pytest.mark.parametrize("account, name", [(w.ADA, LUNCH), (w.CY, "cy-inbox-01-thread-start.eml")])
def test_a_reply_stored_in_sent_starts_no_follow_up_of_a_thread_that_waited_on_it(app, world, account, name):
    """The thread waited on this reply, so the send's own steps settle that and start no wait of their own. Its copy in
    Sent settles it as well, once stored, and stored before those steps it had them start one."""
    original = world.row(name)
    with app.stopped():
        c = store.conn()
        try:
            c.execute("DELETE FROM followups WHERE account=?", (account,))
            c.execute("INSERT INTO followups(account, thread_id, kind, state, last_msg_ts, due_ts, created_at) "
                      "VALUES(?,?,'received','due',?,1793600000,'2026-11-01T00:00:00+00:00')",
                      (account, original["thread_id"], original["ts"]))
            c.commit()
        finally:
            c.close()
    app.get(f"/api/folders?account={account}")
    stream = listening(app)
    send(app, {"account": account, "mode": "reply", "original_key": original["message_key"], "to": ["lin@example.test"],
               "subject": "Re: " + original["subject"], "text": "Yes.", "idempotency_key": "k-waited"})
    topics = [topic for topic, _ in until(stream, "reconcile", account=account)]
    stream.close()
    assert "followup" in topics
    assert store.q("SELECT kind, state FROM followups WHERE account=? AND thread_id=?", account, original["thread_id"]) == []


def test_a_server_slow_to_give_the_copy_back_holds_up_no_other_send(app, world):
    Listed(app, w.CY, GMAIL_SENT)
    app.get(f"/api/folders?account={w.CY}")
    world.server.stall("EXAMINE", user=w.CY)
    try:
        took = []
        for account in (w.CY, w.ADA):
            began = time.monotonic()
            send(app, swatches(account=account, idempotency_key=f"k-{account}"))
            took.append(time.monotonic() - began)
        assert [m.user for m in world.smtp.messages] == [w.CY, w.ADA]
        assert max(took) < 5, took
    finally:
        world.server.release_stalls()
    app.settle()


def test_a_note_to_oneself_is_judged_by_the_filters_as_it_arrives(app, world):
    Listed(app, w.ADA, "Sent")
    app.get(f"/api/folders?account={w.ADA}")
    assert app.post("/api/filters", {"verb": "create", "q": "subject:swatch", "star": True, "read": False}).status == 200
    stream = listening(app)
    send(app, swatches(to=[w.ADA]))
    until(stream, "reconcile", account=w.ADA, folder="Sent")
    stream.close()
    world.server.deliver(w.ADA, "INBOX", world.smtp.messages[-1].data)
    app.work("sync", w.ADA, "INBOX")
    [here] = store.q("SELECT flagged FROM messages WHERE account=? AND folder='INBOX' AND subject='Swatch order'", w.ADA)
    assert here["flagged"] == 1


def test_a_send_whose_last_step_is_given_up_shows_in_sent_all_the_same(app, world):
    sent = Listed(app, w.ADA, "Sent")
    before = sent.total
    app.get(f"/api/folders?account={w.ADA}")
    world.server.fail("UID STORE", user=w.ADA, times=None)
    lunch = world.key("ada-inbox-02-lunch-confirm.eml")
    send(app, {"account": w.ADA, "mode": "reply", "original_key": lunch, "to": ["lin@example.test"], "subject": "Re: Lunch",
               "text": "Noon.", "idempotency_key": "k-given-up"})
    for _ in range(OUTBOX_MAX_ATTEMPTS):
        app.clock.shift(timedelta(seconds=OUTBOX_BACKOFF_CAP + 1))
        app.work("outbox")
    app.settle()
    assert len(world.smtp.messages) == 1
    assert sent.hears().total == before + 1


# -- what a person wrote, in its conversation ----------------------------------------------------------------------------

def conversation(app, world, name=LUNCH):
    row = world.row(name)
    return app.get("/api/thread?" + urlencode({"account": row["account"], "thread_id": row["thread_id"]})).json


def test_a_reply_saved_and_then_sent_is_never_the_message_reply_answers(app, world):
    Listed(app, w.ADA, "Drafts"), Listed(app, w.ADA, "Sent")
    app.get(f"/api/folders?account={w.ADA}")
    before = conversation(app, world)
    answered = before["reply_key"]
    assert [i["from_addr"] for i in before["items"] if i["key"] == answered] == ["lin@example.test"]
    reply = {"account": w.ADA, "mode": "reply", "original_key": answered, "to": ["lin@example.test"],
             "subject": "Re: Lunch", "text": "Noon it is.", "idempotency_key": "k-noon"}
    saved = app.post("/api/draft", reply).json
    assert saved["pushed"] is True, saved
    drafted = conversation(app, world)
    assert drafted["count"] == before["count"] + 1 and drafted["reply_key"] == answered
    stream = listening(app)
    send(app, {**reply, "draft_id": saved["draft_id"]})
    until(stream, "reconcile", account=w.ADA, folder="Sent")
    stream.close()
    sent = conversation(app, world)
    assert sent["items"][-1]["from_addr"] == w.ADA and sent["reply_key"] == answered


def test_a_reply_between_two_of_ones_own_accounts_is_never_the_message_reply_answers(app, world):
    Listed(app, w.ADA, "Sent")
    app.get(f"/api/folders?account={w.ADA}")
    arrives(app, world, w.BEA, "Keys", "own-1")
    [bea] = store.q("SELECT message_key, thread_id FROM messages WHERE message_id='<own-1@example.test>'")
    stream = listening(app)
    send(app, {"account": w.ADA, "mode": "reply", "original_key": bea["message_key"], "to": [w.BEA], "subject": "Re: Keys",
               "text": "With Lin.", "idempotency_key": "k-own"})
    until(stream, "reconcile", account=w.ADA, folder="Sent")
    stream.close()
    thread = app.get("/api/thread?" + urlencode({"account": w.ADA, "thread_id": bea["thread_id"]})).json
    assert thread["count"] == 2 and thread["reply_key"] == bea["message_key"]


def arrives(app, world, sender, subject, mid, answers="", at="Mon, 02 Nov 2026 11:00:00 +0000"):
    """A message in Ada's Inbox, synced."""
    world.server.deliver(w.ADA, "INBOX", (
        f"From: Someone <{sender}>\r\nTo: Ada <ada@example.test>\r\nSubject: {subject}\r\n"
        f"Message-ID: <{mid}@example.test>\r\n" + (f"In-Reply-To: {answers}\r\n" if answers else "")
        + f"Date: {at}\r\n\r\nWhich blue?\r\n").encode())
    app.work("sync", w.ADA, "INBOX")


def rated_action_needed(app, *mids):
    """What triage makes of these messages, read and forgotten, written while the server is stopped."""
    with app.stopped():
        c = store.conn()
        try:
            for mid in mids:
                [(key,)] = c.execute("SELECT message_key FROM messages WHERE message_id=?", (f"<{mid}@example.test>",)).fetchall()
                c.execute("UPDATE messages SET seen=1 WHERE message_key=?", (key,))
                c.execute("INSERT OR REPLACE INTO assessments(message_key, importance, category) VALUES(?, 5, 'action-needed')", (key,))
            c.commit()
        finally:
            c.close()


def test_an_answer_to_a_conversation_begun_here_still_gets_its_nudge_and_a_note_to_oneself_none(app, world):
    Listed(app, w.ADA, "Sent")
    app.get(f"/api/folders?account={w.ADA}")
    stream = listening(app)
    send(app, swatches())
    until(stream, "reconcile", account=w.ADA, folder="Sent")
    stream.close()
    [began] = store.q("SELECT message_id, thread_id FROM messages WHERE folder='Sent' AND subject='Swatch order'")
    arrives(app, world, "lin@example.test", "Re: Swatch order", "answer", began["message_id"], "Mon, 02 Nov 2026 13:00:00 +0000")
    arrives(app, world, w.ADA, "Buy glaze", "note", at="Mon, 02 Nov 2026 13:00:00 +0000")
    rated_action_needed(app, "answer", "note")
    app.clock.shift(timedelta(days=5))
    app.work("follow-ups")
    nudged = store.q("SELECT thread_id FROM followups WHERE account=? AND kind='received'", w.ADA)
    [note] = store.q("SELECT thread_id FROM messages WHERE message_id='<note@example.test>'")
    assert began["thread_id"] in [n["thread_id"] for n in nudged]
    assert note["thread_id"] not in [n["thread_id"] for n in nudged]


def put_aside(app):
    """The rows of Reply later, as (key, folder)."""
    items = app.get("/api/messages?" + urlencode({"folder": "__replylater__", "limit": 50})).json["items"]
    return [(i["key"], i["folder"]) for i in items]


def test_a_reply_begun_never_stands_for_the_message_put_aside(app, world):
    Listed(app, w.ADA, "Drafts")
    receipt = world.row("ada-inbox-05-receipt.eml")
    assert app.post("/api/replylater", {"account": w.ADA, "thread_id": receipt["thread_id"]}).json["ok"]
    assert put_aside(app) == [(receipt["message_key"], "INBOX")]
    r = app.post("/api/draft", {"account": w.ADA, "mode": "reply", "original_key": receipt["message_key"],
                                "to": ["orders@example.test"], "subject": "Re: receipt", "text": "Where is it?"})
    assert r.json["pushed"] is True, r.json
    assert put_aside(app) == [(receipt["message_key"], "INBOX")]


def test_what_is_put_aside_is_their_message_and_filing_it_leaves_ones_own_in_sent(app, world):
    Listed(app, w.ADA, "Sent")
    app.get(f"/api/folders?account={w.ADA}")
    receipt = world.row("ada-inbox-05-receipt.eml")
    stream = listening(app)
    send(app, {"account": w.ADA, "mode": "reply", "original_key": receipt["message_key"], "to": ["orders@example.test"],
               "subject": "Re: receipt", "text": "I'll look tonight.", "idempotency_key": "k-tonight"})
    until(stream, "reconcile", account=w.ADA, folder="Sent")
    stream.close()
    assert app.post("/api/replylater", {"account": w.ADA, "thread_id": receipt["thread_id"]}).json["ok"]
    assert put_aside(app) == [(receipt["message_key"], "INBOX")]
    sent = len(world.server.messages(w.ADA, "Sent"))
    row = {**world.copy("ada-inbox-05-receipt.eml"), "whole": True}
    assert app.post("/api/command/file", {"verb": "archive", "rows": [row]}).status == 200
    app.settle()
    assert len(world.server.messages(w.ADA, "Sent")) == sent
    assert [box for _, box, _, _ in world.where("ada-inbox-05-receipt.eml")["server"]] == ["Archive"]


def test_a_reply_to_an_older_message_takes_the_conversation_out_of_reply_later(app, world):
    """With no list of Sent ever opened, so the reply isn't stored: what was answered says so by itself."""
    app.get(f"/api/folders?account={w.BEA}")
    first = world.row("bea-inbox-01-client.eml")
    world.server.deliver(w.BEA, "INBOX", (
        "From: Ivo <ivo@harbor.example.test>\r\nTo: Bea <bea@example.test>\r\nSubject: Re: Contract draft v2\r\n"
        f"Message-ID: <photo@example.test>\r\nIn-Reply-To: {first['message_id']}\r\n"
        "Date: Mon, 02 Nov 2026 11:00:00 +0000\r\n\r\nPhoto attached.\r\n").encode())
    app.work("sync", w.BEA, "INBOX")
    assert app.post("/api/replylater", {"account": w.BEA, "thread_id": first["thread_id"]}).json["ok"]
    assert len(put_aside(app)) == 1
    send(app, {"account": w.BEA, "mode": "reply", "original_key": first["message_key"], "to": ["ivo@harbor.example.test"],
               "subject": "Re: Contract draft v2", "text": "The matte one.", "idempotency_key": "k-older"})
    app.settle()
    assert put_aside(app) == []


def test_a_draft_never_stands_for_the_message_that_waits_on_an_answer(app, world):
    Listed(app, w.ADA, "Drafts"), Listed(app, w.ADA, "Sent")
    app.get(f"/api/folders?account={w.ADA}")
    lunch = world.row("ada-inbox-02-lunch-confirm.eml")
    stream = listening(app)
    send(app, {"account": w.ADA, "mode": "reply", "original_key": lunch["message_key"], "to": ["lin@example.test"],
               "subject": "Re: Lunch", "text": "Where shall we go?", "idempotency_key": "k-where"})
    until(stream, "reconcile", account=w.ADA, folder="Sent")
    stream.close()
    app.clock.shift(timedelta(days=5))
    app.work("follow-ups")
    waits = lambda: [(i["folder"], i["snippet"]) for i in app.get("/api/waiting-on-others").json["items"]  # noqa: E731
                     if i["thread_id"] == lunch["thread_id"]]
    [(folder, _)] = before = waits()
    assert folder == "Sent"
    r = app.post("/api/draft", {"account": w.ADA, "mode": "reply", "original_key": lunch["message_key"],
                                "to": ["bo@example.test"], "subject": "Re: Lunch", "text": "Half-written nudge."})
    assert r.json["pushed"] is True, r.json
    assert waits() == before


def test_an_answer_put_aside_outlives_the_message_that_began_the_conversation(app, world):
    Listed(app, w.ADA, "Sent")
    app.get(f"/api/folders?account={w.ADA}")
    stream = listening(app)
    send(app, swatches())
    until(stream, "reconcile", account=w.ADA, folder="Sent")
    [began] = store.q("SELECT message_id, thread_id FROM messages WHERE account=? AND folder='Sent' AND "
                      "subject='Swatch order'", w.ADA)
    world.server.deliver(w.ADA, "INBOX", (
        "From: Lin <lin@example.test>\r\nTo: Ada <ada@example.test>\r\nSubject: Re: Swatch order\r\n"
        f"Message-ID: <answer@example.test>\r\nIn-Reply-To: {began['message_id']}\r\n"
        "Date: Mon, 02 Nov 2026 20:00:00 +0000\r\n\r\nWhich blue?\r\n").encode())
    app.clock.shift(timedelta(hours=9))
    app.work("sync", w.ADA, "INBOX")
    [answer] = store.q("SELECT message_key, thread_id FROM messages WHERE message_id='<answer@example.test>'")
    assert answer["thread_id"] == began["thread_id"]
    assert app.post("/api/replylater", {"account": w.ADA, "thread_id": answer["thread_id"]}).json["ok"]
    app.work("follow-ups")
    app.work("sync", w.ADA, "INBOX")
    assert put_aside(app) == [(answer["message_key"], "INBOX")]
    # A reply to it does meet the pin.
    send(app, {"account": w.ADA, "mode": "reply", "original_key": answer["message_key"], "to": ["lin@example.test"],
               "subject": "Re: Swatch order", "text": "The navy.", "idempotency_key": "k-navy"})
    app.settle()
    stream.close()
    app.work("follow-ups")
    assert put_aside(app) == []


# -- a message put back -------------------------------------------------------------------------------------------------

def test_a_message_undo_puts_back_that_cant_be_read_has_its_folder_read_again(app, world):
    archive = Listed(app, w.ADA, "Archive")
    before = archive.total
    r = app.post("/api/trash", world.copy(OLD_THREAD))
    assert r.status == 200 and r.json["ok"], r.json
    app.settle()
    assert archive.hears().total == before - 1
    stream = listening(app)
    world.server.fail("UID FETCH", user=w.ADA, when=lambda args: "HEADER.FIELDS" in str(args))
    assert app.post("/api/undo", {}).json["ok"]
    until(stream, "folder-synced", account=w.ADA, folder="Archive", ok=True)
    stream.close()
    assert archive.hears().total == before


def test_an_archive_undone_on_gmail_that_cant_be_read_comes_back_to_the_inbox(app, world):
    """Gmail gives the message the Inbox UID it had, which no sync asks for again: it is read by its Message-ID."""
    inbox = Listed(app, w.CY, "INBOX")
    before = inbox.total
    assert app.post("/api/archive", world.copy("cy-inbox-03-unrelated.eml")).json["ok"]
    app.settle()
    assert inbox.hears().total == before - 1
    stream = listening(app)
    world.server.fail("UID FETCH", user=w.CY, when=lambda args: "HEADER.FIELDS" in str(args))
    assert app.post("/api/undo", {}).json["ok"]
    until(stream, "folder-synced", account=w.CY, folder="INBOX", ok=True, new=1)
    stream.close()
    assert inbox.hears().total == before


# -- a folder numbered afresh --------------------------------------------------------------------------------------------

def test_a_copy_filed_in_a_folder_numbered_afresh_takes_no_other_messages_place(app, world):
    drafts = Listed(app, w.ADA, "Drafts")
    save(app)
    ids = {r["message_id"] for r in store.q("SELECT message_id FROM messages WHERE account=? AND folder='Drafts'", w.ADA)}
    held = sorted(world.server.messages(w.ADA, "Drafts"))
    with world.server.lock:                              # one goes elsewhere, and the server numbers the rest from 1
        del world.server.mailbox(w.ADA, "Drafts").messages[held[0]]
    world.server.renumber(w.ADA, "Drafts")
    stream = listening(app)
    r = app.post("/api/draft", swatches(subject="Kiln rota", text="Which week?", idempotency_key="k-kiln"))
    assert r.json["pushed"] is True, r.json
    until(stream, "folder-synced", account=w.ADA, folder="Drafts", ok=True)
    stream.close()
    app.settle()
    drafts.hears()
    stored = store.q("SELECT message_id, subject FROM messages WHERE account=? AND folder='Drafts'", w.ADA)
    on_server = {m.headers()["Message-ID"]: m.headers()["Subject"]
                 for m in world.server.messages(w.ADA, "Drafts").values() if "\\Deleted" not in m.flags}
    assert {r["message_id"].strip(): r["subject"] for r in stored} == on_server
    assert "Kiln rota" in on_server.values() and len(ids & set(on_server)) == len(on_server) - 1


def test_a_draft_neither_read_back_nor_synced_shows_as_its_folder_opens(app, world):
    before = Listed(app, w.ADA, "Drafts").total
    stream = listening(app)
    world.server.fail("UID FETCH", user=w.ADA, times=3, when=lambda args: "HEADER.FIELDS" in str(args))
    assert save(app)["pushed"] is True
    until(stream, "folder-synced", account=w.ADA, folder="Drafts", ok=False)
    stream.close()
    app.settle()
    app.clock.shift(timedelta(seconds=10))
    assert Listed(app, w.ADA, "Drafts").total == before + 1

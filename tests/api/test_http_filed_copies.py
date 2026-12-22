"""What MailMind files on a server is in its folder's list at once, with no one opening the folder again (#90): a
draft saved, by the person or the push job, and a message sent, whether MailMind files its copy in Sent or the server
does. The copy is read back into the store before the lists are told, so a view that hears the change shows it, and a
draft saved again never leaves its list without it. Where a copy can't be read back, a draft's, a sent one's or one an
Undo put back, its folder is read again in the background, and `folder-synced` says so. A folder no list has opened
stores nothing, and one its server has numbered afresh is read again rather than have the copy stored under another
message's number.

What a person writes is then in its conversation at once, and is never taken for what they answer or put aside: Reply
still answers the other person's message, Reply later still shows it, and a message that began a conversation meets no
pin made after it. Nor is a note to oneself, stored in Sent as it goes, mail already seen as it arrives.

A list here is held as a shell holds one (`contract.HeldList`): hearing a change starts no sync, so what it shows is
what was stored."""
import json
import time
from datetime import timedelta
from urllib.parse import urlencode

import pytest

from contract import HeldList, copy_of, whole
from event_stream import Stream
from fixtures import world as w
from server_constants import OUTBOX_BACKOFF_CAP, OUTBOX_MAX_ATTEMPTS
import stored as store

LUNCH = "ada-inbox-01-lunch.eml"
RECEIPT = "ada-inbox-05-receipt.eml"
OLD_THREAD = "ada-archive-01-old-thread.eml"
GMAIL_SENT = "[Gmail]/Sent Mail"


def listed(app, account, folder):
    """A folder's list on screen, its folder read."""
    held = HeldList(app, "folder", account=account, folder=folder)
    assert held.sync == "done"
    return held


def sent_listed(app, account=w.ADA, folder="Sent"):
    """The account's Sent on screen, its folders' parts known."""
    app.get(f"/api/folders?account={account}")
    return listed(app, account, folder)


def heard(held, subject=None):
    """The list's rows once it has heard a change, or those of `subject`."""
    held.hear()
    return [row for row in held.rows if subject in (None, row["subject"])]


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
    return {"account": w.ADA, "mode": "new", "to": ["lin@example.test"], "subject": "Swatch order",
            "text": "Two of each.", "idempotency_key": "k-swatches", **kw}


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


def send_and_file(app, body, folder="Sent"):
    """A message sent, and its copy filed in the account's `folder`: the topics the clients heard, in order."""
    stream = listening(app)
    send(app, body)
    topics = [topic for topic, _ in until(stream, "reconcile", account=body["account"], folder=folder)]
    stream.close()
    return topics


def selected(world, since, account, folder):
    """How often the folder was selected on its server since: a sync of it, or a copy read back."""
    return [c["line"] for c in world.server.commands[since:]
            if c["user"] == account and c["command"] in ("SELECT", "EXAMINE") and f'"{folder}"' in c["line"]]


# -- a draft -----------------------------------------------------------------------------------------------------------

def test_a_draft_saved_is_in_its_list_as_the_list_hears_of_it(app, world):
    drafts = listed(app, w.ADA, "Drafts")
    before = drafts.total
    stream = listening(app)
    saved = save(app)
    until(stream, "reconcile", account=w.ADA, folder="Drafts")
    [row] = heard(drafts, "Swatch order")
    assert row["snippet"] == "Two of each." and drafts.total == before + 1
    # Saved again, the new copy is there as the old one goes: one row, never none.
    app.clock.shift(timedelta(minutes=1))
    save(app, draft_id=saved["draft_id"], base_version=saved["version"], text="Three of each.")
    until(stream, "reconcile", account=w.ADA, folder="Drafts")
    [again] = heard(drafts, "Swatch order")
    assert again["uid"] != row["uid"] and again["snippet"] == "Three of each." and drafts.total == before + 1
    stream.close()


def test_a_draft_the_push_job_saves_is_in_its_list_too(app, world):
    drafts = listed(app, w.ADA, "Drafts")
    before = drafts.total
    save(app, autosave=True)
    assert len(heard(drafts)) == before
    app.clock.shift(timedelta(minutes=2))
    stream = listening(app)
    app.work("drafts")
    until(stream, "reconcile", account=w.ADA, folder="Drafts")
    stream.close()
    assert len(heard(drafts)) == before + 1


def test_a_drafts_copy_that_cant_be_read_back_has_its_folder_read_again(app, world):
    drafts = listed(app, w.ADA, "Drafts")
    before = drafts.total
    stream = listening(app)
    world.server.fail("UID FETCH", user=w.ADA)
    saved = save(app)
    assert saved["pushed"] is True, saved
    until(stream, "folder-synced", account=w.ADA, folder="Drafts", ok=True)
    stream.close()
    assert len(heard(drafts)) == before + 1


def test_a_folder_no_list_has_opened_stores_no_copy(app, world):
    # Bea's Sent, which no sync has read.
    since = world.mark()
    app.get(f"/api/folders?account={w.BEA}")
    send(app, {"account": w.BEA, "mode": "new", "to": ["ivo@harbor.example.test"], "subject": "Keys",
               "text": "With Lin.", "idempotency_key": "k-keys"})
    app.settle()
    assert len(world.server.messages(w.BEA, "Sent")) == 1
    assert store.q("SELECT 1 FROM messages WHERE account=? AND folder='Sent'", w.BEA) == []
    assert selected(world, since, w.BEA, "Sent") == []


# -- a message sent ----------------------------------------------------------------------------------------------------

def test_a_message_sent_is_in_sent_once_it_has_gone(app, world):
    sent = sent_listed(app)
    before, since = sent.total, world.mark()
    # The tray hears it went first: reading the copy back keeps no one waiting.
    assert "outbox" in send_and_file(app, swatches())
    [row] = heard(sent, "Swatch order")
    assert row["snippet"] == "Two of each." and sent.total == before + 1
    # By the UID its server gave it, with no search of the whole of Sent.
    assert [c["line"] for c in world.server.commands[since:] if c["command"] == "UID SEARCH"] == []


def test_a_message_its_server_files_in_sent_is_there_too(app, world):
    sent = sent_listed(app, w.CY, GMAIL_SENT)
    before = sent.total
    send_and_file(app, swatches(account=w.CY), GMAIL_SENT)
    assert len(heard(sent, "Swatch order")) == 1 and sent.total == before + 1


def test_a_copy_its_server_files_late_comes_as_sent_opens(app, world):
    sent = sent_listed(app, w.CY, GMAIL_SENT)
    before = sent.total
    files, world.smtp.on_message = world.smtp.on_message, None
    stream = listening(app)
    send(app, swatches(account=w.CY))
    events = until(stream, "folder-synced", account=w.CY, folder=GMAIL_SENT, ok=True)
    stream.close()
    assert ("reconcile", GMAIL_SENT) not in [(topic, said.get("folder")) for topic, said in events]
    assert len(heard(sent)) == before
    files(world.smtp.messages[-1])
    app.settle()
    assert listed(app, w.CY, GMAIL_SENT).total == before + 1      # with no minute's wait


@pytest.mark.parametrize("account, name", [(w.ADA, LUNCH), (w.CY, "cy-inbox-01-thread-start.eml")])
def test_a_reply_stored_in_sent_starts_no_follow_up_of_a_thread_that_waited_on_it(app, world, account, name):
    """The thread waited on this reply, so the send's own steps settle that and start no wait of their own. Its copy in
    Sent settles it as well, once stored, and stored before those steps it had them start one."""
    original = world.row(name)
    with app.stopped(), store.write() as c:
        c.execute("DELETE FROM followups WHERE account=?", (account,))
        c.execute("INSERT INTO followups(account, thread_id, kind, state, last_msg_ts, due_ts, created_at) "
                  "VALUES(?,?,'received','due',?,1793600000,'2026-11-01T00:00:00+00:00')",
                  (account, original["thread_id"], original["ts"]))
    app.get(f"/api/folders?account={account}")
    stream = listening(app)
    send(app, {"account": account, "mode": "reply", "original_key": original["message_key"], "to": ["lin@example.test"],
               "subject": "Re: " + original["subject"], "text": "Yes.", "idempotency_key": "k-waited"})
    topics = [topic for topic, _ in until(stream, "reconcile", account=account)]
    stream.close()
    assert "followup" in topics
    assert store.q("SELECT kind FROM followups WHERE account=? AND thread_id=?", account, original["thread_id"]) == []


def test_a_server_slow_to_give_the_copy_back_holds_up_no_other_send(app, world):
    sent_listed(app, w.CY, GMAIL_SENT)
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
    sent_listed(app)
    starred = {"verb": "create", "q": "subject:swatch", "star": True, "read": False}
    assert app.post("/api/filters", starred).status == 200
    send_and_file(app, swatches(to=[w.ADA]))
    uid = world.deliver(w.ADA, "INBOX", world.smtp.messages[-1].data)
    assert app.row(w.ADA, "INBOX", uid=uid).json["flagged"]


def test_a_send_whose_last_step_is_given_up_shows_in_sent_all_the_same(app, world):
    sent = sent_listed(app)
    before = sent.total
    world.server.fail("UID STORE", user=w.ADA, times=None)
    lunch = world.key("ada-inbox-02-lunch-confirm.eml")
    send(app, {"account": w.ADA, "mode": "reply", "original_key": lunch, "to": ["lin@example.test"],
               "subject": "Re: Lunch", "text": "Noon.", "idempotency_key": "k-given-up"})
    for _ in range(OUTBOX_MAX_ATTEMPTS):
        app.clock.shift(timedelta(seconds=OUTBOX_BACKOFF_CAP + 1))
        app.work("outbox")
    app.settle()
    assert len(world.smtp.messages) == 1
    assert len(heard(sent)) == before + 1


# -- what a person wrote, in its conversation --------------------------------------------------------------------------

def conversation(app, row):
    """The conversation a list's row is in, as the reader opens it."""
    return app.get("/api/thread?" + urlencode({"account": row["account"], "thread_id": row["thread"]})).json


def test_a_reply_saved_and_then_sent_is_never_the_message_reply_answers(app, world):
    listed(app, w.ADA, "Drafts"), sent_listed(app)
    lunch = app.row(w.ADA, "INBOX", key=world.key(LUNCH)).json
    before = conversation(app, lunch)
    answered = before["reply_key"]
    assert [i["from_addr"] for i in before["items"] if i["key"] == answered] == ["lin@example.test"]
    reply = {"account": w.ADA, "mode": "reply", "original_key": answered, "to": ["lin@example.test"],
             "subject": "Re: Lunch", "text": "Noon it is.", "idempotency_key": "k-noon"}
    saved = app.post("/api/draft", reply).json
    assert saved["pushed"] is True, saved
    drafted = conversation(app, lunch)
    assert drafted["count"] == before["count"] + 1 and drafted["reply_key"] == answered
    send_and_file(app, {**reply, "draft_id": saved["draft_id"]})
    sent = conversation(app, lunch)
    assert sent["items"][-1]["from_addr"] == w.ADA and sent["reply_key"] == answered


def test_a_reply_between_two_of_ones_own_accounts_is_never_the_message_reply_answers(app, world):
    sent_listed(app)
    bea = arrives(app, world, w.BEA, "Keys")
    send_and_file(app, {"account": w.ADA, "mode": "reply", "original_key": bea["key"], "to": [w.BEA],
                        "subject": "Re: Keys", "text": "With Lin.", "idempotency_key": "k-own"})
    answered = conversation(app, bea)
    assert answered["count"] == 2 and answered["reply_key"] == bea["key"]


def arrives(app, world, sender, subject, account=w.ADA, answers="", at="Mon, 02 Nov 2026 11:00:00 +0000"):
    """A message in an account's Inbox, synced: its row there."""
    words = subject.lower().replace(": ", "-").replace(" ", "-")
    uid = world.deliver(account, "INBOX", (
        f"From: Someone <{sender}>\r\nTo: <{account}>\r\nSubject: {subject}\r\nMessage-ID: <{words}@example.test>\r\n"
        + (f"In-Reply-To: {answers}\r\n" if answers else "") + f"Date: {at}\r\n\r\nWhich blue?\r\n").encode())
    return app.row(account, "INBOX", uid=uid).json


def rated_action_needed(app, *rows):
    """What triage makes of these messages, read and forgotten, written while the server is stopped."""
    with app.stopped(), store.write() as c:
        for row in rows:
            c.execute("UPDATE messages SET seen=1 WHERE message_key=?", (row["key"],))
            c.execute("INSERT OR REPLACE INTO assessments(message_key, importance, category) "
                      "VALUES(?, 5, 'action-needed')", (row["key"],))


def begun(app):
    """A conversation begun here, its message filed in Sent: its row there, and its Message-ID."""
    sent = sent_listed(app)
    send_and_file(app, swatches())
    [row] = heard(sent, "Swatch order")
    [stored] = store.q("SELECT message_id FROM messages WHERE message_key=?", row["key"])
    return row, stored["message_id"]


def test_an_answer_to_a_conversation_begun_here_still_gets_its_nudge_and_a_note_to_oneself_none(app, world):
    began, message_id = begun(app)
    answer = arrives(app, world, "lin@example.test", "Re: Swatch order", answers=message_id,
                     at="Mon, 02 Nov 2026 13:00:00 +0000")
    note = arrives(app, world, w.ADA, "Buy glaze", at="Mon, 02 Nov 2026 13:00:00 +0000")
    rated_action_needed(app, answer, note)
    app.clock.shift(timedelta(days=5))
    app.work("follow-ups")
    nudged = store.q("SELECT thread_id FROM followups WHERE account=? AND kind='received'", w.ADA)
    assert {"thread_id": began["thread"]} in nudged and {"thread_id": note["thread"]} not in nudged


def put_aside(app):
    """The copies Reply later shows."""
    return [copy_of(row) for row in app.rows("reply_later")]


def test_a_reply_begun_never_stands_for_the_message_put_aside(app, world):
    listed(app, w.ADA, "Drafts")
    receipt = world.copy(RECEIPT)
    assert app.command("reply_later", receipt, on=True).status == 200
    assert put_aside(app) == [receipt]
    r = app.post("/api/draft", {"account": w.ADA, "mode": "reply", "original_key": receipt["key"],
                                "to": ["orders@example.test"], "subject": "Re: receipt", "text": "Where is it?"})
    assert r.json["pushed"] is True, r.json
    assert put_aside(app) == [receipt]


def test_what_is_put_aside_is_their_message_and_filing_it_leaves_ones_own_in_sent(app, world):
    sent_listed(app)
    receipt = world.copy(RECEIPT)
    send_and_file(app, {"account": w.ADA, "mode": "reply", "original_key": receipt["key"],
                        "to": ["orders@example.test"], "subject": "Re: receipt", "text": "I'll look tonight.",
                        "idempotency_key": "k-tonight"})
    assert app.command("reply_later", receipt, on=True).status == 200
    [row] = app.rows("reply_later")
    assert copy_of(row) == receipt and row["whole"]
    sent = len(world.server.messages(w.ADA, "Sent"))
    assert app.file("archive", whole(row)).status == 200
    app.settle()
    assert len(world.server.messages(w.ADA, "Sent")) == sent
    assert [box for _, box, _, _ in world.where(RECEIPT)["server"]] == ["Archive"]


def test_a_reply_to_an_older_message_takes_the_conversation_out_of_reply_later(app, world):
    """With no list of Sent ever opened, so the reply isn't stored: what was answered says so by itself."""
    app.get(f"/api/folders?account={w.BEA}")
    first = world.row("bea-inbox-01-client.eml")
    later = arrives(app, world, "ivo@harbor.example.test", "Re: Contract draft v2", w.BEA, answers=first["message_id"])
    assert app.command("reply_later", world.whole("bea-inbox-01-client.eml"), on=True).status == 200
    assert put_aside(app) == [copy_of(later)]
    send(app, {"account": w.BEA, "mode": "reply", "original_key": first["message_key"],
               "to": ["ivo@harbor.example.test"], "subject": "Re: Contract draft v2", "text": "The matte one.",
               "idempotency_key": "k-older"})
    app.settle()
    assert put_aside(app) == []


def test_a_draft_never_stands_for_the_message_that_waits_on_an_answer(app, world):
    listed(app, w.ADA, "Drafts"), sent_listed(app)
    lunch = world.row("ada-inbox-02-lunch-confirm.eml")
    send_and_file(app, {"account": w.ADA, "mode": "reply", "original_key": lunch["message_key"],
                        "to": ["lin@example.test"], "subject": "Re: Lunch", "text": "Where shall we go?",
                        "idempotency_key": "k-where"})
    app.clock.shift(timedelta(days=5))
    app.work("follow-ups")
    def waits():
        """The message that stands for the conversation, where a person waits on others: Waiting's, and the brief's card's."""
        [listed] = [row for row in app.rows("waiting") if row["thread"] == lunch["thread_id"]]
        [card] = [it for it in app.get("/api/waiting-on-others").json["items"] if it["key"] == listed["key"]]
        return copy_of(listed), listed["snippet"], card

    before = waits()
    assert before[0]["folder"] == "Sent"
    r = app.post("/api/draft", {"account": w.ADA, "mode": "reply", "original_key": lunch["message_key"],
                                "to": ["bo@example.test"], "subject": "Re: Lunch", "text": "Half-written nudge."})
    assert r.json["pushed"] is True, r.json
    assert waits() == before


def test_an_answer_put_aside_outlives_the_message_that_began_the_conversation(app, world):
    began, message_id = begun(app)
    app.clock.shift(timedelta(hours=9))
    answer = arrives(app, world, "lin@example.test", "Re: Swatch order", answers=message_id,
                     at="Mon, 02 Nov 2026 20:00:00 +0000")
    assert answer["thread"] == began["thread"]
    assert app.command("reply_later", answer, on=True).status == 200
    app.work("follow-ups")
    app.work("sync", w.ADA, "INBOX")
    assert put_aside(app) == [copy_of(answer)]
    # A reply to it does meet the pin.
    send(app, {"account": w.ADA, "mode": "reply", "original_key": answer["key"], "to": ["lin@example.test"],
               "subject": "Re: Swatch order", "text": "The navy.", "idempotency_key": "k-navy"})
    app.settle()
    app.work("follow-ups")
    assert put_aside(app) == []


# -- a message put back ------------------------------------------------------------------------------------------------

def test_a_message_undo_puts_back_that_cant_be_read_has_its_folder_read_again(app, world):
    archive = listed(app, w.ADA, "Archive")
    before = archive.total
    assert app.file("trash", world.copy(OLD_THREAD)).status == 200
    app.settle()
    assert len(heard(archive)) == before - 1
    stream = listening(app)
    world.server.fail("UID FETCH", user=w.ADA, when=lambda args: "HEADER.FIELDS" in str(args))
    assert app.undo().json["count"] == 1
    until(stream, "folder-synced", account=w.ADA, folder="Archive", ok=True)
    stream.close()
    assert len(heard(archive)) == before


def test_an_archive_undone_on_gmail_that_cant_be_read_comes_back_to_the_inbox(app, world):
    """Gmail gives the message the Inbox UID it had, which no sync asks for again: it is read by its Message-ID."""
    inbox = listed(app, w.CY, "INBOX")
    before = inbox.total
    assert app.file("archive", world.copy("cy-inbox-03-unrelated.eml")).status == 200
    app.settle()
    assert len(heard(inbox)) == before - 1
    stream = listening(app)
    world.server.fail("UID FETCH", user=w.CY, when=lambda args: "HEADER.FIELDS" in str(args))
    assert app.undo().json["count"] == 1
    until(stream, "folder-synced", account=w.CY, folder="INBOX", ok=True, new=1)
    stream.close()
    assert len(heard(inbox)) == before


# -- a folder numbered afresh ------------------------------------------------------------------------------------------

def test_a_copy_filed_in_a_folder_numbered_afresh_takes_no_other_messages_place(app, world):
    listed(app, w.ADA, "Drafts")
    save(app)
    in_drafts = "SELECT message_id, subject FROM messages WHERE account=? AND folder='Drafts'"
    ids = {r["message_id"] for r in store.q(in_drafts, w.ADA)}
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
    stored = store.q(in_drafts, w.ADA)
    on_server = {m.headers()["Message-ID"]: m.headers()["Subject"]
                 for m in world.server.messages(w.ADA, "Drafts").values() if "\\Deleted" not in m.flags}
    assert {r["message_id"].strip(): r["subject"] for r in stored} == on_server
    assert "Kiln rota" in on_server.values() and len(ids & set(on_server)) == len(on_server) - 1


def test_a_draft_neither_read_back_nor_synced_shows_as_its_folder_opens(app, world):
    before = listed(app, w.ADA, "Drafts").total
    stream = listening(app)
    world.server.fail("UID FETCH", user=w.ADA, times=3, when=lambda args: "HEADER.FIELDS" in str(args))
    assert save(app)["pushed"] is True
    until(stream, "folder-synced", account=w.ADA, folder="Drafts", ok=False)
    stream.close()
    app.settle()
    app.clock.shift(timedelta(seconds=10))
    assert listed(app, w.ADA, "Drafts").total == before + 1

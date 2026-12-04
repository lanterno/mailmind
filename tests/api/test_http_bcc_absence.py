"""A blind copy goes in the envelope and nowhere else. Whichever way a message leaves, the person Bcc'd is in RCPT TO, and in
no byte the other recipients get, in no copy a server keeps, in no row a reply would read them from and in no export of
the mail. A saved draft keeps them beside its row, off the server, and gives them back when it opens again.

core/crates/mm-compose/tests/builder.rs holds that a build writes no Bcc header, and test_http_send.py records a send's
bytes in full as golden files; here the hidden person's address and name are looked for, by every way of writing them,
in each place a send, a draft and an export leave bytes.
"""
import base64
import io
import json
import re
import zipfile
from datetime import timedelta

import pytest

import stored
from fixtures import world as w

HIDDEN = "hidden.person@example.test"
HIDDEN_NAME = "Quiet Ferris"
BCC = [f"{HIDDEN_NAME} <{HIDDEN}>"]
LUNCH = "ada-inbox-02-lunch-confirm.eml"
THREAD_END = "cy-inbox-02-thread-end.eml"


def no_trace(raw, what="the message"):
    """`raw` names the blind copy in no way: no header, no address, no name."""
    if isinstance(raw, bytes):
        raw = raw.decode("utf-8", "replace")
    assert not re.search(r"^bcc\s*:", raw, re.I | re.M), what
    assert HIDDEN.lower() not in raw.lower(), what
    assert "hidden.person" not in raw.lower(), what
    assert HIDDEN_NAME.lower() not in raw.lower(), what
    assert "ferris" not in raw.lower(), what
    # Nor encoded: the address and the name as base64 would carry them, at each of the three places a run can start.
    for secret in (HIDDEN, HIDDEN_NAME):
        for lead in (b"", b"x", b"xx"):
            run = base64.b64encode(lead + secret.encode()).decode()[4:-4]
            assert run not in raw, what


def deliver(app, seconds=None):
    """Past the Undo Send window (or `seconds`), and one pass of the outbox."""
    app.clock.shift(timedelta(seconds=11 if seconds is None else seconds))
    app.work("outbox")


def new(account=w.ADA, **more):
    return {"account": account, "mode": "new", "to": ["Lin Mori <lin@example.test>"], "subject": "Fabric order",
            "text": "Hi Lin", "bcc": BCC, "idempotency_key": "k-bcc", **more}


def send(app, body):
    r = app.post("/api/send", body)
    assert r.status == 200 and r.json["ok"], r.json
    assert r.json["undo_seconds"] <= 10                        # what deliver() waits out
    return r.json


def copies(world, subject=b"Fabric order", account=w.ADA, folder="Sent"):
    """The copies of what this test sent or saved in a folder, which the world's already holds others beside."""
    return [m.raw for m in world.server.messages(account, folder).values() if subject in m.raw]


def only_delivery(world):
    [delivery] = world.smtp.messages
    return delivery


def holds_the_blind_copy_only_in_its_envelope(world, *also):
    d = only_delivery(world)
    assert HIDDEN in d.rcpts and set(also) <= set(d.rcpts)
    no_trace(d.data, "the bytes on the wire")
    return d


def test_the_checker_finds_each_way_of_naming_them():
    """So that no trace below means no trace."""
    for leak in ("To: lin@example.test\r\nBcc: someone@example.test\r\n\r\nHi", f"X-Envelope-To: {HIDDEN}",
                 f"X: {HIDDEN.upper()}", f'To: "{HIDDEN_NAME}" <q@example.test>', "bcc : x",
                 "X: =?utf-8?b?" + base64.b64encode(f"{HIDDEN_NAME} <{HIDDEN}>".encode()).decode() + "?=",
                 base64.b64encode(f"To: {HIDDEN}".encode()).decode()):
        with pytest.raises(AssertionError):
            no_trace(leak)
    no_trace("To: Lin Mori <lin@example.test>\r\nSubject: Fabric order\r\n\r\nHi Lin\r\n")


def test_a_new_message(app, world):
    send(app, new(cc=["noor@studio.example.test"]))
    deliver(app)
    holds_the_blind_copy_only_in_its_envelope(world, "lin@example.test", "noor@studio.example.test")
    [copy] = copies(world)
    no_trace(copy, "the Sent copy")


def test_a_message_with_only_a_blind_copy_says_so_to_no_one(app, world):
    send(app, new(to=[]))
    deliver(app)
    d = only_delivery(world)
    assert d.rcpts == [HIDDEN]
    no_trace(d.data)
    [copy] = copies(world)
    no_trace(copy, "the Sent copy")


def test_with_a_file(app, world):
    pdf = base64.b64encode(b"%PDF-1.4\n% an order form\n").decode()
    send(app, new(attachments=[{"filename": "order.pdf", "content_type": "application/pdf", "b64": pdf}]))
    deliver(app)
    holds_the_blind_copy_only_in_its_envelope(world, "lin@example.test")
    [copy] = copies(world)
    no_trace(copy, "the Sent copy")


def test_a_reply_a_reply_all_and_a_forward(app, world):
    key = world.key(LUNCH)
    for n, more in enumerate(({"mode": "reply", "original_key": key, "subject": "Re: Lunch"},
                              {"mode": "replyall", "original_key": key, "subject": "Re: Lunch",
                               "cc": ["noor@studio.example.test"]},
                              {"mode": "forward", "original_key": key, "subject": "Fwd: Lunch"})):
        send(app, new(idempotency_key=f"k-{n}", **more))
    deliver(app)
    assert len(world.smtp.messages) == 3
    for d in world.smtp.messages:
        assert HIDDEN in d.rcpts
        no_trace(d.data)
    sent = [raw for raw in copies(world, b"Lunch") if b"Hi Lin" in raw]
    assert len(sent) == 3
    for copy in sent:
        no_trace(copy, "a Sent copy")


def test_from_gmail_which_files_what_it_sends_itself(app, world):
    """Gmail keeps what reached it, so nothing of the envelope may be in those bytes."""
    send(app, new(account=w.CY, mode="reply", original_key=world.key(THREAD_END), subject="Re: Guild meetup venue"))
    deliver(app)
    holds_the_blind_copy_only_in_its_envelope(world)
    [copy] = copies(world, b"\r\nHi Lin", w.CY, "[Gmail]/Sent Mail")
    no_trace(copy, "Gmail's own copy")


def test_what_the_outbox_keeps_to_send_holds_it_only_as_the_envelope(app, world):
    send(app, new())
    [row] = stored.q("SELECT raw, envelope, subject, last_error FROM outbox")
    no_trace(bytes(row["raw"]), "the outbox's bytes")
    assert HIDDEN in json.loads(row["envelope"])


def test_a_message_scheduled_for_later(app, world):
    send_after = int(app.clock.now.timestamp()) + 3600
    send(app, new(send_after=send_after))
    [row] = stored.q("SELECT raw FROM outbox")
    no_trace(bytes(row["raw"]), "the bytes the outbox holds")
    deliver(app, seconds=3601)
    holds_the_blind_copy_only_in_its_envelope(world)


def test_a_saved_draft_keeps_it_off_the_server_and_gives_it_back_when_reopened(app, world):
    """It's kept beside the row instead, to come back when the draft opens again. Other apps read the server's copy."""
    saved = app.post("/api/draft", {k: v for k, v in new().items() if k != "idempotency_key"})
    assert saved.status == 200 and saved.json["ok"], saved.json
    app.work("drafts")
    on_server = copies(world, folder="Drafts")
    assert on_server, "the draft never reached the server"
    for copy in on_server:
        no_trace(copy, "the draft on the server")
    app.work("sync", w.ADA, "Drafts")
    [row] = stored.q("SELECT message_key, folder, uid, recipients FROM messages WHERE account=? AND folder='Drafts' "
                     "AND subject='Fabric order'", w.ADA)
    no_trace(row["recipients"] or "", "what the list keeps of who it is to")
    reopened = app.post("/api/draft/resume", {"key": row["message_key"], "folder": row["folder"], "uid": row["uid"]})
    assert reopened.status == 200, reopened.json
    assert reopened.json["bcc"] == BCC                         # theirs to see, who wrote it
    assert [HIDDEN in str(reopened.json[field]) for field in ("to", "cc")] == [False, False]


def test_a_saved_draft_sent_from_its_server_copy_still_reaches_the_blind_copy(app, world):
    saved = app.post("/api/draft", {k: v for k, v in new().items() if k != "idempotency_key"}).json
    app.work("drafts")
    send(app, new(draft_id=saved["draft_id"]))
    deliver(app)
    holds_the_blind_copy_only_in_its_envelope(world, "lin@example.test")
    for folder in ("Sent", "Drafts"):
        for copy in copies(world, folder=folder):
            no_trace(copy, f"a copy in {folder}")


def test_a_person_both_to_and_bcc_is_written_for_the_to(app, world):
    """They were asked for by name, so that's no leak."""
    send(app, new(to=[HIDDEN, "lin@example.test"]))
    deliver(app)
    d = only_delivery(world)
    assert d.rcpts.count(HIDDEN) == 1 and HIDDEN.encode() in d.data
    assert not re.search(rb"^bcc\s*:", d.data, re.I | re.M)


def sent_and_synced(app, world):
    """A message sent with a blind copy, and its Sent copy synced back as any mail there is: the row it has now."""
    send(app, new())
    deliver(app)
    [uid] = [u for u, m in world.server.messages(w.ADA, "Sent").items() if b"Fabric order" in m.raw]
    app.work("sync", w.ADA, "Sent")
    [row] = stored.q("SELECT pk, message_key, folder, uid, recipients FROM messages WHERE account=? AND folder='Sent' "
                     "AND uid=?", w.ADA, uid)
    return row


def test_replying_to_the_sent_copy_finds_no_one_hidden(app, world):
    """Reply all on your own sent message offers who it was to. It can only know that from the bytes."""
    row = sent_and_synced(app, world)
    assert "lin@example.test" in (row["recipients"] or "") and HIDDEN not in (row["recipients"] or "")
    assert stored.q("SELECT addr FROM message_recipients WHERE addr=?", HIDDEN) == []
    opened = app.get(f"/api/message/body?key={row['message_key']}&folder=Sent&uid={row['uid']}")
    assert opened.status == 200
    assert "lin@example.test" in json.dumps(opened.json["to"])
    no_trace(json.dumps(opened.json, ensure_ascii=False), "the Sent copy as the reader opens it")


def test_no_export_of_the_mail_holds_it(app, world):
    sent_and_synced(app, world)
    for form in ("eml", "mbox"):
        r = app.get(f"/api/export/archive?format={form}")
        assert r.status == 200
        with zipfile.ZipFile(io.BytesIO(r.body)) as z:
            names = z.namelist()
            held = {name: z.read(name) for name in names}
        ours = [name for name, data in held.items() if b"Fabric order" in data]
        assert ours, f"the {form} export holds the message sent"
        for name, data in held.items():
            no_trace(data, f"{name} in the {form} export")
        no_trace("\n".join(names), f"the {form} export's file names")


def test_no_list_or_search_names_them(app, world):
    """What the lists and a search say of the Sent copy is read from its bytes too."""
    sent_and_synced(app, world)
    listed = app.get(f"/api/messages?account={w.ADA}&folder=Sent")
    assert listed.status == 200 and "Fabric order" in json.dumps(listed.json)
    no_trace(json.dumps(listed.json, ensure_ascii=False), "the Sent list")

    def found(q):
        r = app.get(f"/api/search?q={q}")
        assert r.status == 200
        return [item["subject"] for item in r.json["items"]]
    assert "Fabric order" in found("Fabric") and "Fabric order" in found("to:lin@example.test")
    for q in ("hidden.person", HIDDEN, "Ferris", f"to:{HIDDEN}"):
        assert found(q) == [], q

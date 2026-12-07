"""What a sync keeps of new mail beyond its row, over HTTP: an Inbox message that carries an invite is stored with its
body, as opening it would store it, so Today & next has the invite without the message ever being opened; so is one
short enough for the first 64 KiB a sync reads of it to hold all of it, and a longer one waits for the body backfill or
to be opened. Of mail past sixty days a sync reads 16 KiB, its preview the same, but for what Undo brings back. And when a folder is caught up as it opens: once a minute at most, never the Inbox, and at once after
MailMind put mail there. An account's first sync stores what its Inbox held before, which is no new mail."""
import json
from email.message import EmailMessage
from email.policy import SMTP
from urllib.parse import quote, urlencode

import pytest

from event_stream import Stream
from fixtures import world as w
import stored as store

INVITE = "ada-inbox-06-outlook-invite.eml"
DEE = "dee@example.test"            # not one of the world's accounts


def rows(sql, *args):
    c = store.conn()
    try:
        return [dict(r) for r in c.execute(sql, args)]
    finally:
        c.close()


def row(uid, folder="INBOX"):
    [r] = rows("SELECT * FROM messages WHERE account=? AND folder=? AND uid=?", w.ADA, folder, uid)
    return r


def test_an_invite_that_arrives_is_kept_with_its_body(app, world):
    uid = world.deliver(w.ADA, "INBOX", w.variant(INVITE, Message_ID="<invite-again@example.test>"))
    new = row(uid)
    assert new["body_fetched"] == 1 and new["has_attach"] == 1
    assert [r["message_pk"] for r in rows("SELECT message_pk FROM bodies WHERE message_pk=?", new["pk"])] == [new["pk"]]
    assert rows("SELECT filename, content_type, is_inline FROM attachments WHERE message_pk=?", new["pk"]) == [
        {"filename": "invite.ics", "content_type": "text/calendar", "is_inline": 1}]
    events = [e for e in app.get("/api/upcoming").json["items"] if e.get("key") == new["message_key"]]
    assert events and all(e["folder"] == "INBOX" for e in events)


def with_pdf(message_id):
    """A note with a PDF of about 100 KiB: longer than the first 64 KiB of it a sync reads."""
    m = EmailMessage(policy=SMTP)
    m["From"], m["To"], m["Subject"] = "Lin Mori <lin@example.test>", "Ada Park <ada@example.test>", "The plans"
    m["Date"], m["Message-ID"] = "Fri, 30 Oct 2026 09:00:00 +0000", message_id
    m.set_content("The plans, attached.")
    m.add_attachment(b"%PDF-1.4\n" + bytes(100 * 1024), maintype="application", subtype="pdf", filename="plans.pdf")
    return m.as_bytes()


def found(app, words):
    return [r["uid"] for r in app.get(f"/api/search?scope=all&account={w.ADA}&q={quote(words)}").json["items"]
            if r["folder"] == "INBOX"]


def test_a_short_message_is_kept_whole_as_it_arrives_and_a_longer_one_waits_to_be_fetched(app, world):
    short = world.deliver(w.ADA, "INBOX", w.variant("ada-inbox-02-lunch-confirm.eml", Message_ID="<no-invite@example.test>")
                          .replace(b"See you there.", b"See you at the boathouse."))
    kept = row(short)
    assert kept["body_fetched"] == 1 and kept["snippet"] and "boathouse" in kept["body_text"]
    assert [r["message_pk"] for r in rows("SELECT message_pk FROM bodies WHERE message_pk=?", kept["pk"])] == [kept["pk"]]
    longer = world.deliver(w.ADA, "INBOX", with_pdf("<plans@example.test>"))
    waits = row(longer)
    assert waits["body_fetched"] == 0 and waits["snippet"] and waits["body_text"] is None
    assert rows("SELECT message_pk FROM bodies WHERE message_pk=?", waits["pk"]) == []
    # Search finds what the short one says at once.
    assert found(app, "boathouse") == [short]
    # Opened, the short one asks its server nothing, and the longer one is fetched whole, attachment and all.
    since = world.mark()
    copy = {"key": kept["message_key"], "folder": "INBOX"}
    assert "boathouse" in app.get("/api/message/body?" + urlencode(copy)).json["text"]
    assert [c for c in world.server.commands[since:] if c["command"] == "UID FETCH"] == []
    opened = app.get("/api/message/body?" + urlencode({"key": waits["message_key"], "folder": "INBOX"})).json
    assert [a["filename"] for a in opened["attachments"]] == ["plans.pdf"]
    assert row(longer)["body_fetched"] == 1


def test_an_invite_filed_elsewhere_waits_to_be_opened(app, world):
    uid = world.deliver(w.ADA, "Archive", w.variant(INVITE, Message_ID="<invite-filed@example.test>"))
    assert row(uid, "Archive")["body_fetched"] == 0


# ── a folder's catch-up as it opens ──────────────────────────────────────

CONFIRM = "ada-inbox-02-lunch-confirm.eml"
CLIENTS = "Clients"


def catch_ups(world, folder):
    """The searches above a folder's watermark (`UNDELETED UID n:*`): the catch-ups its opening ran."""
    return [c for c in world.server.commands_for(w.ADA, "UID SEARCH")
            if c["mailbox"] == folder and "UID" in c["args"]]


def opened(app, folder):
    r = app.get(f"/api/messages?account={w.ADA}&folder={folder}")
    assert r.status == 200, r.json
    app.settle()                                 # the catch-up it set going has ended
    return r.json


def test_a_folder_opened_again_soon_is_caught_up_once(app, world):
    for _ in range(3):
        opened(app, "Archive")
    assert len(catch_ups(world, "Archive")) == 1


def test_opening_the_inbox_leaves_it_to_the_background_sync(app, world):
    opened(app, "INBOX")
    assert catch_ups(world, "INBOX") == []


def test_a_draft_saved_lets_drafts_catch_up_on_its_next_open(app, world):
    opened(app, "Drafts")
    assert app.post("/api/draft", {"account": w.ADA, "mode": "new", "to": ["lin@example.test"],
                                   "subject": "Swatch order", "text": "Two of each."}).json["ok"]
    opened(app, "Drafts")
    assert len(catch_ups(world, "Drafts")) == 2


def test_a_draft_saved_says_what_it_says_in_the_drafts_list(app, world):
    # Beyond the Inbox a sync reads no message's text, but a draft's it does: its row shows what it says from the first,
    # not only its subject until the body backfill comes to it.
    opened(app, "Drafts")
    saved = app.post("/api/draft", {"account": w.ADA, "mode": "new", "to": ["lin@example.test"],
                                    "subject": "Swatch order", "text": "Two of each, in the blue."}).json
    assert saved["ok"] and saved["pushed"]
    opened(app, "Drafts")
    [draft] = [r for r in opened(app, "Drafts")["items"] if r["subject"] == "Swatch order"]
    assert "Two of each, in the blue." in draft["snippet"]


@pytest.mark.parametrize("how", ["one", "conversation", "marked"])
def test_a_move_lets_its_folder_catch_up_on_its_next_open(app, world, how):
    world.server.add_folder(w.ADA, CLIENTS)
    world.server.deliver(w.ADA, CLIENTS, w.variant(CONFIRM, Message_ID="<filed-before@example.test>"))
    opened(app, CLIENTS)                         # its first scan
    opened(app, CLIENTS)                         # read just now: no catch-up
    assert catch_ups(world, CLIENTS) == []
    copy = world.copy(CONFIRM)
    path, body = {"one": ("/api/move", {**copy, "to": CLIENTS}),
                  "conversation": ("/api/thread/move", {**copy, "to": CLIENTS}),
                  "marked": ("/api/bulk/move", {"to": CLIENTS, "rows": [{**copy, "whole": False}]})}[how]
    assert app.post(path, body).status == 200
    app.work("commands")
    assert opened(app, CLIENTS)["items"]
    assert len(catch_ups(world, CLIENTS)) == 1


# ── an account's first sync ──────────────────────────────────────────────

def is_a(frame, topic):
    return f"\nevent: {topic}\n" in f"\n{frame}\n"


def heard_until(stream, topic):
    """What the stream said up to the first `topic` event, that one last."""
    said = [stream.event()]
    while not is_a(said[-1], topic):
        said.append(stream.event())
    return said


def test_an_accounts_first_sync_is_no_new_mail_and_what_comes_after_it_is(app, world):
    entry = world.server.add_account(DEE)
    for n in range(3):
        world.server.deliver(DEE, "INBOX", w.variant(CONFIRM, Message_ID=f"<dee-{n}@example.test>"))
    added = app.post("/api/accounts/add", {"email": DEE, "type": "imap", "host": entry["host"], "port": entry["port"],
                                            "starttls": entry["starttls"],
                                            "credential": {"style": "keychain", "value": "app-password"}})
    assert added.status == 200, added.json
    stream = Stream(app)
    stream.frame()

    app.post("/api/refresh", {})
    app.settle()
    # Muting a thread says so on the stream: everything the sync said comes before it.
    app.post("/api/mute", {"account": w.CY, "thread_id": world.row("cy-inbox-01-thread-start.eml")["thread_id"]})
    said = heard_until(stream, "mute")
    assert any(is_a(f, "sync-done") and DEE in f for f in said), said
    assert not any(is_a(f, "new-mail") for f in said), said
    assert app.get("/api/digest").json["sync"]["result"] == "0 new"
    assert len(rows("SELECT uid FROM messages WHERE account=? AND folder='INBOX'", DEE)) == 3

    world.server.deliver(DEE, "INBOX", w.variant(CONFIRM, Message_ID="<dee-after@example.test>"))
    app.post("/api/refresh", {})
    app.settle()
    arrived = heard_until(stream, "new-mail")[-1]
    assert DEE in arrived and '"count": 1' in arrived, arrived
    assert app.get("/api/digest").json["sync"]["result"] == "1 new"
    stream.close()


def test_a_first_sync_of_one_message_names_none_and_the_one_after_it_names_its_uid(app, world):
    # A first scan that stores one message is no new mail, so no notification names it; the one that comes after is, and
    # new-mail names its UID, so a notification can say whose it is and open it.
    entry = world.server.add_account(DEE)
    world.server.deliver(DEE, "INBOX", w.variant(CONFIRM, Message_ID="<dee-only@example.test>"))
    added = app.post("/api/accounts/add", {"email": DEE, "type": "imap", "host": entry["host"], "port": entry["port"],
                                            "starttls": entry["starttls"],
                                            "credential": {"style": "keychain", "value": "app-password"}})
    assert added.status == 200, added.json
    stream = Stream(app)
    stream.frame()

    app.post("/api/refresh", {})
    app.settle()
    app.post("/api/mute", {"account": w.CY, "thread_id": world.row("cy-inbox-01-thread-start.eml")["thread_id"]})
    said = heard_until(stream, "mute")
    assert any(is_a(f, "sync-done") and DEE in f for f in said), said
    assert not any(is_a(f, "new-mail") for f in said), said

    after = world.server.deliver(DEE, "INBOX", w.variant(CONFIRM, Message_ID="<dee-after-one@example.test>"))
    app.post("/api/refresh", {})
    app.settle()
    arrived = heard_until(stream, "new-mail")[-1]
    assert json.loads(arrived.split("data: ", 1)[1]) == {"account": DEE, "folder": "INBOX", "count": 1, "uid": after}
    stream.close()


# ── how much of older mail a sync reads ──────────────────────────────────

OLD = "Mon, 03 Aug 2026 09:00:00 +0000"     # thirteen weeks before the clock: past the sixty days Today & next reads
RECENT = "Fri, 30 Oct 2026 09:00:00 +0000"


def dated(message_id, date, text, kib):
    """A note of `text` dated `date`, with a PDF of about `kib` KiB: past the 16 KiB a sync reads of older mail, within
    the 64 KiB it reads of recent mail."""
    m = EmailMessage(policy=SMTP)
    m["From"], m["To"], m["Subject"] = "Lin Mori <lin@example.test>", "Ada Park <ada@example.test>", text
    m["Date"], m["Message-ID"] = date, message_id
    m.set_content(text)
    m.add_attachment(b"%PDF-1.4\n" + bytes(kib * 1024), maintype="application", subtype="pdf", filename="plans.pdf")
    return m.as_bytes()


def styled(message_id, date, text):
    """An HTML message dated `date` whose head holds about 24 KiB of style before its body says `text`."""
    style = "".join(f".c{n:03} {{ color: #333333; padding: 4px; }}\n" for n in range(600))
    m = EmailMessage(policy=SMTP)
    m["From"], m["To"], m["Subject"] = "Lin Mori <lin@example.test>", "Ada Park <ada@example.test>", "Styled"
    m["Date"], m["Message-ID"] = date, message_id
    m.set_content(f"<html><head><style>\n{style}</style></head><body><p>{text}</p></body></html>\n", subtype="html")
    return m.as_bytes()


def openings_read(world, since, user):
    """Each FETCH of openings `user` was sent since `since`: the UIDs it named and how many bytes of each it asked."""
    out = []
    for c in world.server.commands[since:]:
        line = c["line"].split(" ", 1)[1]
        if c["user"] == user and c["command"] == "UID FETCH" and "BODY.PEEK[]<0." in line:
            out.append((line.split(" ")[2], int(line.split("<0.")[1].split(">")[0])))
    return out


def test_an_accounts_first_sync_reads_a_smaller_opening_of_mail_past_sixty_days_and_its_previews_say_the_same(
        app, world):
    entry = world.server.add_account(DEE)
    old = world.server.deliver(DEE, "INBOX", dated("<dee-old@example.test>", OLD, "The old plans, attached.", 30))
    recent = world.server.deliver(DEE, "INBOX", dated("<dee-recent@example.test>", RECENT, "Today's plans.", 30))
    html = world.server.deliver(DEE, "INBOX", styled("<dee-styled@example.test>", OLD, "Fish on Fridays."))
    added = app.post("/api/accounts/add", {"email": DEE, "type": "imap", "host": entry["host"], "port": entry["port"],
                                            "starttls": entry["starttls"],
                                            "credential": {"style": "keychain", "value": "app-password"}})
    assert added.status == 200, added.json
    app.settle()
    since = world.mark()
    app.work("sync", DEE, "INBOX")
    # Recent mail's openings as before; older mail's a quarter as long, and one that ended in its HTML's style, before
    # any text, read again as far as recent mail's.
    assert openings_read(world, since, DEE) == [(str(recent), 65536), (f"{old},{html}", 16384), (str(html), 65536)]
    stored = {r["uid"]: r for r in rows("SELECT uid, snippet, body_fetched FROM messages WHERE account=?", DEE)}
    assert {uid: r["snippet"] for uid, r in stored.items()} == {
        old: "The old plans, attached.", recent: "Today's plans.", html: "Fish on Fridays."}
    # What an opening held whole is kept as its body; the old plans' was cut off, and wait for the backfill.
    assert {uid: r["body_fetched"] for uid, r in stored.items()} == {old: 0, recent: 1, html: 1}


def test_older_mail_undo_brings_back_is_read_as_far_as_recent_mail(app, world):
    uid = world.deliver(w.ADA, "INBOX", dated("<ada-old-plans@example.test>", OLD, "The old plans, attached.", 30))
    assert row(uid)["body_fetched"] == 0
    key = row(uid)["message_key"]
    assert app.post("/api/archive", {"key": key, "folder": "INBOX", "uid": uid}).status == 200
    app.settle()
    app.work("commands")
    since = world.mark()
    assert app.post("/api/undo", {}).status == 200
    app.work("commands")
    assert [asked for _, asked in openings_read(world, since, w.ADA)] == [65536]
    [back] = rows("SELECT snippet, body_fetched FROM messages WHERE account=? AND folder='INBOX' AND message_key=?",
                  w.ADA, key)
    assert back == {"snippet": "The old plans, attached.", "body_fetched": 1}


NEWSLETTER = "ada-inbox-03-newsletter.eml"      # from news@loom.example.test


def test_new_mail_is_sorted_by_the_rule_book_the_rules_routes_keep(app, world):
    """The sync's classifier reads the rule book as the rules routes, the Screener and a sweep's plan do: a block
    written in any case holds for the next message from that sender."""
    assert app.post("/api/rules", {"token": "News@Loom.example.test", "verdict": "block"}).status == 200
    uid = world.deliver(w.ADA, "INBOX", w.variant(NEWSLETTER, Message_ID="<issue-301@loom.example.test>"))
    assert (row(uid)["bucket"], row(uid)["is_junk"]) == ("blocked", 1)


def test_a_rule_book_that_isnt_one_stops_no_sync(app, world):
    """A rules document that won't read as rules fails the rules routes, but new mail still comes in, sorted as if no
    rule had been made."""
    with store.write() as c:
        c.execute("INSERT INTO documents(name, body, changed_at) VALUES('rules', ?, '2026-10-30T09:00:00') "
                  "ON CONFLICT(name) DO UPDATE SET body=excluded.body",
                  (json.dumps({"block_senders": ["news@loom.example.test"], "filters": 7}),))
    assert app.get("/api/rules").status == 500
    uid = world.deliver(w.ADA, "INBOX", w.variant(NEWSLETTER, Message_ID="<issue-302@loom.example.test>"))
    assert row(uid)["bucket"] != "blocked"

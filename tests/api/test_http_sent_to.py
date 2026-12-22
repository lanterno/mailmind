"""Whom a listed message went to, over HTTP: every row carries the first two people its To and then its Cc name, each
once, with the name it was written with, and how many more (`sent_to`, `sent_to_more`), so a row of a person's own
mail can name them rather than the person. A folder's list, one conversation a row, a message's row alone, its
conversation, a search, Snoozed, Waiting and the brief carry the same, read from what the store keeps of To and Cc."""
from urllib.parse import urlencode

import pytest

import stored as store
from contract import whole
from fixtures import world as w

LIN = {"name": "Lin Mori", "address": "lin@example.test"}
BEA = {"name": None, "address": "bea@example.test"}


def mail(message_id, subject, to=None, cc=None, sender="Ada Park <ada@example.test>"):
    head = [f"From: {sender}", *([f"To: {to}"] if to else []), *([f"Cc: {cc}"] if cc else []), f"Subject: {subject}",
            "Date: Mon, 02 Nov 2026 10:00:00 +0000", f"Message-ID: {message_id}", "MIME-Version: 1.0",
            "Content-Type: text/plain; charset=utf-8"]
    return ("\r\n".join(head) + "\r\n\r\nSee you all there.\r\n").encode()


@pytest.fixture
def four(app, world):
    """The row in Sent of Ada's mail to four people, two in To and two in Cc, one of whom To names already."""
    to = "Lin Mori <lin@example.test>, bea@example.test"
    cc = '"Stone, Cy" <cy@example.test>, Dee <DEE@example.test>, LIN@example.test'
    uid = world.deliver(w.ADA, "Sent", mail("<four@ada.example.test>", "Plans for four", to, cc), flags=("\\Seen",))
    return app.row(w.ADA, "Sent", uid=uid).json


def whom(row):
    return row["sent_to"], row["sent_to_more"]


def row_of(rows, subject):
    [row] = [r for r in rows if r["subject"] == subject]
    return row


def test_a_folders_rows_name_the_first_two_people_each_went_to_and_count_the_rest(app, four):
    assert whom(four) == ([LIN, BEA], 2)
    rows = app.folder(w.ADA, "Sent")
    assert whom(row_of(rows, "Plans for four")) == ([LIN, BEA], 2)
    assert whom(row_of(rows, "Re: Lunch on Thursday?")) == ([LIN], 0)
    assert whom(row_of(app.folder(w.ADA, "Sent", grouped=True), "Plans for four")) == ([LIN, BEA], 2)


def test_mail_from_someone_else_names_whom_it_went_to_too(app):
    lunch = row_of(app.folder(w.ADA), "Lunch on Thursday?")
    assert [person["address"] for person in lunch["sent_to"]] == [w.ADA]


def test_a_name_decoded_from_an_encoded_word_keeps_its_comma(app, world):
    mori = "=?utf-8?q?Mori=2C_Lin?= <lin@example.test>"
    world.deliver(w.ADA, "Sent", mail("<mori@ada.example.test>", "Notes", to=mori))
    assert whom(row_of(app.folder(w.ADA, "Sent"), "Notes")) == ([{**LIN, "name": "Mori, Lin"}], 0)


def test_a_draft_that_names_no_one_yet_names_no_one(app, world):
    world.deliver(w.ADA, "Drafts", mail("<empty@ada.example.test>", "Half a thought"), flags=("\\Draft",))
    assert whom(row_of(app.folder(w.ADA, "Drafts"), "Half a thought")) == ([], 0)


def test_a_conversation_and_a_search_name_them_as_the_list_does(app, four):
    reply = row_of(app.folder(w.ADA, "Sent"), "Re: Lunch on Thursday?")
    thread = app.get("/api/thread?" + urlencode({"account": w.ADA, "thread_id": reply["thread"]})).json["items"]
    named = {m["key"]: [person["addr"] for person in m["sent_to"]] for m in thread}
    assert len(named) == 3 and named.pop(reply["key"]) == ["lin@example.test"]
    assert set(map(tuple, named.values())) == {(w.ADA,)}
    assert whom(row_of(app.search("Plans for four"), "Plans for four")) == whom(four)


def test_snoozed_waiting_and_the_brief_name_them_as_the_list_does(app, world, four):
    lunch = row_of(app.folder(w.ADA), "Lunch on Thursday?")
    with app.stopped(), store.write() as c:
        c.execute("INSERT INTO followups(account, thread_id, kind, state, first_sent_ts, last_msg_ts, due_ts, "
                  "created_at) VALUES(?,?,'sent','due',1793500000,1793500000,1793600000,'2026-11-01T00:00:00+00:00')",
                  (w.ADA, four["thread"]))
        store.save_summary(c, world.pk("ada-inbox-01-lunch.eml"), "A summary.", 4, "personal", "Say yes", "stub",
                           "2026-11-02T11:00:00+00:00")
    assert whom(row_of(app.rows("waiting"), "Plans for four")) == whom(four)
    assert whom(row_of(app.rows("needs_you"), "Lunch on Thursday?")) == whom(lunch)
    [item] = [it for it in app.get("/api/digest").json["items"] if it["key"] == lunch["key"]]
    assert ([person["addr"] for person in item["sent_to"]], item["sent_to_more"]) == ([w.ADA], 0)
    others = row_of(app.get("/api/waiting-on-others").json["items"], "Plans for four")
    assert [person["addr"] for person in others["sent_to"]] == ["lin@example.test", "bea@example.test"]
    assert others["sent_to_more"] == 2
    assert app.snooze(whole(four), preset="tomorrow").status == 200
    assert whom(row_of(app.rows("snoozed"), "Plans for four")) == whom(four)

"""The senders whose images always show, listed for Settings (GET /api/sender/images): each address as it is kept, in order,
and only as far as what is kept holds addresses. One is let go with the same POST that kept it (`allow` false), and it leaves the
list. Saying one is kept is test_http_sender_images.py's.
"""
import json

import stored as store

LOOM, LIN = "news@loom.example.test", "lin@example.test"
NEWSLETTER = "ada-inbox-03-newsletter.eml"          # from the Loom


def listed(app):
    r = app.get("/api/sender/images")
    assert r.status == 200, r.json
    return r.json


def say(app, address, allow):
    r = app.post("/api/sender/images", {"address": address, "allow": allow})
    assert r.status == 200, r.json
    return r.json


def test_none_are_kept_until_a_person_says_so(app):
    assert listed(app) == {"senders": []}


def test_those_kept_are_listed_as_they_are_kept_in_order(app):
    say(app, "  NEWS@Loom.Example.TEST ", True)
    say(app, LIN, True)
    say(app, LIN, True)
    assert listed(app) == {"senders": [LIN, LOOM]}


def test_one_let_go_leaves_the_list_and_its_messages_wait_to_be_asked_again(app, world):
    say(app, LOOM, True)
    say(app, LIN, True)
    assert say(app, LOOM, False) == {"ok": True, "address": LOOM, "allow": False}
    assert listed(app) == {"senders": [LIN]}
    copy = world.copy(NEWSLETTER)
    opened = app.get(f"/api/message/body?key={copy['key']}&folder={copy['folder']}&uid={copy['uid']}").json
    assert opened["images_allowed"] is False


def test_what_was_kept_by_hand_is_listed_as_far_as_it_holds_addresses(app):
    with app.stopped(), store.write() as c:
        c.execute("INSERT INTO documents(name, body, changed_at) VALUES('image_senders', ?, '2026-11-01T00:00:00+00:00')",
                  (json.dumps([LIN, "not one", 7, "LIN@example.test", "Loom <news@loom.example.test>"]),))
    assert listed(app) == {"senders": [LIN]}


def test_a_read_only_process_lists_them_too(app):
    say(app, LOOM, True)
    app.env["MAILMIND_PROFILE"] = "read-only"
    app.restart()
    assert listed(app) == {"senders": [LOOM]}

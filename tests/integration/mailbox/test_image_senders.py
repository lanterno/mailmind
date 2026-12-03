"""Always showing a sender's images, through its route and a message opened. What names a sender, how the database keeps
them and the use case are tests/unit/mailbox/test_image_senders.py's; what any server answers is
tests/api/test_http_sender_images.py's."""
import json
import urllib.parse

import pytest

import problems
from mailmind.bootstrap import mailbox
from mailmind.platform.db.uow import UnitOfWork

NEWSLETTER = "ada-inbox-03-newsletter.eml"          # from the Loom, with a remote image
LUNCH = "ada-inbox-01-lunch.eml"                    # from Lin
LOOM, LIN = "news@loom.example.test", "lin@example.test"
PIXEL = "https://loom.example.test/pixel.gif"
NOT_AN_ADDRESS = problems.refused("Images are always shown for one address, such as name@example.com.")
NO_IMAGES = ("sandbox allow-same-origin; default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:; "
             "base-uri 'none'; form-action 'none'; frame-ancestors 'self'")


def kept():
    with UnitOfWork().read() as c:
        row = c.execute("SELECT body FROM documents WHERE name='image_senders'").fetchone()
    return None if row is None else json.loads(row["body"])


def opened(app, copy):
    return app.get("/api/message/body?" + urllib.parse.urlencode(copy)).json


def frame(app, copy, **more):
    return app.get("/api/message/body.html?" + urllib.parse.urlencode({**copy, **more}))


def test_a_sender_allowed_is_kept_and_its_message_says_so(app, world, data_dir):
    newsletter, lunch = world.copy(NEWSLETTER), world.copy(LUNCH)
    assert opened(app, newsletter)["images_allowed"] is False and kept() is None
    r = app.post("/api/sender/images", {"address": " News@Loom.Example.TEST ", "allow": True})
    assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": True})
    assert kept() == [LOOM] and not list(data_dir.glob("*image*"))
    assert opened(app, newsletter)["images_allowed"] is True
    assert opened(app, lunch)["images_allowed"] is False


def test_let_go_a_sender_is_asked_about_again(app, world):
    newsletter = world.copy(NEWSLETTER)
    app.post("/api/sender/images", {"address": LOOM, "allow": True})
    app.post("/api/sender/images", {"address": LIN, "allow": True})
    r = app.post("/api/sender/images", {"address": "NEWS@loom.example.test", "allow": False})
    assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": False})
    assert kept() == [LIN] and opened(app, newsletter)["images_allowed"] is False


def test_saying_it_again_answers_the_same(app):
    asked = {"address": LOOM, "allow": True}
    first = app.post("/api/sender/images", asked)
    again = app.post("/api/sender/images", asked)
    assert (first.status, first.json) == (again.status, again.json) == (200, {"ok": True, **asked})
    never = app.post("/api/sender/images", {"address": LIN, "allow": False})
    assert (never.status, never.json) == (200, {"ok": True, "address": LIN, "allow": False}) and kept() == [LOOM]


def test_it_changes_nothing_else_a_message_opened_says_and_its_frame_still_waits_to_be_asked(app, world):
    newsletter = world.copy(NEWSLETTER)
    before = opened(app, newsletter)
    assert before["blocked_images"] == 1 and PIXEL not in before["html"]
    app.post("/api/sender/images", {"address": LOOM, "allow": True})
    after = opened(app, newsletter)
    assert after == {**before, "images_allowed": True}
    unasked = frame(app, newsletter)
    assert unasked.headers["content-security-policy"] == NO_IMAGES and PIXEL not in unasked.body.decode()
    asked = frame(app, newsletter, images="1")
    assert "img-src data: https:" in asked.headers["content-security-policy"] and PIXEL in asked.body.decode()


def test_a_prefetch_says_nothing_of_images(app, world):
    app.post("/api/sender/images", {"address": LOOM, "allow": True})
    assert opened(app, {**world.copy(NEWSLETTER), "prefetch": "1"}) == {"ok": True, "prefetched": True}


@pytest.mark.parametrize("address", ["loom", "loom.example.test", "The Weekly Loom <news@loom.example.test>",
                                     "news@loom.example.test, lin@example.test", "", None])
@pytest.mark.parametrize("allow", [True, False])
def test_what_isnt_an_address_is_refused_in_words_and_nothing_is_kept(app, address, allow):
    app.post("/api/sender/images", {"address": LIN, "allow": True})
    r = app.post("/api/sender/images", {"address": address, "allow": allow})
    assert (r.status, r.json) == (400, NOT_AN_ADDRESS)
    assert r.headers["content-type"] == problems.CONTENT_TYPE and kept() == [LIN]


def test_no_address_is_refused_in_the_same_words(app):
    r = app.post("/api/sender/images", {"allow": True})
    assert (r.status, r.json) == (400, NOT_AN_ADDRESS) and kept() is None


@pytest.mark.parametrize("body", [{"address": 5, "allow": True}, {"address": [LOOM], "allow": True}, {"address": LOOM},
                                  {"address": LOOM, "allow": None}, {"address": LOOM, "allow": "true"},
                                  {"address": LOOM, "allow": 1}])
def test_a_field_that_wont_read_is_the_schemas_400(app, body):
    r = app.post("/api/sender/images", body)
    assert (r.status, r.json) == (400, problems.BAD_REQUEST) and kept() is None


def test_the_use_case_is_handed_what_the_request_said(app, monkeypatch):
    got = []
    monkeypatch.setattr(mailbox.image_senders, "change", lambda b: got.append(dict(b)) or {"ok": True, "address": LOOM, "allow": True})
    assert app.post("/api/sender/images", {"address": LOOM, "allow": True, "extra": 1}).status == 200
    assert got == [{"address": LOOM, "allow": True}]


def test_only_a_post_reaches_it(app):
    r = app.get("/api/sender/images")
    assert (r.status, r.json) == (404, problems.NO_ROUTE)


def test_a_read_only_process_keeps_it_too_and_asks_no_server(app, world, monkeypatch):
    """It changes only what this Mac keeps, as a rule or a snippet does."""
    newsletter = world.copy(NEWSLETTER)
    opened(app, newsletter)                           # its body, read before the change
    monkeypatch.setenv("MAILMIND_PROFILE", "read-only")
    since = len(world.server.commands)
    r = app.post("/api/sender/images", {"address": LOOM, "allow": True})
    assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": True})
    assert kept() == [LOOM] and opened(app, newsletter)["images_allowed"] is True
    assert world.server.commands[since:] == []

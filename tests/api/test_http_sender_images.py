"""Always showing a sender's images, over HTTP: a person says so once for an address (POST /api/sender/images) and it is
kept, so each message of theirs says its images may be asked for unprompted (`images_allowed` in a message opened), and no
other sender's does. It changes nothing else a message opened says, and its frame still loads images only when asked.

The first test records each answer to a change in tests/golden/http_sender_images/; the rest say what follows from one.
"""
import json
from urllib.parse import urlencode

import problems
from fixtures import world as w
import stored as store

NEWSLETTER = "ada-inbox-03-newsletter.eml"          # from the Loom, with a remote image
LUNCH = "ada-inbox-01-lunch.eml"                    # from Lin
QUILT = "ada-inbox-11-html-cid.eml"                 # Lin's too
CLIENT = "bea-inbox-01-client.eml"                  # another account's, from someone else
LOOM, LIN = "news@loom.example.test", "lin@example.test"
PIXEL = "https://loom.example.test/pixel.gif"
NOT_AN_ADDRESS = problems.refused("Images are always shown for one address, such as name@example.com.")
NO_IMAGES = ("sandbox allow-same-origin; default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:; "
             "base-uri 'none'; form-action 'none'; frame-ancestors 'self'")
WITH_IMAGES = NO_IMAGES.replace("img-src data:", "img-src data: https:")


def kept():
    """What the database keeps as the image_senders document, its JSON parsed, or None."""
    with store.read() as c:
        row = c.execute("SELECT body FROM documents WHERE name='image_senders'").fetchone()
    return None if row is None else json.loads(row["body"])


def say(app, address, allow):
    return app.post("/api/sender/images", {"address": address, "allow": allow})


def test_a_persons_own_app_takes_no_servers_word_on_who_sent_a_message(app, world):
    # Lin writes from Ada's own domain, and what would say so could be anyone's: only an install's mail server is known to
    # write its verdict on every message.
    assert opened(app, world.copy(LUNCH))["own_domain"] is None


def opened(app, copy):
    r = app.get("/api/message/body?" + urlencode(copy))
    assert r.status == 200, r.json
    return r.json


def allowed(app, world, name):
    return opened(app, world.copy(name))["images_allowed"]


def frame(app, copy, **more):
    return app.get("/api/message/body.html?" + urlencode({**copy, **more}))


def test_each_change_and_each_refusal_answers_as_recorded(app, golden, world):
    def post(label, body):
        return golden.record(label, app.post("/api/sender/images", body))

    post("allow a sender", {"address": LOOM, "allow": True})
    post("allow it again", {"address": LOOM, "allow": True})
    post("allow one typed in capitals with spaces around it", {"address": "  LIN@Example.TEST ", "allow": True})
    golden.note("the image_senders document", kept())
    post("let one go", {"address": "News@Loom.Example.Test", "allow": False})
    post("let it go again", {"address": LOOM, "allow": False})
    post("let go one never allowed", {"address": "noor@studio.example.test", "allow": False})
    golden.note("the image_senders document after", kept())
    for label, address in (("a bare name", "loom"), ("a domain", "loom.example.test"),
                           ("a name with its address in brackets", "The Weekly Loom <news@loom.example.test>"),
                           ("two addresses", "news@loom.example.test, lin@example.test"),
                           ("an address with a space in it", "news @loom.example.test"), ("nothing", ""), ("null", None)):
        post(f"allow {label}", {"address": address, "allow": True})
        post(f"let go {label}", {"address": address, "allow": False})
    post("allow with no address", {"allow": True})
    post("an address that is a number", {"address": 5, "allow": True})
    post("no allow", {"address": LOOM})
    post("an allow that is a word", {"address": LOOM, "allow": "yes"})
    post("an allow that is a number", {"address": LOOM, "allow": 1})
    post("an allow that is null", {"address": LOOM, "allow": None})
    golden.record("a GET of it: those kept, listed", app.get("/api/sender/images"))
    golden.note("the image_senders document at the end", kept())


def test_a_sender_allowed_has_its_messages_say_so_and_no_other_senders_do(app, world):
    assert not any(allowed(app, world, name) for name in (NEWSLETTER, LUNCH, QUILT, CLIENT))
    r = say(app, LOOM, True)
    assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": True})
    assert allowed(app, world, NEWSLETTER) is True
    assert not any(allowed(app, world, name) for name in (LUNCH, QUILT, CLIENT))
    assert say(app, LIN, True).status == 200
    assert allowed(app, world, LUNCH) is True and allowed(app, world, QUILT) is True      # every message of Lin's
    assert allowed(app, world, CLIENT) is False and kept() == [LIN, LOOM]


def test_the_case_of_an_address_never_matters(app, world):
    r = say(app, "  NEWS@Loom.Example.TEST\n", True)
    assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": True})
    assert kept() == [LOOM] and allowed(app, world, NEWSLETTER) is True
    # A message whose own From is in capitals is that sender's too.
    uid = world.deliver(w.ADA, "INBOX", w.variant(NEWSLETTER, From="The Weekly Loom <NEWS@LOOM.Example.Test>",
                                                  Message_ID="<issue-219@loom.example.test>", Subject="Issue 219"))
    issue = app.row(w.ADA, "INBOX", uid=uid).json
    assert opened(app, {"key": issue["key"], "folder": "INBOX", "uid": uid})["images_allowed"] is True
    r = say(app, "news@LOOM.example.test", False)
    assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": False})
    assert kept() == [] and allowed(app, world, NEWSLETTER) is False
    assert opened(app, {"key": issue["key"], "folder": "INBOX", "uid": uid})["images_allowed"] is False


def test_allow_false_turns_it_off_for_that_sender_alone(app, world):
    say(app, LOOM, True)
    say(app, LIN, True)
    r = say(app, LOOM, False)
    assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": False})
    assert allowed(app, world, NEWSLETTER) is False and allowed(app, world, LUNCH) is True and kept() == [LIN]


def test_saying_the_same_again_changes_nothing(app, world):
    for _ in range(3):
        r = say(app, LOOM, True)
        assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": True})
    assert kept() == [LOOM] and allowed(app, world, NEWSLETTER) is True
    for _ in range(2):
        r = say(app, LOOM, False)
        assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": False})
    assert kept() == [] and allowed(app, world, NEWSLETTER) is False


def test_what_isnt_an_address_is_refused_and_what_was_kept_stays(app, world):
    say(app, LOOM, True)
    for address in ("loom", "loom.example.test", "The Weekly Loom <news@loom.example.test>",
                    "news@loom.example.test, lin@example.test", "", None):
        for allow in (True, False):
            r = say(app, address, allow)
            assert (r.status, r.json) == (400, NOT_AN_ADDRESS), (address, allow)
            assert r.headers["content-type"] == problems.CONTENT_TYPE
    assert kept() == [LOOM] and allowed(app, world, NEWSLETTER) is True and allowed(app, world, LUNCH) is False


def test_a_change_with_no_true_or_false_is_a_bad_request_and_keeps_nothing(app, world):
    for body in ({"address": LOOM}, {"address": LOOM, "allow": None}, {"address": LOOM, "allow": "true"},
                 {"address": LOOM, "allow": 1}, {"address": 5, "allow": True}):
        r = app.post("/api/sender/images", body)
        assert (r.status, r.json) == (400, problems.BAD_REQUEST), body
    assert kept() is None and allowed(app, world, NEWSLETTER) is False


def test_it_changes_nothing_else_a_message_opened_says_and_its_frame_still_waits_to_be_asked(app, world):
    newsletter = world.copy(NEWSLETTER)
    before = opened(app, newsletter)
    assert before["images_allowed"] is False and before["blocked_images"] == 1 and PIXEL not in before["html"]
    say(app, LOOM, True)
    assert opened(app, newsletter) == {**before, "images_allowed": True}
    unasked = frame(app, newsletter)
    assert unasked.headers["content-security-policy"] == NO_IMAGES and PIXEL not in unasked.body.decode()
    asked = frame(app, newsletter, images="1")
    assert asked.headers["content-security-policy"] == WITH_IMAGES and PIXEL in asked.body.decode()


def test_it_is_kept_when_the_app_starts_again(app, world):
    say(app, LOOM, True)
    app.restart()
    assert allowed(app, world, NEWSLETTER) is True and allowed(app, world, LUNCH) is False
    say(app, LOOM, False)
    app.restart()
    assert allowed(app, world, NEWSLETTER) is False and kept() == []


def test_a_read_only_process_keeps_it_too_and_writes_nothing_to_a_server(app, world):
    """It changes only what this Mac keeps, as a rule does."""
    opened(app, world.copy(NEWSLETTER))                 # its body, read before the server may write nothing
    app.env["MAILMIND_PROFILE"] = "read-only"
    app.restart()
    since = world.mark()
    r = say(app, LOOM, True)
    assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": True})
    assert kept() == [LOOM] and allowed(app, world, NEWSLETTER) is True
    r = say(app, LOOM, False)
    assert (r.status, r.json) == (200, {"ok": True, "address": LOOM, "allow": False})
    assert kept() == [] and world.writes(since) == []

"""A mail body's own document, what the reader's frame loads (GET /api/message/body.html): its policy and who may frame
it, what it holds of a message, and what it answers for a copy that isn't there, isn't this one's or won't read. A
failure is a document too, under the same policy, or the frame would show a browser's error page.

tests/e2e/browser/test_mail_frame.py holds what a browser makes of it, core/crates/mm-content/tests/frame.rs the document's
own form, and core/crates/mm-server/tests/hostile_mail.rs that broken mail opens; here the route is held to its headers and
to naming one copy and no other.
"""
import html
import urllib.parse

import pytest

import stored
from fixtures import world as w
from server_constants import PAGE_POLICY

TRACKER = "https://tracker.example.test/open.png"
HOSTILE = f"""From: Mallory <mallory@evil.example.test>
To: Ada Park <ada@example.test>
Subject: Hostile
Date: Sun, 01 Nov 2026 09:00:00 +0000
Message-ID: <hostile@evil.example.test>
MIME-Version: 1.0
Content-Type: text/html; charset=utf-8

<p onclick="parent.pwned=1">Hello</p><script>parent.pwned=1</script><img src="{TRACKER}" alt="tracker">
""".encode()
PLAIN = b"""From: Bo Lin <bo@example.test>
To: Ada Park <ada@example.test>
Subject: Plain
Date: Sun, 01 Nov 2026 09:00:00 +0000
Message-ID: <plain@example.test>
Content-Type: text/plain; charset=utf-8

<script>parent.pwned=1</script> & more

On Monday Ada wrote:
> hello
"""
RECEIPT = "ada-inbox-05-receipt.eml"
# mm-server, routes/message.rs: mail_frame_policy(), without images and with.
NO_IMAGES = ("sandbox allow-same-origin; default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:; "
             "base-uri 'none'; form-action 'none'; frame-ancestors 'self'")
WITH_IMAGES = NO_IMAGES.replace("img-src data:", "img-src data: https:")
# mm-mailbox, bodies.rs: GONE, FAILED and NOT_REACHED, what a frame says of a copy that has gone, of a document that
# failed, and of a body whose server didn't answer in time.
GONE = "This message isn’t here any more."
FAILED = "Couldn’t load this message."
NOT_REACHED = "Couldn’t load this message: its mail server didn’t answer in time. Try again in a moment."


def arrived(world, raw):
    """The pk, key and uid of a message that just arrived in Ada's INBOX."""
    uid = world.deliver(w.ADA, "INBOX", raw)
    [r] = stored.q("SELECT pk, message_key FROM messages WHERE account=? AND folder='INBOX' AND uid=?", w.ADA, uid)
    return r["pk"], r["message_key"], uid


def delivered(world, raw):
    """The pk and key of a message that just arrived in Ada's INBOX."""
    return arrived(world, raw)[:2]


def unread_body(app, world, raw):
    """The pk and key of a message that arrived with its body not kept, as a sync leaves one its first bytes didn't hold
    whole: the frame is to fetch it. The corpus is short, so the row is cut off while the server is stopped."""
    pk, key, _ = arrived(world, raw)
    with app.stopped():
        world.cut_off(pk)
    return pk, key


def document(app, key, folder="INBOX", images=None, uid=None, **kw):
    """The frame's document of the copy `key`, `folder` and `uid` name: without a uid, the only copy there."""
    args = {"key": key, "folder": folder, **({"uid": uid} if uid is not None else {}),
            **({"images": images} if images is not None else {})}
    return app.get(f"/api/message/body.html?{urllib.parse.urlencode(args)}", **kw)


def opened(app, key, folder="INBOX", uid=None):
    """What the reader reads of the same copy, as JSON."""
    args = {"key": key, "folder": folder, **({"uid": uid} if uid is not None else {})}
    return app.get(f"/api/message/body?{urllib.parse.urlencode(args)}")


def carries_a_frames_headers(r, policy=NO_IMAGES):
    assert r.headers["content-security-policy"] == policy
    assert r.headers["x-frame-options"] == "SAMEORIGIN"
    assert r.headers["content-type"] == "text/html; charset=utf-8"
    assert r.headers["x-content-type-options"] == "nosniff"
    assert r.headers["cache-control"] == "no-store"
    assert r.headers["referrer-policy"] == "no-referrer"
    return True


# ── its policy, and who may frame what ───────────────────────────────────────────────────────────

@pytest.mark.parametrize("images,policy", [(None, NO_IMAGES), ("0", NO_IMAGES), ("1", WITH_IMAGES), ("true", NO_IMAGES),
                                           ("11", NO_IMAGES), ("", NO_IMAGES)])
def test_its_own_policy_lets_remote_images_in_only_when_asked(app, world, images, policy):
    receipt = world.copy(RECEIPT)
    r = document(app, receipt["key"], receipt["folder"], images)
    assert r.status == 200 and carries_a_frames_headers(r, policy)


def test_its_policy_lets_no_script_run_and_nothing_but_an_image_load():
    """The words of the policy itself: a sandbox with no allow-scripts, nothing by default, and https only for images
    and only when asked."""
    for policy in (NO_IMAGES, WITH_IMAGES):
        directives = dict(d.strip().partition(" ")[::2] for d in policy.split(";"))
        assert directives["sandbox"] == "allow-same-origin" and directives["default-src"] == "'none'"
        assert "script-src" not in directives and "connect-src" not in directives and "frame-src" not in directives
        assert directives["base-uri"] == "'none'" and directives["form-action"] == "'none'"
        assert directives["frame-ancestors"] == "'self'"
        assert [name for name, value in directives.items() if "https:" in value or "*" in value or "http:" in value] \
            == (["img-src"] if policy is WITH_IMAGES else [])


@pytest.mark.parametrize("site,error", [("cross-site", "cross-site request"), ("same-site", "cross-site request"),
                                        ("none", "same-origin request required"), (None, "same-origin request required")])
def test_only_this_origin_may_ask_for_it(app, world, site, error):
    receipt = world.copy(RECEIPT)
    r = document(app, receipt["key"], receipt["folder"], headers={"Sec-Fetch-Site": site})
    assert (r.status, r.json["detail"]) == (403, error)
    assert r.headers["x-frame-options"] == "DENY" and "content-security-policy" not in r.headers


def test_the_page_answers_under_a_policy_of_its_own(app):
    for path in ("/", "/m/ada%40example.test/INBOX"):
        r = app.get(path, headers={"Sec-Fetch-Site": "none"})
        assert r.status == 200 and r.headers["content-security-policy"] == PAGE_POLICY, path
        assert r.headers["x-frame-options"] == "DENY"


def test_no_other_answer_may_be_framed(app, world):
    r = opened(app, world.key(RECEIPT))
    assert r.status == 200 and r.headers["x-frame-options"] == "DENY" and "content-security-policy" not in r.headers
    for answer in (app.get(f"/api/folders?account={w.ADA}"), app.get("/api/digest"),
                   app.open("folder", account=w.ADA, folder="INBOX")):
        assert answer.status == 200 and answer.headers["x-frame-options"] == "DENY"


# ── what it holds ────────────────────────────────────────────────────────────────────────────────

def test_it_is_what_the_sanitizer_left(app, world):
    _, key = delivered(world, HOSTILE)
    read = opened(app, key).json
    assert "Hello" in read["html"] and read["blocked_images"]
    assert read["html"] in document(app, key, images="0").body.decode()
    for images, tracker in (("0", False), ("1", True)):
        got = document(app, key, images=images).body.decode()
        assert "Hello" in got
        assert "<script" not in got and "onclick" not in got and "pwned" not in got
        assert (TRACKER in got) is tracker
        assert got.startswith("<!doctype html>")


def mail(subject, body, ctype="text/html"):
    return (f"From: Lantern Weekly <news@lantern.example.test>\r\nTo: Ada Park <ada@example.test>\r\nSubject: {subject}\r\n"
            f"Date: Sun, 01 Nov 2026 09:00:00 +0000\r\nMessage-ID: <{subject.replace(' ', '-')}@lantern.example.test>\r\n"
            f"MIME-Version: 1.0\r\nContent-Type: {ctype}; charset=utf-8\r\n\r\n{body}").encode()


@pytest.mark.parametrize("subject,body,ctype,designed", [
    ("A newsletter", '<table width="600" bgcolor="#f4efe6"><tr><td>This week</td></tr></table>', "text/html", True),
    ("A sale", '<style>.card{padding:8px}</style><div class="card">Sale</div>', "text/html", True),
    ("A letter", "<div>See you on <b>Saturday</b>.</div>", "text/html", False),
    ("A plain note", '<table width="600"> is only text here', "text/plain", False),
    # The sanitizer takes a script's tag out and keeps its words as text: what was taken out lays nothing out.
    ("A hostile one", '<script>document.write("<center>")</script><p>Hello</p>', "text/html", False),
    # A letter whose words name a layout's marks, Outlook's with its style sheet of type and margins, a highlighted
    # phrase and a signature held to a width at most: letters all, whatever the old rule's text search said.
    ("A note on the quote", "<p>Background: the vendor asked for a revised quote.</p>", "text/html", False),
    ("An Outlook reply", '<html><head><style>p.MsoNormal{margin:0cm;font-size:11.0pt;font-family:"Calibri",sans-serif}'
     "a:link{color:#0563C1;text-decoration:underline}</style></head><body><div class=\"WordSection1\">"
     '<p class="MsoNormal">Hi Ada,</p></div></body></html>', "text/html", False),
    ("A highlighted line", '<div dir="ltr">Please <span style="background-color:rgb(255,255,0)">sign by Friday</span>.</div>',
     "text/html", False),
    ("A signed reply", '<p>Thanks,</p><table style="max-width:400px"><tr><td>Ren, Kumo Studio</td></tr></table>',
     "text/html", False),
])
def test_the_reader_is_told_whether_the_sender_laid_the_mail_out(app, world, subject, body, ctype, designed):
    _, key = delivered(world, mail(subject, body, ctype))
    assert opened(app, key).json["designed"] is designed


def test_an_inline_image_comes_inside_it_once_images_are_asked_for(app, world):
    key = world.key("ada-inbox-11-html-cid.eml")
    assert b"data:image/png;base64," not in document(app, key, images="0").body
    assert b"data:image/png;base64," in document(app, key, images="1").body


def test_plain_text_is_escaped_and_whole(app, world):
    _, key = delivered(world, PLAIN)
    got = document(app, key).body.decode()
    assert "<pre>&lt;script&gt;parent.pwned=1&lt;/script&gt; &amp; more" in got
    assert "On Monday Ada wrote:" in got and "&gt; hello" in got
    assert "<script" not in got


def test_a_message_with_nothing_in_it_says_so(app, world):
    _, key = delivered(world, PLAIN.split(b"\n\n")[0] + b"\n\n")
    assert b"<pre>(no content)</pre>" in document(app, key).body


def test_a_body_not_stored_yet_is_fetched_and_the_mail_stays_unread(app, world):
    pk, key = unread_body(app, world, PLAIN)
    mark = len(world.server.commands_for(w.ADA, "UID FETCH"))
    assert b"&amp; more" in document(app, key).body
    fetched = [c["line"] for c in world.server.commands_for(w.ADA, "UID FETCH")[mark:]]
    assert len(fetched) == 1 and "BODY.PEEK[]" in fetched[0]
    [row] = stored.q("SELECT seen, body_fetched FROM messages WHERE pk=?", pk)
    assert (row["seen"], row["body_fetched"]) == (0, 1)
    [flags] = [sorted(m.flags) for m in world.server.messages(w.ADA, "INBOX").values() if b"<plain@example.test>" in m.raw]
    assert "\\Seen" not in flags
    document(app, key)
    assert len(world.server.commands_for(w.ADA, "UID FETCH")) == mark + 1      # stored now, so asked for once


def test_it_writes_nothing_to_the_server(app, world):
    _, key = unread_body(app, world, HOSTILE)
    mark = world.mark()
    assert document(app, key, images="1").status == 200
    assert world.writes(mark) == []


def test_it_asks_nothing_of_the_ai(app, world, ai):
    _, key = delivered(world, HOSTILE)
    document(app, key)
    document(app, key, images="1")
    assert ai.requests == []


# ── a copy that isn't there, or isn't this one ───────────────────────────────────────────────────

def names_no_copy(r):
    """The frame's own 404 document, with nothing of any message in it."""
    assert r.status == 404 and carries_a_frames_headers(r)
    assert b"Hello" not in r.body and b"pwned" not in r.body and GONE in r.body.decode()
    return True


@pytest.mark.parametrize("wrong", ["", "0", "abc", "1 OR 1=1", "-1", "1.0", " 1", "\u0661", "99999999999999999999999",
                                   "0x1a", "1e1", "1;2", "null"])
def test_a_key_that_names_no_copy_or_wont_read_shows_nothing(app, world, wrong):
    """The world's keys count up from 1, so most of these are beside one that names a message."""
    delivered(world, HOSTILE)
    assert document(app, "1").status == 200
    assert names_no_copy(document(app, wrong))


def test_a_key_with_noughts_before_it_shows_what_the_reader_opens(app, world):
    """The frame reads the key as the body route does, so the two never disagree on which copy a key names."""
    _, key = delivered(world, HOSTILE)
    padded = f"000{key}"
    assert opened(app, padded).status == 200
    got = document(app, padded)
    assert got.status == 200 and carries_a_frames_headers(got)
    assert opened(app, padded).json["html"] in got.body.decode() and got.body == document(app, key).body


@pytest.mark.parametrize("folder", ["", "Archive", "INBOX/", "INBOX' OR '1'='1", "%", "inbox ", "Sent"])
def test_a_key_shows_nothing_from_a_folder_it_has_no_copy_in(app, world, folder):
    _, key = delivered(world, HOSTILE)
    assert names_no_copy(document(app, key, folder))


def test_a_key_or_a_folder_left_out_is_a_document_too(app, world):
    _, key = delivered(world, HOSTILE)
    assert names_no_copy(app.get(f"/api/message/body.html?key={key}"))
    assert names_no_copy(app.get("/api/message/body.html?folder=INBOX"))
    assert names_no_copy(app.get("/api/message/body.html"))


def test_a_renumber_leaves_the_frame_on_the_message_the_page_read(app, world):
    """The page read a message by key and folder: a new UIDVALIDITY gives its row a new pk, and its old pk may come to
    name another message, but the frame shows the message the page read and no other."""
    theirs, key = delivered(world, HOSTILE)
    _, read = delivered(world, PLAIN)
    world.server.renumber(w.ADA, "INBOX")
    app.work("sync", w.ADA, "INBOX")
    assert b"Hello" in document(app, key).body
    mine = document(app, read)
    assert mine.status == 200 and b"&amp; more" in mine.body and b"Hello" not in mine.body


def test_the_key_of_another_accounts_message_shows_only_that_message(app, world):
    """A key is one account's and one Message-ID's: Bea's INBOX copy is hers, never a body of Ada's that shares a folder
    name."""
    _, key = delivered(world, HOSTILE)
    bea = world.copy("bea-inbox-01-client.eml")
    assert bea["folder"] == "INBOX" and bea["key"] != key
    r = document(app, bea["key"], bea["folder"])
    assert r.status == 200 and b"Hello" not in r.body
    first_line = opened(app, bea["key"]).json["text"].strip().splitlines()[0]
    assert html.escape(first_line, quote=False) in r.body.decode()


def test_two_copies_in_one_folder_under_one_key_each_show_their_own_body(app, world):
    """A sender can reuse a Message-ID, so two rows in one folder can share a key, each with a body of its own. The uid
    says which the page read, and the frame shows that one's body and the reader reads the same, whichever is newer or
    listed."""
    first, key, first_uid = arrived(world, HOSTILE)
    second, same, second_uid = arrived(world, HOSTILE.replace(b"Hello", b"Not what you read"))
    assert same == key and first != second
    for uid, mine, theirs in ((first_uid, "Hello", "Not what you read"), (second_uid, "Not what you read", "Hello")):
        got = document(app, key, uid=uid)
        assert got.status == 200 and carries_a_frames_headers(got)
        assert mine in got.body.decode() and theirs not in got.body.decode()
        read = opened(app, key, uid=uid).json
        assert read["uid"] == uid and read["html"] in got.body.decode()
    with app.stopped():
        with stored.write() as c:
            c.execute("UPDATE messages SET pending_removal=1 WHERE pk=?", (first,))     # on its way out, so not listed
    got = document(app, key, uid=first_uid).body.decode()
    assert "Hello" in got and "Not what you read" not in got                   # still the one named


def test_two_copies_in_one_folder_and_no_uid_show_neither(app, world):
    """Without a uid, a key and folder that two rows share name neither: the frame says the message isn't here, and the
    reader is the 404, rather than a guess at one of them."""
    _, key, _ = arrived(world, HOSTILE)
    arrived(world, HOSTILE.replace(b"Hello", b"Not what you read"))
    got = document(app, key)
    assert names_no_copy(got) and b"Not what you read" not in got.body
    assert opened(app, key).status == 404


@pytest.mark.parametrize("uid", ["0", "x", "1.5", "-1", "99999999999999999999999", "1,2", "1:*"])
def test_a_uid_that_names_no_copy_or_wont_read_shows_nothing(app, world, uid):
    _, key = delivered(world, HOSTILE)
    assert names_no_copy(document(app, key, uid=uid))


def test_a_stale_uid_shows_nothing_though_its_message_is_the_only_copy_there(app, world):
    """A new UIDVALIDITY gives the copy another uid: the frame the page kept shows nothing, never a guess."""
    _, key, uid = arrived(world, HOSTILE)
    world.server.renumber(w.ADA, "INBOX", first=500)
    app.work("sync", w.ADA, "INBOX")
    assert names_no_copy(document(app, key, uid=uid))
    assert b"Hello" in document(app, key).body                                  # the only copy, named without a uid


def test_no_message_at_all_is_a_document_too(app, world):
    assert names_no_copy(document(app, 999999))


def test_a_server_that_doesnt_answer_is_a_502_document_that_says_nothing_of_why(app, world):
    """A body whose server dropped the connection (or didn't answer in time) is the server's trouble, not this one's:
    a 502 that asking again may help, as the reader's JSON says too, and the message shows once the server answers."""
    _, key = unread_body(app, world, PLAIN)
    world.server.drop("UID FETCH", user=w.ADA, times=None)
    r = document(app, key, images="1")
    assert r.status == 502 and carries_a_frames_headers(r, WITH_IMAGES)
    body = r.body.decode()
    assert NOT_REACHED in body and "pwned" not in body
    for why in ("abort", "EOF", "Connection", "reset", "UID FETCH", w.ADA):
        assert why not in body, why
    r = opened(app, key)
    assert (r.status, r.json["type"], r.json["detail"]) == (502, "/problems/unreachable", NOT_REACHED), r.json
    world.server.clear_faults()
    assert b"&amp; more" in document(app, key).body


def test_a_failure_of_this_servers_own_is_a_500_document_that_says_nothing_of_why(app, world):
    """The server reached, and the body it sent not kept here: this server's own failure, the fixed 500."""
    pk, key = unread_body(app, world, PLAIN)
    with app.stopped():
        with stored.write() as c:
            c.execute("CREATE TRIGGER keeps_no_body BEFORE INSERT ON bodies BEGIN SELECT RAISE(ABORT, 'pwned'); END")
    r = document(app, key)
    assert r.status == 500 and carries_a_frames_headers(r)
    body = r.body.decode()
    assert FAILED in body and "pwned" not in body and NOT_REACHED not in body
    assert opened(app, key).status == 500
    assert stored.q("SELECT body_fetched FROM messages WHERE pk=?", pk) == [{"body_fetched": 0}]


def test_a_body_the_server_refuses_to_send_shows_as_empty_in_no_words_of_the_servers_and_is_asked_for_again(app, world):
    """A server that says NO to one message's FETCH is taken as having none of it for now (mm-mailbox's fetching.rs):
    the frame says so in its own words, keeps nothing, and shows the message once the server sends it."""
    pk, key = unread_body(app, world, PLAIN)
    world.server.fail("UID FETCH", "NO [SERVERBUG] hunter2-secret-token", user=w.ADA, times=None)
    r = document(app, key)
    assert r.status == 200 and carries_a_frames_headers(r)
    body = r.body.decode()
    assert "<pre>(no content)</pre>" in body
    assert "hunter2" not in body and "SERVERBUG" not in body and "pwned" not in body
    assert stored.q("SELECT body_fetched FROM messages WHERE pk=?", pk) == [{"body_fetched": 0}]
    world.server.clear_faults()
    assert b"&amp; more" in document(app, key).body


@pytest.mark.parametrize("path", ["/api/message/{pk}/body.html?key={key}", "/api/message/{pk}/body.html",
                                  "/api/message/abc/body.html", "/api/message/1/2/body.html", "/api/message//body.html",
                                  "/api/message/99999999999999999999/body.html",
                                  "/api/message/body.htm?key={key}&folder=INBOX",
                                  "/api/message/body.html/?key={key}&folder=INBOX",
                                  "/api/message/BODY.HTML?key={key}&folder=INBOX"])
def test_no_other_path_answers_with_a_frames_document(app, world, path):
    """The old path by pk is gone: it and anything like it is the plain 404, which no frame may show."""
    pk, key = delivered(world, HOSTILE)
    r = app.get(path.format(pk=pk, key=key))
    assert r.status == 404 and "content-security-policy" not in r.headers and r.headers["x-frame-options"] == "DENY"
    assert b"Hello" not in (r.body if isinstance(r.body, bytes) else repr(r.body).encode())

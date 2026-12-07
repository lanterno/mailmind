"""A preview of a stranger's attachment (GET /api/message/attachment/preview.html): only a raster image gets past it, told
by its bytes, or a PDF's first pages as the server drew them, in a document that can run nothing and reach nothing;
anything else is a note saying so, and never its own bytes. What names no copy or no part, and a failure, are documents
under the same policy.

core/crates/mm-content/tests/frame.rs holds how an image is told by its bytes and the document a preview is,
core/crates/mm-content/tests/pdf.rs and core/crates/mm-server/tests/pdf_pages.rs how a PDF is drawn and the child that
draws it, and core/crates/mm-discovery/tests/documents.rs which files the Document Hub offers a preview of; here the
route is held to its refusals and its headers, from a message delivered to the world's server.
"""
import base64
import re
import urllib.parse
from email.message import EmailMessage

import pytest

import stored
from fictional_pdf import a_pdf, a_pdf_holding
from fixtures import world as w
from server_constants import PAGE_POLICY

PNG = b"\x89PNG\r\n\x1a\n" + b"\x00" * 16
JPEG = b"\xff\xd8\xff\xe0" + b"\x00" * 16
GIF = b"GIF89a" + b"\x00" * 16
WEBP = b"RIFF\x10\x00\x00\x00WEBPVP8 " + b"\x00" * 8
SVG = b'<svg xmlns="http://www.w3.org/2000/svg"><script>parent.pwned=1</script></svg>'
HTML = b"<script>parent.pwned=1</script>"
POLYGLOT = PNG + HTML

# mm-server, routes/message.rs: PREVIEW_POLICY.
THE_POLICY = ("sandbox; default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; "
              "frame-ancestors 'self'")
# mm-mailbox, bodies.rs: NO_PREVIEW and PREVIEW_FAILED, what a preview says of a part it can't show and of a failure.
NO_PREVIEW = "This file can’t be previewed. Download it to see it."
PREVIEW_FAILED = "Couldn’t load this file."
# mm-mailbox, bodies.rs: PREVIEW_NOT_REACHED, when the file's mail server didn't answer.
PREVIEW_NOT_REACHED = "Couldn’t load this file: its mail server didn’t answer in time. Try again in a moment."
# mm-mailbox, bodies.rs: PREVIEW_MAX_BYTES, the most a preview holds of one image, and the largest PDF it draws.
PREVIEW_MAX_BYTES = 10 << 20
# mm-content, pdf.rs: PAGES, the most pages a PDF's preview draws.
PAGES = 3
# mm-server, pdf_pages.rs: MEMORY, the most the child that draws a PDF holds.
MEMORY = 512 << 20


def with_a_file(app, world, data, filename="photo.png", maintype="image", subtype="png"):
    """A message with one file, delivered to Ada's INBOX and opened, as the reader does before it offers a preview: what
    names the file's part."""
    m = EmailMessage()
    m["From"], m["To"], m["Subject"] = "Dee <dee@example.test>", w.ADA, "A file"
    m["Message-ID"], m["Date"] = f"<preview-{filename}-{len(data)}@example.test>", "Mon, 02 Nov 2026 09:00:00 +0000"
    m.set_content("Attached.")
    m.add_attachment(data, maintype=maintype, subtype=subtype, filename=filename)
    uid = world.deliver(w.ADA, "INBOX", m.as_bytes())
    [row] = stored.q("SELECT message_key FROM messages WHERE account=? AND folder='INBOX' AND uid=?", w.ADA, uid)
    copy = {"key": row["message_key"], "folder": "INBOX", "uid": uid}
    opened = app.get("/api/message/body?" + urllib.parse.urlencode(copy))
    assert opened.status == 200, opened.body
    [part] = opened.json["attachments"]
    return {**copy, "part_id": part["part_id"]}


def preview(app, names, **kw):
    return app.get("/api/message/attachment/preview.html?" + urllib.parse.urlencode(names), **kw)


def a_note(r, status=200):
    """The preview's own note in place of the file, under its policy, with nothing of the file in it."""
    body = r.body.decode()
    assert r.status == status and NO_PREVIEW in body
    assert "<img" not in body and "<svg" not in body and "<script" not in body and "pwned" not in body
    assert "data:" not in body
    assert r.headers["content-security-policy"] == THE_POLICY
    return True


def test_an_image_comes_as_a_document_holding_it_and_nothing_else(app, world):
    r = preview(app, with_a_file(app, world, PNG))
    assert r.status == 200
    assert r.headers["content-type"] == "text/html; charset=utf-8"
    body = r.body.decode()
    assert f'<img alt="" src="data:image/png;base64,{base64.b64encode(PNG).decode()}">' in body
    assert "<script" not in body.lower() and body.count("<img") == 1


@pytest.mark.parametrize("data, media", [(PNG, "image/png"), (JPEG, "image/jpeg"), (GIF, "image/gif"), (WEBP, "image/webp")])
def test_the_type_is_the_bytes_and_not_what_the_sender_called_it(app, world, data, media):
    for filename, subtype in (("photo.png", "png"), ("photo.gif", "gif")):
        r = preview(app, with_a_file(app, world, data, filename, "image", subtype))
        assert f"data:{media};base64,{base64.b64encode(data).decode()}" in r.body.decode(), filename


def test_an_image_the_sender_called_something_else_is_still_only_an_image(app, world):
    """What it is called decides nothing either way: its bytes are a PNG, so it goes in an <img>, as data."""
    r = preview(app, with_a_file(app, world, PNG, "page.html", "text", "html"))
    assert r.status == 200 and r.headers["content-security-policy"] == THE_POLICY
    assert f'<img alt="" src="data:image/png;base64,{base64.b64encode(PNG).decode()}">' in r.body.decode()


@pytest.mark.parametrize("data, filename, maintype, subtype", [
    (SVG, "logo.svg", "image", "svg+xml"),
    (SVG, "logo.png", "image", "png"),                # an SVG calling itself a PNG
    (HTML, "page.png", "image", "png"),               # a web page calling itself a PNG
    (HTML, "page.html", "text", "html"),
    (b"%PDF-1.4 x", "a.pdf", "application", "pdf"),
    (b"BM" + b"\x00" * 24, "a.bmp", "image", "bmp"),    # an image, and not one of the four kinds
    (b" " + PNG, "late.png", "image", "png"),         # a PNG's signature anywhere but the start is no PNG
    (PNG[:4], "short.png", "image", "png"),
], ids=["svg", "svg as png", "html as png", "html", "pdf", "bmp", "png after a space", "half a signature"])
def test_what_isnt_one_of_those_images_is_a_note_and_never_its_own_bytes(app, world, data, filename, maintype, subtype):
    assert a_note(preview(app, with_a_file(app, world, data, filename, maintype, subtype)))


def test_bytes_after_an_images_own_are_data_in_a_data_url_and_cannot_make_a_tag(app, world):
    body = preview(app, with_a_file(app, world, POLYGLOT)).body.decode()
    assert "<script" not in body and "pwned" not in body
    assert base64.b64encode(POLYGLOT).decode() in body


def test_too_large_an_image_is_a_note_and_not_a_document_that_size(app, world):
    over = PNG + b"\x00" * (PREVIEW_MAX_BYTES + 1 - len(PNG))
    r = preview(app, with_a_file(app, world, over, "huge.png"))
    assert a_note(r) and len(r.body) < 1000


def test_its_policy_lets_nothing_run_and_it_has_no_origin_to_speak_with(app, world):
    r = preview(app, with_a_file(app, world, PNG))
    policy = r.headers["content-security-policy"]
    assert policy == THE_POLICY
    assert not re.search(r"allow-", policy) and "https:" not in policy and "script-src" not in policy
    assert r.headers["x-frame-options"] == "SAMEORIGIN"
    assert r.headers["x-content-type-options"] == "nosniff"
    assert r.headers["cache-control"] == "no-store"
    assert r.headers["referrer-policy"] == "no-referrer"


def test_the_pages_own_policy_has_no_word_in_it_for_mail(app):
    policy = app.get("/", headers={"Sec-Fetch-Site": "none"}).headers["content-security-policy"]
    assert policy == PAGE_POLICY
    assert "img-src data:;" in policy + ";" and "https:" not in policy and "blob:" not in policy
    assert "script-src 'self';" in policy + ";" and "unsafe-eval" not in policy


@pytest.mark.parametrize("names", [
    {"key": "x", "folder": "INBOX", "uid": "1", "part_id": "2"},
    {"key": "999999", "folder": "INBOX", "uid": "1", "part_id": "2"},
    {"key": "", "folder": "", "uid": "", "part_id": ""},
    {},
], ids=["a key that won't read", "no such message", "nothing named", "nothing sent"])
def test_what_names_no_copy_is_a_document_saying_so(app, world, names):
    r = preview(app, names)
    assert a_note(r, 404) and "text/html" in r.headers["content-type"]
    assert r.headers["x-frame-options"] == "SAMEORIGIN"


def test_another_folder_or_another_uid_names_no_file_of_this_message(app, world):
    names = with_a_file(app, world, PNG)
    for wrong in ({"folder": "Archive"}, {"uid": names["uid"] + 1}, {"uid": "x"}, {"key": f"{names['key']} OR 1=1"}):
        assert a_note(preview(app, {**names, **wrong}), 404), wrong


def test_a_part_that_wont_read_or_isnt_there_is_a_document_saying_so(app, world):
    names = with_a_file(app, world, PNG)
    for part_id in ("x", "1\n", "99", "", "-1", "1.0", "1 OR 1=1"):
        assert a_note(preview(app, {**names, "part_id": part_id}), 404), part_id


def test_a_part_that_is_the_messages_text_is_no_image(app, world):
    """Every number but the file's own names no image: the text beside it is a part too."""
    names = with_a_file(app, world, PNG)
    others = [n for n in range(0, 6) if str(n) != str(names["part_id"])]
    for part_id in others:
        r = preview(app, {**names, "part_id": part_id})
        assert r.status in (200, 404) and a_note(r, r.status), part_id


def test_a_failure_says_so_without_naming_what_went_wrong(app, world):
    names = with_a_file(app, world, PNG)
    [row] = stored.q("SELECT pk FROM messages WHERE message_key=? AND folder='INBOX'", names["key"])
    with app.stopped():
        world.cut_off(row["pk"])                               # its body to be fetched again, from a server that hangs up
    world.server.drop("UID FETCH", user=w.ADA, times=None)
    r = preview(app, names)
    body = r.body.decode()
    assert r.status == 502 and PREVIEW_NOT_REACHED in body     # a server that hangs up: asking again may help
    assert r.headers["content-security-policy"] == THE_POLICY and r.headers["x-frame-options"] == "SAMEORIGIN"
    assert "<img" not in body and "data:" not in body
    for why in ("abort", "EOF", "Connection", "reset", "UID FETCH", w.ADA):
        assert why not in body, why


@pytest.mark.parametrize("site", ["cross-site", "same-site", "none", None])
def test_another_site_cannot_read_a_preview(app, world, site):
    names = with_a_file(app, world, PNG)
    r = preview(app, names, headers={"Sec-Fetch-Site": site})
    assert r.status == 403 and b"base64" not in (r.body if isinstance(r.body, bytes) else repr(r.body).encode())
    assert r.headers["x-frame-options"] == "DENY" and "content-security-policy" not in r.headers


def test_a_file_that_gets_no_preview_downloads_as_a_file_that_nothing_may_run(app, world):
    """The way to a file a preview refuses: a download, never a page of this origin's."""
    names = with_a_file(app, world, SVG, "logo.svg", "image", "svg+xml")
    r = app.get("/api/message/attachment?" + urllib.parse.urlencode(names))
    assert r.status == 200 and r.body == SVG
    assert r.headers["content-disposition"].startswith("attachment;")
    assert r.headers["content-security-policy"] == "default-src 'none'; sandbox"
    assert r.headers["x-content-type-options"] == "nosniff" and r.headers["x-frame-options"] == "DENY"


def test_the_hub_offers_a_preview_only_of_an_image_of_those_kinds_or_a_pdf(app, world):
    png = with_a_file(app, world, PNG)
    svg = with_a_file(app, world, SVG, "logo.svg", "image", "svg+xml")
    pdf = with_a_file(app, world, a_pdf(), "a.pdf", "application", "pdf")
    named = {d["filename"]: d for d in app.get("/api/documents?limit=1000").json["docs"]}
    assert named["photo.png"]["preview"] == "/api/message/attachment/preview.html?" + urllib.parse.urlencode(png)
    assert named["a.pdf"]["preview"] == "/api/message/attachment/preview.html?" + urllib.parse.urlencode(pdf)
    assert named["logo.svg"]["preview"] is None and svg["uid"] != pdf["uid"]


def pictures(body):
    """The pages a preview's document shows, each a PNG's bytes, in order."""
    found = re.findall(r'<img alt="Page (\d+)" src="data:image/png;base64,([A-Za-z0-9+/=]+)">', body)
    assert [int(n) for n, _ in found] == list(range(1, len(found) + 1))
    return [base64.b64decode(data) for _, data in found]


def drawn_width(png):
    assert png.startswith(b"\x89PNG\r\n\x1a\n") and png[12:16] == b"IHDR"
    return int.from_bytes(png[16:20], "big"), int.from_bytes(png[20:24], "big")


def test_a_pdf_comes_as_its_pages_drawn_and_nothing_of_its_own(app, world):
    pdf = a_pdf(pages=2, width=200, height=260)
    r = preview(app, with_a_file(app, world, pdf, "invoice.pdf", "application", "pdf"))
    assert r.status == 200 and r.headers["content-type"] == "text/html; charset=utf-8"
    assert r.headers["content-security-policy"] == THE_POLICY and r.headers["x-frame-options"] == "SAMEORIGIN"
    body = r.body.decode()
    pages = pictures(body)
    assert len(pages) == 2 and body.count("<img") == 2
    assert drawn_width(pages[0]) == (800, 1040)             # 200 by 260 points, drawn four times over at most
    assert NO_PREVIEW not in body and "Download it to see the rest" not in body
    assert "<script" not in body.lower() and "<embed" not in body and "<object" not in body and "<iframe" not in body
    assert base64.b64encode(pdf[:30]).decode() not in body and "%PDF" not in body


def test_a_long_pdf_draws_its_first_pages_and_says_how_many_more(app, world):
    r = preview(app, with_a_file(app, world, a_pdf(pages=5), "report.pdf", "application", "pdf"))
    body = r.body.decode()
    assert r.status == 200 and len(pictures(body)) == PAGES
    assert f"Pages 1–{PAGES} of 5. Download it to see the rest." in body


def test_a_pdf_is_its_bytes_and_not_what_the_sender_called_it(app, world):
    for filename, maintype, subtype in (("scan.png", "image", "png"), ("notes", "application", "octet-stream")):
        r = preview(app, with_a_file(app, world, a_pdf(), filename, maintype, subtype))
        assert r.status == 200 and len(pictures(r.body.decode())) == 1, filename


@pytest.mark.parametrize("data", [
    b"%PDF-1.7\n" + b"\x00" * 64,                         # a signature and nothing a reader can take for a PDF
    a_pdf()[:120],                                       # cut short before its first page
    b" " + a_pdf(),                                      # a PDF's signature anywhere but the start is no PDF
    a_pdf().replace(b"/Count 1", b"/Count 0").replace(b"/Kids [3 0 R]", b"/Kids []"),   # no page to draw
], ids=["only a signature", "cut short", "after a space", "no pages"])
def test_a_pdf_that_wont_draw_is_a_note(app, world, data):
    assert a_note(preview(app, with_a_file(app, world, data, "broken.pdf", "application", "pdf")))


def test_too_large_a_pdf_is_a_note_and_is_never_drawn(app, world):
    pdf = a_pdf()
    over = pdf + b"%" * (PREVIEW_MAX_BYTES + 1 - len(pdf))
    r = preview(app, with_a_file(app, world, over, "huge.pdf", "application", "pdf"))
    assert a_note(r) and len(r.body) < 1000


def test_a_pdf_asking_for_more_memory_than_its_child_holds_is_a_note_and_the_server_goes_on(app, world):
    # A gigabyte of zeros in a few megabytes: drawn in the server itself, it would be held there, and drawn as a blank
    # page. Drawn by a child, the child ends at its limit, and the preview is a note.
    bomb = a_pdf_holding(2 * MEMORY)
    assert len(bomb) < PREVIEW_MAX_BYTES
    assert a_note(preview(app, with_a_file(app, world, bomb, "bomb.pdf", "application", "pdf")))
    assert app.get("/api/debug/health").status == 200

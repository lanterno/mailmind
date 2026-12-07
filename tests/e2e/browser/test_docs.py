"""The Document Hub: every attachment across accounts, filtered and paged by the server."""
import re
import struct
import zlib
from email.message import EmailMessage
from urllib.parse import urlencode

import pytest
from axe_playwright_python.sync_playwright import Axe
from playwright.sync_api import expect

from fictional_pdf import a_pdf
from fixtures import world as w

pytestmark = pytest.mark.browser

RECEIPT = "ada-inbox-05-receipt.eml"


# Axe judges contrast as it finds it, so fade-ins must end first. A looping animation never ends: waiting for one hangs
# for good, since evaluate has no timeout.
FADES_DONE = """Promise.all(document.getAnimations()
    .filter(a => a.effect.getComputedTiming().iterations !== Infinity)
    .map(a => a.finished.catch(() => null)))"""


def clean(page):
    assert page.problems == [], page.problems
    assert page.blocked == [], page.blocked


# The hub's files are rows of the attachments table, which opening a message writes, and a sync keeping a short one whole
# (Noor's forwarded note in Ada's Inbox is one). A test that wants hundreds of them, a file on a corpus message that holds
# none, or a sender changed writes them itself while the server is stopped (`with app.stopped():`). A file that comes
# while the page is open comes as mail does: a_stored_file.


def hub_files(world, n):
    import stored as store
    c = store.conn()
    try:
        for i in range(n):
            c.execute("INSERT INTO attachments(message_pk, part_id, filename, content_type, size, is_inline) "
                      "VALUES (?,?,?,'application/pdf',1000,0)", (world.pk(RECEIPT), f"f.{i}", f"report-{i:03}.pdf"))
        c.commit()
    finally:
        c.close()


def no_files():
    """The hub without the files the world's sync kept, for a test that counts its own."""
    import stored as store
    c = store.conn()
    try:
        c.execute("DELETE FROM attachments")
        c.commit()
    finally:
        c.close()


def one_file(world, name, filename, part="one", kind="application/pdf"):
    import stored as store
    c = store.conn()
    try:
        c.execute("INSERT INTO attachments(message_pk, part_id, filename, content_type, size, is_inline) "
                  "VALUES (?,?,?,?,1000,0)", (world.pk(name), part, filename, kind))
        c.commit()
    finally:
        c.close()


def docs(page):
    page.goto(f"/m/{w.ADA}/INBOX")
    expect(page.locator("#monos")).not_to_be_empty()
    page.keyboard.press("ControlOrMeta+k")
    page.get_by_role("combobox", name="Command").fill("Documents")
    page.keyboard.press("Enter")
    expect(page.locator("#docSearch")).to_be_visible()
    assert page.url.endswith("/documents")
    return page


def matched(page):
    return page.evaluate("fetch('/api/documents?limit=1').then(r => r.json()).then(d => d.matched)")


def a_png(side=24):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))
    pixels = b"".join(b"\x00" + b"\xd0\x30\x30" * side for _ in range(side))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0)) +
            chunk(b"IDAT", zlib.compress(pixels)) + chunk(b"IEND", b""))


def a_stored_file(app, world, data, filename, maintype, subtype):
    """A message that really holds the file, delivered and synced, with its body stored as opening it stores it."""
    m = EmailMessage()
    m["From"], m["To"], m["Subject"] = "Dee <dee@example.test>", w.ADA, "A file for you"
    m["Message-ID"], m["Date"] = f"<hub-{filename}@example.test>", "Mon, 02 Nov 2026 09:00:00 +0000"
    m.set_content("Attached.")
    m.add_attachment(data, maintype=maintype, subtype=subtype, filename=filename)
    uid = world.deliver(w.ADA, "INBOX", m.as_bytes())
    import stored as store
    c = store.conn()
    try:
        key = c.execute("SELECT message_key FROM messages WHERE account=? AND folder='INBOX' AND uid=?",
                        (w.ADA, uid)).fetchone()["message_key"]
    finally:
        c.close()
    assert app.get("/api/message/body?" + urlencode({"key": key, "folder": "INBOX", "uid": uid})).status == 200


def test_an_image_previews_in_place_in_a_frame_that_can_do_nothing(page, app, world):
    a_stored_file(app, world, a_png(), "photo.png", "image", "png")
    docs(page)
    button = page.get_by_role("button", name="Preview photo.png")
    expect(button).to_have_attribute("aria-expanded", "false")
    with page.pw.expect_response(re.compile(r"/api/message/attachment/preview\.html")) as answer:
        button.click()
    assert answer.value.status == 200
    frame = page.locator("iframe.doc-preview")
    expect(frame).to_have_attribute("sandbox", "")
    expect(frame).to_have_attribute("title", "Preview of photo.png")
    expect(button).to_have_attribute("aria-expanded", "true")
    assert page.pw.evaluate("document.querySelector('iframe.doc-preview').contentDocument") is None   # no origin to share
    expect(page.frame_locator("iframe.doc-preview").locator("img")).to_be_visible(timeout=5000)
    button.click()
    expect(frame).to_have_count(0)
    clean(page)


def test_a_pdf_previews_in_place_as_its_pages_drawn_in_a_frame_that_can_do_nothing(page, app, world):
    a_stored_file(app, world, a_pdf(pages=4), "paper.pdf", "application", "pdf")
    docs(page)
    button = page.get_by_role("button", name="Preview paper.pdf")
    with page.pw.expect_response(re.compile(r"/api/message/attachment/preview\.html")) as answer:
        button.click()
    assert answer.value.status == 200
    frame = page.locator("iframe.doc-preview")
    expect(frame).to_have_attribute("sandbox", "")
    expect(frame).to_have_attribute("title", "Preview of paper.pdf")
    assert page.pw.evaluate("document.querySelector('iframe.doc-preview').contentDocument") is None   # no origin to share
    inside = page.frame_locator("iframe.doc-preview")
    expect(inside.get_by_role("img", name="Page 1")).to_be_visible(timeout=10000)
    expect(inside.locator("img")).to_have_count(3)
    expect(inside.get_by_text("Pages 1–3 of 4. Download it to see the rest.")).to_be_visible()
    width = inside.get_by_role("img", name="Page 1").evaluate("i => i.naturalWidth")
    assert width > 0, "the page was drawn, not a broken picture"
    clean(page)


def test_a_file_that_isnt_an_image_or_a_pdf_offers_no_preview(page, app, world):
    a_stored_file(app, world, b'<svg xmlns="http://www.w3.org/2000/svg"/>', "logo.svg", "image", "svg+xml")
    a_stored_file(app, world, b"PK\x03\x04 not much of an archive", "files.zip", "application", "zip")
    docs(page)
    for name in ("logo.svg", "files.zip"):
        row = page.locator(".doc-row", has_text=name)
        expect(row).to_have_count(1)
        expect(row.get_by_role("link", name=f"Download {name}")).to_have_count(1)
        expect(row.get_by_role("button", name=re.compile("Preview"))).to_have_count(0)
    clean(page)


def test_only_one_image_previews_at_a_time(page, app, world):
    a_stored_file(app, world, a_png(), "one.png", "image", "png")
    a_stored_file(app, world, a_png(30), "two.png", "image", "png")
    docs(page)
    page.get_by_role("button", name="Preview one.png").click()
    expect(page.locator("iframe.doc-preview")).to_have_attribute("title", "Preview of one.png")
    page.get_by_role("button", name="Preview two.png").click()
    expect(page.locator("iframe.doc-preview")).to_have_count(1)
    expect(page.locator("iframe.doc-preview")).to_have_attribute("title", "Preview of two.png")
    clean(page)


def from_someone(world, name, sender, addr):
    import stored as store
    c = store.conn()
    try:
        c.execute("UPDATE messages SET from_name=?, from_addr=? WHERE pk=?", (sender, addr, world.pk(name)))
        c.commit()
    finally:
        c.close()


def test_the_hub_opens_in_sections_by_sender_and_shows_by_type_or_newest_when_asked(page, app, world):
    other = "ada-inbox-03-newsletter.eml"
    with app.stopped():
        no_files()
        one_file(world, RECEIPT, "dee-a.pdf", "a")
        one_file(world, RECEIPT, "dee-b.png", "b", "image/png")
        one_file(world, other, "eli-a.pdf", "c")
        from_someone(world, RECEIPT, "Dee", "dee@example.test")
        from_someone(world, other, "Eli", "eli@example.test")
    docs(page)
    headings = page.locator("#docList .doc-sec")
    expect(headings.filter(has_text="Dee")).to_have_text(re.compile(r"Dee\s*2"))
    expect(headings.filter(has_text="Eli")).to_have_text(re.compile(r"Eli\s*1"))
    expect(page.get_by_role("button", name="By sender")).to_have_attribute("aria-pressed", "true")
    page.get_by_role("button", name="By type").click()
    expect(headings.filter(has_text="PDFs")).to_have_text(re.compile(r"PDFs\s*2"))
    expect(headings.filter(has_text="Images")).to_have_text(re.compile(r"Images\s*1"))
    expect(headings).to_have_count(2)
    page.get_by_role("button", name="Newest").click()
    expect(headings).to_have_count(0)
    expect(page.locator("#docList .doc-fn")).to_have_count(3)
    clean(page)


def test_a_section_with_nobody_named_says_so(page, app, world):
    with app.stopped():
        one_file(world, RECEIPT, "anon.pdf")
        from_someone(world, RECEIPT, None, None)
    docs(page)
    expect(page.locator("#docList .doc-sec").filter(has_text="No sender")).to_have_count(1)
    clean(page)


def test_the_hub_shows_more_and_keeps_your_place(page, app, world):
    with app.stopped():
        hub_files(world, 450)
    docs(page)
    rows = page.locator("#docList .doc-row")
    expect(rows).to_have_count(200)
    more = page.get_by_role("button", name=re.compile(r"Show more · \d+ left"))
    more.click()
    expect(rows).to_have_count(400)
    expect(page.locator("#docList .doc-dl").nth(200)).to_be_focused()
    more.click()
    expect(rows).to_have_count(matched(page))
    expect(more).to_have_count(0)
    names = rows.locator(".doc-fn").all_text_contents()
    assert len(names) == len(set(names))
    clean(page)


def test_the_hub_searches_files_it_has_not_loaded(page, app, world):
    with app.stopped():
        hub_files(world, 450)
        one_file(world, "ada-inbox-09-rfc2047-folded.eml", "needle.pdf")
    docs(page)
    expect(page.locator("#docList .doc-row")).to_have_count(200)
    page.locator("#docSearch").fill("needle")
    expect(page.locator("#docList .doc-fn")).to_have_text(["needle.pdf"])
    expect(page.locator("#docCount")).to_have_text("1 file")
    page.locator("#docSearch").fill("nothing-is-called-this")
    expect(page.locator("#docList .doc-empty")).to_have_text("No files match.")
    clean(page)


def test_the_hub_shows_a_file_once_when_new_mail_moves_the_list(page, app, world):
    with app.stopped():
        hub_files(world, 250)
    docs(page)
    rows = page.locator("#docList .doc-row")
    expect(rows).to_have_count(200)
    every = matched(page)
    a_stored_file(app, world, b"%PDF-1.4 x", "arrived.pdf", "application", "pdf")   # newer than all it has shown
    page.get_by_role("button", name=re.compile(r"Show more")).click()
    expect(rows).to_have_count(every)                                   # all it had, each once
    expect(page.get_by_role("button", name=re.compile(r"Show more|Loading"))).to_have_count(0)
    names = rows.locator(".doc-fn").all_text_contents()
    assert len(names) == len(set(names))
    clean(page)


def test_a_slow_answer_does_not_overwrite_a_newer_search(page, app, world):
    with app.stopped():
        hub_files(world, 3)
    docs(page)
    expect(page.locator("#docList .doc-fn").first).to_be_visible()
    held = []
    slow = re.compile(r"/api/documents\?.*q=report")
    page.pw.route(slow, lambda route: held.append(route))
    with page.pw.expect_request(slow):
        page.locator("#docSearch").fill("report")
    page.locator("#docSearch").fill("nothing-is-called-this")
    expect(page.locator("#docList .doc-empty")).to_have_text("No files match.")
    with page.pw.expect_response(slow):
        held[0].continue_()
    page.wait_for_timeout(100)      # time for the late answer to be drawn, if it would be: nothing on the page says it was read
    expect(page.locator("#docList .doc-empty")).to_have_text("No files match.")
    clean(page)


def test_when_showing_more_fails_the_hub_keeps_what_it_has(page, app, world):
    with app.stopped():
        hub_files(world, 250)
    docs(page)
    rows = page.locator("#docList .doc-row")
    expect(rows).to_have_count(200)
    page.pw.route(re.compile(r"/api/documents\?.*offset=200"), lambda route: route.fulfill(status=500, body="{}"))
    page.get_by_role("button", name=re.compile(r"Show more")).click()
    expect(page.locator("#toast")).to_have_text("Couldn’t load more files.")
    expect(rows).to_have_count(200)
    every = matched(page)
    page.pw.unroute(re.compile(r"/api/documents\?.*offset=200"))
    page.get_by_role("button", name=re.compile(r"Show more")).click()
    expect(rows).to_have_count(every)
    assert all("500" in x for x in page.problems), page.problems
    page.problems.clear()
    clean(page)


def test_the_hub_filters_by_kind(page, app, world):
    with app.stopped():
        hub_files(world, 3)
        one_file(world, RECEIPT, "photo.png", "pic", "image/png")
    docs(page)
    expect(page.locator("#docList .doc-fn").first).to_be_visible()
    page.locator("#docFilters button", has_text="Images").click()
    expect(page.locator("#docList .doc-fn")).to_have_text(["photo.png"])
    page.locator("#docFilters button", has_text="All").click()
    expect(page.locator("#docList .doc-fn").filter(has_text="report-")).to_have_count(3)
    clean(page)


def test_a_file_opens_its_mail_and_downloads_from_its_link(page, app, world):
    with app.stopped():
        one_file(world, RECEIPT, "invoice.pdf")
    docs(page)
    row = page.locator(".doc-row", has_text="invoice.pdf")
    link = row.get_by_role("link", name="Download invoice.pdf")
    expect(link).to_have_attribute("download", "invoice.pdf")
    row.get_by_role("button", name=re.compile(r"^invoice\.pdf")).click()      # the file, and not its preview
    expect(page.locator(".rd-subj")).to_have_text("Your receipt for order 1042")
    expect(row).to_be_visible()                                 # the Hub stays beside what it opened
    assert "/documents?" in page.where()
    clean(page)


def test_opening_the_hub_again_reads_it_again(page, app, world):
    with app.stopped():
        hub_files(world, 1)
    docs(page)
    expect(page.locator("#docList .doc-fn").filter(has_text="report-")).to_have_count(1)
    page.keyboard.press("Escape")
    expect(page.locator("#docSearch")).to_have_count(0)
    a_stored_file(app, world, b"%PDF-1.4 x", "later.pdf", "application", "pdf")
    page.keyboard.press("ControlOrMeta+k")
    page.get_by_role("combobox", name="Command").fill("Documents")
    page.keyboard.press("Enter")
    expect(page.locator("#docList .doc-fn").filter(has_text="later.pdf")).to_have_count(1)
    clean(page)


def test_the_hub_is_a_place_in_the_rail_that_a_reload_and_back_come_back_to(page, app, world):
    with app.stopped():
        hub_files(world, 2)
    page.goto(f"/m/{w.BEA}/INBOX")
    lane = page.locator('#folderrail .frow:has-text("Documents")')
    expect(lane).to_have_attribute("href", "/documents")
    lane.click()
    expect(page.locator("#listTitle")).to_have_text("Documents")
    expect(lane).to_have_attribute("aria-current", "page")
    expect(page.locator("#docList .doc-fn").filter(has_text="report-")).to_have_count(2)
    expect(page.locator(".acct-sw")).to_contain_text("All inboxes")   # it holds every account's files
    expect(page.locator("#threadToggle")).to_have_count(0)
    expect(page.locator("#count")).to_have_count(0)
    asked = []
    page.pw.on("request", lambda r: asked.append(r.url) if "/api/inboxes" in r.url or "/api/view/" in r.url else None)
    page.reload()
    expect(page.locator("#docList .doc-fn").filter(has_text="report-")).to_have_count(2)
    assert asked == []                                          # it reads files, and no list of mail behind them
    page.pw.go_back()
    expect(page.locator("#listTitle")).to_have_text("Inbox")
    clean(page)


def test_a_sync_shows_new_files_on_an_open_hub(page, app, world):
    with app.stopped():
        hub_files(world, 1)
    docs(page)
    expect(page.locator("#docList .doc-fn").filter(has_text="report-")).to_have_count(1)
    a_stored_file(app, world, b"%PDF-1.4 x", "arrived.pdf", "application", "pdf")
    expect(page.locator("#docList .doc-fn").filter(has_text="arrived.pdf")).to_have_count(0)
    assert app.post("/api/refresh", {}).status == 200      # Sync now, which says when it is done
    expect(page.locator("#docList .doc-fn").filter(has_text="arrived.pdf")).to_have_count(1)
    clean(page)


def test_the_hub_passes_axe(page, app, world, every_theme):
    with app.stopped():
        hub_files(world, 3)
    docs(page)
    expect(page.locator("#docList .doc-row").first).to_be_visible()
    page.pw.evaluate(FADES_DONE)
    found = Axe().run(page.pw, options={"iframes": False}).response["violations"]
    assert found == [], [(v["id"], [(n["html"][:70], n["any"][0]["message"][:170] if n["any"] else "") for n in v["nodes"]]) for v in found]
    clean(page)

"""A sender whose images always show, in the page (#75, #76): the reader offers “Always for this sender” beside Load images, and
Stop once they do, through POST /api/sender/images; Settings' Preferences lists those kept (GET /api/sender/images), each with a
way to let it go. The server's side is tests/api/test_http_sender_images.py's and test_http_image_senders_listed.py's.
"""
import re

import pytest
from playwright.sync_api import expect

from fixtures import world as w

pytestmark = pytest.mark.browser

NEWSLETTER = "ada-inbox-03-newsletter.eml"          # from the Loom, with a remote image
LOOM, LIN = "news@loom.example.test", "lin@example.test"
PIXEL = "https://loom.example.test/pixel.gif"


def clean(page):
    assert page.problems == [], page.problems
    assert page.blocked == [], page.blocked


def until(page, check, what):
    for _ in range(100):
        if check():
            return
        page.wait_for_timeout(50)
    assert check(), what


def reading(page, copy):
    page.goto(f"/m/{w.ADA.replace('@', '%40')}/INBOX?key={copy['key']}&folder={copy['folder']}&uid={copy['uid']}")
    expect(page.locator("iframe.rd-iframe")).to_be_visible()


def another_issue(app, world):
    """One more message from the Loom, with the same image: its copy."""
    uid = world.deliver(w.ADA, "INBOX", w.variant(NEWSLETTER, Message_ID="<issue-219@loom.example.test>", Subject="Issue 219"))
    [issue] = [m for m in app.get(f"/api/messages?account={w.ADA}&folder=INBOX&limit=200").json["items"] if m["uid"] == uid]
    return {"key": issue["key"], "folder": "INBOX", "uid": uid}


def test_always_for_this_sender_shows_their_images_now_and_in_their_other_mail_until_stopped(page, app, world):
    reading(page, world.copy(NEWSLETTER))
    bar = page.locator(".rd-imgbar")
    expect(bar).to_contain_text("1 remote image hidden")
    always = bar.get_by_role("button", name="Always for this sender")
    expect(always).to_have_attribute("title", f"Show images in every message from {LOOM}, now and from now on")
    clean(page)                                                 # nothing has gone to the sender yet
    always.click()
    expect(bar).to_have_attribute("data-images", "always")
    expect(bar).to_contain_text("This sender’s images always show")
    until(page, lambda: page.blocked == [PIXEL], "the image was never asked for")
    assert app.get("/api/sender/images").json == {"senders": [LOOM]}
    page.blocked.clear()

    reading(page, another_issue(app, world))                    # opened afresh: the server says so of it
    expect(bar).to_have_attribute("data-images", "always")
    until(page, lambda: page.blocked == [PIXEL], "another message of theirs held its image back")
    page.blocked.clear()
    bar.get_by_role("button", name="Stop").click()
    expect(bar).to_have_attribute("data-images", "held")
    expect(bar).to_contain_text("1 remote image hidden")
    assert app.get("/api/sender/images").json == {"senders": []}
    clean(page)


def test_settings_lists_the_senders_kept_and_lets_one_go(page, app):
    for address in (LOOM, LIN):
        assert app.post("/api/sender/images", {"address": address, "allow": True}).status == 200
    page.goto("/")
    page.get_by_role("tab", name=re.compile("^Everything")).click()
    expect(page.get_by_role("option").first).to_be_visible()
    page.locator("#settingsBtn").click()
    page.get_by_role("tab", name="Preferences").click()
    kept = page.get_by_role("list", name="Senders whose images always show")
    expect(kept.get_by_role("listitem")).to_have_text([re.compile(LIN), re.compile(LOOM)])
    kept.get_by_role("button", name=f"Stop always showing images from {LOOM}").click()
    expect(page.locator("#toast")).to_have_text(f"Images from {LOOM} wait to be asked for again")
    expect(kept.get_by_role("listitem")).to_have_text([re.compile(LIN)])
    assert app.get("/api/sender/images").json == {"senders": [LIN]}
    kept.get_by_role("button", name=f"Stop always showing images from {LIN}").click()
    expect(page.locator("#imageSenders")).to_contain_text("No sender’s images always show.")
    assert app.get("/api/sender/images").json == {"senders": []}
    clean(page)

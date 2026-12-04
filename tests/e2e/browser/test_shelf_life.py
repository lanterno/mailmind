"""A sender's shelf life on the page: the drawer lists them with the learned rules, the dialog shows what the next round would
take before anything is kept, and a row changes one or clears it. The server's refusal is shown in the dialog."""
import re

import pytest
from playwright.sync_api import expect

from fixtures import world as w

pytestmark = pytest.mark.browser

LOOM = "news@loom.example.test"                # its one newsletter in Ada's Inbox arrived five days before the suite's clock
INBOX = f"/m/{w.ADA.replace('@', '%40')}/INBOX"
WHO = "Mail from this sender or domain"
HOW_LONG = "leaves your Inbox for Trash once it has been there"


def clean(page):
    assert page.problems == [], page.problems
    assert page.blocked == [], page.blocked


def drawer(page):
    page.goto(INBOX)
    page.locator("#statusBtn").click()
    page.get_by_role("button", name=re.compile("^Curate")).click()
    expect(page.get_by_role("dialog", name="Curate")).to_be_visible()


def dialog(page, name="New shelf life"):
    return page.get_by_role("dialog", name=name)


def lives(app):
    return app.get("/api/rules").json["rules"]["expire_hours"]


def test_a_shelf_life_is_set_after_its_preview_then_listed_changed_and_cleared(page, app, world):
    since = world.mark()
    drawer(page)
    expect(page.locator("#shelfList")).to_have_text("none")
    page.locator("#newShelfLife").click()
    d = dialog(page)
    d.get_by_label(WHO).fill(LOOM)
    d.get_by_label(HOW_LONG).fill("2")
    expect(d.get_by_label("Hours or days")).to_have_value("days")
    expect(d).to_contain_text("whether or not you have read it or starred it")
    d.get_by_role("button", name="See what goes").click()
    going = d.locator("#shelfGoing")
    expect(going).to_contain_text("1 message in your Inbox is older than that, and goes to Trash the next time MailMind checks.")
    expect(going).to_contain_text("This week: five new patterns")
    assert lives(app) == {}                                                    # seeing what goes keeps nothing
    d.get_by_role("button", name="Set shelf life").click()
    expect(d).to_have_count(0)
    expect(page.locator("#toast")).to_have_text(f"Mail from {LOOM} leaves your Inbox after 2 days")
    row = page.locator(f'#shelfList [data-token="{LOOM}"]')
    expect(row).to_contain_text("Leaves your Inbox after 2 days")
    assert lives(app) == {LOOM: 48}

    row.get_by_role("button", name=f"Change the shelf life for {LOOM}").click()
    change = dialog(page, "Change shelf life")
    expect(change.get_by_label(WHO)).to_have_value(LOOM)
    expect(change.get_by_label(HOW_LONG)).to_have_value("2")
    change.get_by_label(HOW_LONG).fill("30")
    change.get_by_role("button", name="See what goes").click()
    expect(change.locator("#shelfGoing")).to_contain_text("Nothing in your Inbox is that old yet")
    assert lives(app) == {LOOM: 48}
    change.get_by_role("button", name="Save").click()
    expect(change).to_have_count(0)
    expect(row).to_contain_text("Leaves your Inbox after 30 days")
    assert lives(app) == {LOOM: 720}

    row.get_by_role("button", name=f"Clear the shelf life for {LOOM}").click()
    expect(page.locator("#toast")).to_have_text(f"Cleared the shelf life for {LOOM}")
    expect(page.locator("#shelfList")).to_have_text("none")
    assert lives(app) == {}
    assert world.writes(since) == []                                           # none of it moved any mail
    clean(page)


def test_a_change_to_what_was_asked_about_asks_again_before_anything_is_kept(page, app):
    drawer(page)
    page.locator("#newShelfLife").click()
    d = dialog(page)
    d.get_by_label(WHO).fill(LOOM)
    d.get_by_label(HOW_LONG).fill("2")
    d.get_by_role("button", name="See what goes").click()
    expect(d.get_by_role("button", name="Set shelf life")).to_be_visible()
    d.get_by_label("Hours or days").select_option("hours")
    expect(d.locator("#shelfGoing")).to_have_count(0)
    expect(d.get_by_role("button", name="See what goes")).to_be_visible()
    assert lives(app) == {}
    clean(page)


def test_what_is_no_shelf_life_is_said_in_the_dialog(page, app):
    drawer(page)
    page.locator("#newShelfLife").click()
    d = dialog(page)
    d.get_by_label(WHO).fill("loom")
    d.get_by_label(HOW_LONG).fill("2")
    d.get_by_role("button", name="See what goes").click()
    expect(d.locator("#shelfWhy")).to_contain_text("A rule names one address")
    d.get_by_label(WHO).fill(LOOM)
    d.get_by_label(HOW_LONG).fill("0")
    d.get_by_role("button", name="See what goes").click()
    expect(d.locator("#shelfWhy")).to_contain_text("A shelf life is a whole number of hours, 1 or more.")
    d.get_by_label(HOW_LONG).fill("soon")
    d.get_by_role("button", name="See what goes").click()
    expect(d.locator("#shelfWhy")).to_contain_text("Say how long as a whole number of hours or days.")
    expect(d).to_be_visible()
    assert lives(app) == {}
    page.problems.clear()                                                      # the 400s are on the console

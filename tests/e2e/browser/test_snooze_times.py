"""The snooze menu says beneath each preset when it would wake (#45), as the server works it out (GET /api/snooze/presets), on
this computer's clock: the page's is UTC and en-US here, and stands at conftest.NOW, a Monday at noon. The words themselves are
web/src/features/attention/presets.test.ts's; the times, tests/api/test_http_snooze_presets.py's.
"""
from datetime import datetime, timezone

import pytest
from playwright.sync_api import expect

from fixtures import world as w
import stored as store

pytestmark = pytest.mark.browser

NEWSLETTER = "ada-inbox-03-newsletter.eml"


def test_each_preset_says_when_it_wakes_and_picking_one_snoozes_until_then(page, app, world):
    copy = world.copy(NEWSLETTER)
    page.goto(f"/m/{w.ADA.replace('@', '%40')}/INBOX?key={copy['key']}&folder=INBOX&uid={copy['uid']}")
    expect(page.locator(".rd-subj")).to_be_visible()
    page.keyboard.press("h")
    menu = page.get_by_role("dialog", name="Snooze until")
    expect(menu.locator(".snz-when")).to_have_text(["Today, 3:00 PM", "Tomorrow, 8:00 AM", "Sat, 8:00 AM", "Mon, Nov 9, 8:00 AM"])
    expect(menu.locator('button[data-preset="weekend"]')).to_contain_text("This weekend")
    menu.locator('button[data-preset="weekend"]').click()
    expect(page.locator("#toast")).to_have_text("Snoozed")
    saturday = int(datetime(2026, 11, 7, 8, 0, tzinfo=timezone.utc).timestamp())
    snoozed = app.get(f"/api/messages?account={w.ADA}&folder=__snoozed__").json["items"]
    assert [m["key"] for m in snoozed] == [copy["key"]]
    assert store.q("SELECT until FROM snoozes WHERE message_key=?", copy["key"]) == [{"until": saturday}]
    assert page.problems == [] and page.blocked == []
